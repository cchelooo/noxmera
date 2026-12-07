//! Microsoft browser/device authorization and Minecraft sessions, without UI APIs.
use crate::{accounts::MinecraftProfile, network};
use reqwest::{RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout_at};

// Noxmera Launcher's own public client ID (Microsoft Entra, personal accounts only),
// approved by Mojang for Minecraft services. Both native flows run without a secret.
const CLIENT_ID: &str = "2e86dab7-5f59-41c6-8707-21b6a95cbb0a";
const SCOPE: &str = "XboxLive.signin XboxLive.offline_access";
const AUTH_RESPONSE_LIMIT: usize = 64 * 1024;
mod browser;
pub use browser::BrowserLogin;

#[derive(Serialize, Deserialize, Clone)]
pub struct DeviceCodeResponse {
    pub user_code: String,
    pub device_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    pub interval: u64,
}
fn default_interval() -> u64 {
    5
}

pub struct DeviceLogin {
    pub response: DeviceCodeResponse,
    deadline: Instant,
}

#[derive(Clone)]
struct Endpoints {
    device: String,
    token: String,
    xbox: String,
    xsts: String,
    minecraft: String,
    profile: String,
}

#[derive(Clone)]
pub struct AuthService {
    endpoints: Endpoints,
}
impl Default for AuthService {
    fn default() -> Self {
        Self {
            endpoints: Endpoints {
                device: "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode".into(),
                token: "https://login.microsoftonline.com/consumers/oauth2/v2.0/token".into(),
                xbox: "https://user.auth.xboxlive.com/user/authenticate".into(),
                xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".into(),
                minecraft: "https://api.minecraftservices.com/authentication/login_with_xbox"
                    .into(),
                profile: "https://api.minecraftservices.com/minecraft/profile".into(),
            },
        }
    }
}

#[cfg(test)]
impl AuthService {
    pub(crate) fn profile_at(url: String) -> Self {
        let mut service = Self::default();
        service.endpoints.profile = url;
        service
    }
}

#[derive(Deserialize)]
struct OAuthTokens {
    access_token: String,
    refresh_token: Option<String>,
}
#[derive(Deserialize)]
struct OAuthError {
    error: String,
}
#[derive(Deserialize)]
struct XboxToken {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    claims: XboxClaims,
}
#[derive(Deserialize)]
struct XboxClaims {
    xui: Vec<XboxUser>,
}
#[derive(Deserialize)]
struct XboxUser {
    uhs: String,
}
#[derive(Deserialize)]
struct XstsToken {
    #[serde(rename = "Token")]
    token: String,
}
#[derive(Deserialize)]
struct MinecraftToken {
    access_token: String,
}
#[derive(Deserialize)]
struct Profile {
    id: String,
    name: String,
    #[serde(default)]
    skins: Vec<Skin>,
}
#[derive(Deserialize)]
struct Skin {
    url: String,
    #[serde(default)]
    state: String,
}

impl AuthService {
    pub async fn begin(&self) -> Result<DeviceLogin, String> {
        let started = Instant::now();
        let response: DeviceCodeResponse = self
            .success(
                network::client()
                    .post(&self.endpoints.device)
                    .form(&[("client_id", CLIENT_ID), ("scope", SCOPE)]),
                "Microsoft",
            )
            .await?;
        if response.device_code.is_empty()
            || response.user_code.is_empty()
            || response.expires_in == 0
            || response.expires_in > 3600
            || response.interval == 0
            || response.interval > response.expires_in
        {
            return Err("Microsoft devolvió un código de autorización inválido".into());
        }
        // Only the verification page may be handed to a browser.
        let uri = reqwest::Url::parse(&response.verification_uri)
            .map_err(|_| "Microsoft devolvió una página de verificación inválida")?;
        if uri.scheme() != "https"
            || !matches!(
                uri.host_str(),
                Some("microsoft.com" | "www.microsoft.com" | "login.microsoftonline.com")
            )
        {
            return Err("La página de verificación no pertenece a Microsoft".into());
        }
        let deadline = started + Duration::from_secs(response.expires_in);
        Ok(DeviceLogin { response, deadline })
    }

    pub async fn wait(&self, login: DeviceLogin) -> Result<MinecraftProfile, String> {
        let mut interval = Duration::from_secs(login.response.interval.max(1));
        let tokens = loop {
            if Instant::now() + interval >= login.deadline {
                return Err(expired());
            }
            sleep(interval).await;
            let request = network::client().post(&self.endpoints.token).form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", CLIENT_ID),
                ("device_code", login.response.device_code.as_str()),
            ]);
            let (status, bytes) = timeout_at(login.deadline, self.response(request))
                .await
                .map_err(|_| expired())??;
            if status.is_success() {
                break decode::<OAuthTokens>(&bytes, "Microsoft")?;
            }
            match decode::<OAuthError>(&bytes, "Microsoft")?.error.as_str() {
                "authorization_pending" => {}
                "slow_down" => interval = slower(interval),
                "expired_token" => return Err(expired()),
                "authorization_declined" | "access_denied" => {
                    return Err("Autorización cancelada en Microsoft".into());
                }
                _ => {
                    return Err(
                        "Microsoft rechazó la autorización. Solicita un código nuevo".into(),
                    );
                }
            }
        };
        self.minecraft_login(&tokens.access_token, tokens.refresh_token)
            .await
    }

    /// A transient/server error must not rotate or discard a healthy saved session.
    pub async fn validate(&self, profile: MinecraftProfile) -> Result<MinecraftProfile, String> {
        let (status, bytes) = self
            .response(
                network::client()
                    .get(&self.endpoints.profile)
                    .bearer_auth(&profile.access_token),
            )
            .await?;
        if status.is_success() {
            let identity: Profile = decode(&bytes, "perfil Minecraft")?;
            return Ok(MinecraftProfile {
                name: identity.name,
                uuid: identity.id,
                skin_url: skin_url(identity.skins),
                ..profile
            });
        }
        if status != StatusCode::UNAUTHORIZED {
            return Err(http_error("perfil Minecraft", status));
        }
        let refresh = profile
            .refresh_token
            .ok_or("Sesión expirada. Inicia sesión de nuevo")?;
        let tokens: OAuthTokens = self
            .success(
                network::client().post(&self.endpoints.token).form(&[
                    ("client_id", CLIENT_ID),
                    ("scope", SCOPE),
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh.as_str()),
                ]),
                "renovación Microsoft",
            )
            .await?;
        self.minecraft_login(&tokens.access_token, tokens.refresh_token.or(Some(refresh)))
            .await
    }

    async fn minecraft_login(
        &self,
        ms_token: &str,
        refresh_token: Option<String>,
    ) -> Result<MinecraftProfile, String> {
        let xbox: XboxToken = self.success(network::client().post(&self.endpoints.xbox).json(&serde_json::json!({
            "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={ms_token}") },
            "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT"
        })), "Xbox Live").await?;
        let user_hash = xbox
            .claims
            .xui
            .first()
            .ok_or("Xbox Live no devolvió la identidad de usuario")?
            .uhs
            .clone();
        let xsts: XstsToken = self
            .success(
                network::client()
                    .post(&self.endpoints.xsts)
                    .json(&serde_json::json!({
                        "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbox.token] },
                        "RelyingParty": "rp://api.minecraftservices.com/", "TokenType": "JWT"
                    })),
                "XSTS",
            )
            .await?;
        let token: MinecraftToken = self.success(network::client().post(&self.endpoints.minecraft)
            .json(&serde_json::json!({ "identityToken": format!("XBL3.0 x={};{}", user_hash, xsts.token) })), "Minecraft").await?;
        let identity: Profile = self
            .success(
                network::client()
                    .get(&self.endpoints.profile)
                    .bearer_auth(&token.access_token),
                "perfil Minecraft",
            )
            .await?;
        Ok(MinecraftProfile {
            name: identity.name,
            uuid: identity.id,
            skin_url: skin_url(identity.skins),
            access_token: token.access_token,
            refresh_token,
        })
    }

    async fn success<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        step: &str,
    ) -> Result<T, String> {
        let (status, bytes) = self.response(request).await?;
        if !status.is_success() {
            return Err(http_error(step, status));
        }
        decode(&bytes, step)
    }
    async fn response(&self, request: RequestBuilder) -> Result<(StatusCode, Vec<u8>), String> {
        network::response_with_status(
            request.timeout(Duration::from_secs(30)),
            AUTH_RESPONSE_LIMIT,
        )
        .await
    }
}

fn decode<T: DeserializeOwned>(bytes: &[u8], step: &str) -> Result<T, String> {
    // Serde errors can quote response contents; never return them for auth bodies.
    serde_json::from_slice(bytes).map_err(|_| format!("Respuesta inválida en {step}"))
}
fn skin_url(skins: Vec<Skin>) -> String {
    skins
        .iter()
        .find(|skin| skin.state == "ACTIVE")
        .or(skins.first())
        .map(|skin| skin.url.clone())
        .unwrap_or_else(|| "MHF_Steve".into())
}
fn http_error(step: &str, status: StatusCode) -> String {
    format!("Error en {step}: HTTP {status}")
}
fn expired() -> String {
    "El código de Microsoft caducó. Solicita uno nuevo".into()
}
fn slower(interval: Duration) -> Duration {
    interval.saturating_add(Duration::from_secs(5))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slow_down_increases_future_polling_and_errors_hide_credentials() {
        assert_eq!(slower(Duration::from_secs(3)), Duration::from_secs(8));
        let error = decode::<OAuthTokens>(
            br#"{"access_token":"FAKE-SECRET","refresh_token":123}"#,
            "Microsoft",
        )
        .err()
        .unwrap();
        assert!(!error.contains("FAKE-SECRET"));
    }
    #[tokio::test]
    async fn expired_codes_stop_before_contacting_any_endpoint() {
        let login = DeviceLogin {
            response: DeviceCodeResponse {
                user_code: "CODE".into(),
                device_code: "DEVICE".into(),
                verification_uri: "https://microsoft.com/devicelogin".into(),
                expires_in: 1,
                interval: 5,
            },
            deadline: Instant::now(),
        };
        assert_eq!(
            AuthService::default().wait(login).await.err(),
            Some(expired())
        );
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
    };

    fn service(
        replies: Vec<(u16, serde_json::Value)>,
    ) -> (
        AuthService,
        mpsc::Receiver<String>,
        std::thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for (status, json) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                let target = loop {
                    let read = stream.read(&mut buffer).unwrap();
                    assert!(read > 0);
                    request.extend_from_slice(&buffer[..read]);
                    if let Some(end) = request.windows(4).position(|chunk| chunk == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&request[..end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                let (key, value) = line.split_once(':')?;
                                key.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        break end + 4 + length;
                    }
                };
                while request.len() < target {
                    let read = stream.read(&mut buffer).unwrap();
                    assert!(read > 0);
                    request.extend_from_slice(&buffer[..read]);
                }
                tx.send(String::from_utf8(request).unwrap()).unwrap();
                let body = serde_json::to_vec(&json).unwrap();
                let header = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        (
            AuthService {
                endpoints: Endpoints {
                    device: format!("{base}/device"),
                    token: format!("{base}/token"),
                    xbox: format!("{base}/xbox"),
                    xsts: format!("{base}/xsts"),
                    minecraft: format!("{base}/minecraft"),
                    profile: format!("{base}/profile"),
                },
            },
            rx,
            thread,
        )
    }
    fn saved() -> MinecraftProfile {
        MinecraftProfile {
            name: "OldName".into(),
            uuid: "old-uuid".into(),
            skin_url: "old-skin".into(),
            access_token: "FAKE-EXPIRED".into(),
            refresh_token: Some("FAKE-REFRESH".into()),
        }
    }
    fn exchange() -> Vec<(u16, serde_json::Value)> {
        vec![
            (
                200,
                serde_json::json!({"Token":"FAKE-XBOX","DisplayClaims":{"xui":[{"uhs":"hash"}]}}),
            ),
            (200, serde_json::json!({"Token":"FAKE-XSTS"})),
            (200, serde_json::json!({"access_token":"FAKE-MINECRAFT"})),
            (
                200,
                serde_json::json!({"id":"uuid","name":"Test","skins":[]}),
            ),
        ]
    }
    #[tokio::test]
    async fn device_code_login_uses_typed_exchange_and_retains_refresh() {
        let mut replies = vec![
            (
                200,
                serde_json::json!({"user_code":"CODE","device_code":"FAKE-DEVICE","verification_uri":"https://microsoft.com/devicelogin","expires_in":30,"interval":1}),
            ),
            (400, serde_json::json!({"error":"authorization_pending"})),
            (
                200,
                serde_json::json!({"access_token":"FAKE-MS","refresh_token":"FAKE-REFRESH"}),
            ),
        ];
        replies.extend(exchange());
        let (service, requests, server) = service(replies);
        let login = service.begin().await.unwrap();
        let profile = service.wait(login).await.unwrap();
        server.join().unwrap();
        assert_eq!(profile.name, "Test");
        assert_eq!(profile.access_token, "FAKE-MINECRAFT");
        assert_eq!(profile.refresh_token.as_deref(), Some("FAKE-REFRESH"));
        let requests: Vec<_> = requests.into_iter().collect();
        assert!(requests[0].contains("client_id="));
        assert!(requests[1].contains("device_code=FAKE-DEVICE"));
        assert!(requests[3].contains("d=FAKE-MS"));
        assert!(requests[5].contains("XBL3.0 x=hash;FAKE-XSTS"));
        assert!(
            requests[6]
                .to_lowercase()
                .contains("authorization: bearer fake-minecraft")
        );
    }
    #[tokio::test]
    async fn browser_login_exchanges_pkce_code_and_reuses_the_minecraft_chain() {
        let mut replies = vec![(
            200,
            serde_json::json!({"access_token":"FAKE-MS","refresh_token":"FAKE-REFRESH"}),
        )];
        replies.extend(exchange());
        let (service, requests, server) = service(replies);
        let login = service.begin_browser().await.unwrap();
        let authorize = reqwest::Url::parse(login.authorization_url()).unwrap();
        let params: std::collections::HashMap<_, _> =
            authorize.query_pairs().into_owned().collect();
        let mut callback = reqwest::Url::parse(&params["redirect_uri"]).unwrap();
        callback
            .query_pairs_mut()
            .append_pair("state", &params["state"])
            .append_pair("code", "FAKE-CODE");
        let wait = tokio::spawn(async move { service.wait_browser(login).await });
        let response = network::client().get(callback).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.text().await.unwrap().contains("FAKE-CODE"));
        let profile = wait.await.unwrap().unwrap();
        server.join().unwrap();
        assert_eq!(profile.name, "Test");
        assert_eq!(profile.refresh_token.as_deref(), Some("FAKE-REFRESH"));
        let requests: Vec<_> = requests.into_iter().collect();
        assert_eq!(requests.len(), 5);
        let body = requests[0].split_once("\r\n\r\n").unwrap().1;
        let form = reqwest::Url::parse(&format!("http://localhost/?{body}")).unwrap();
        let form: std::collections::HashMap<_, _> = form.query_pairs().into_owned().collect();
        assert_eq!(form["grant_type"], "authorization_code");
        assert_eq!(form["redirect_uri"], params["redirect_uri"]);
        assert_eq!(form["code"], "FAKE-CODE");
        use base64::Engine;
        use sha2::Digest;
        assert_eq!(
            params["code_challenge"],
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(sha2::Sha256::digest(form["code_verifier"].as_bytes()))
        );
        assert!(!form.contains_key("client_secret"));
    }
    #[tokio::test]
    async fn only_401_triggers_refresh_and_omitted_refresh_is_preserved() {
        let mut replies = vec![
            (401, serde_json::json!({"error":"expired"})),
            (200, serde_json::json!({"access_token":"FAKE-MS"})),
        ];
        replies.extend(exchange());
        let (service, requests, server) = service(replies);
        let profile = service.validate(saved()).await.unwrap();
        server.join().unwrap();
        assert_eq!(profile.refresh_token.as_deref(), Some("FAKE-REFRESH"));
        let requests: Vec<_> = requests.into_iter().collect();
        assert!(requests[1].contains("grant_type=refresh_token"));
        assert!(requests[1].contains("refresh_token=FAKE-REFRESH"));

        let (service, requests, server) =
            self::service(vec![(503, serde_json::json!({"secret":"FAKE-SECRET"}))]);
        let error = service.validate(saved()).await.err().unwrap();
        server.join().unwrap();
        assert!(error.contains("503"));
        assert!(!error.contains("FAKE-SECRET"));
        assert_eq!(requests.into_iter().count(), 1);
    }
    #[tokio::test]
    async fn healthy_session_updates_identity_without_refresh() {
        let (service, requests, server) = service(vec![(
            200,
            serde_json::json!({"id":"new-uuid","name":"NewName","skins":[{"url":"skin"}]}),
        )]);
        let profile = service.validate(saved()).await.unwrap();
        server.join().unwrap();
        assert_eq!(profile.name, "NewName");
        assert_eq!(profile.skin_url, "skin");
        assert_eq!(profile.access_token, "FAKE-EXPIRED");
        assert_eq!(requests.into_iter().count(), 1);
    }
}
