//! System-browser authorization with PKCE; the receiver listens only on loopback.
use super::{AuthService, CLIENT_ID, OAuthTokens, SCOPE};
use crate::accounts::MinecraftProfile;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Instant, timeout, timeout_at},
};

const AUTHORIZE: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize";
const MAX_HEADERS: usize = 8192;
const LIFETIME: Duration = Duration::from_secs(300);

pub struct BrowserLogin {
    listener: TcpListener,
    url: String,
    verifier: String,
    state: String,
    redirect: String,
    deadline: Instant,
}
impl BrowserLogin {
    pub fn authorization_url(&self) -> &str {
        &self.url
    }

    async fn new() -> Result<Self, String> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "No se pudo abrir el retorno local de Microsoft")?;
        let port = listener
            .local_addr()
            .map_err(|_| "Retorno local no disponible")?
            .port();
        // Microsoft matches localhost redirect URIs without considering the port;
        // `http://localhost/auth` is the redirect registered for Noxmera's client ID.
        let redirect = format!("http://localhost:{port}/auth");
        let verifier = random_secret()?;
        let state = random_secret()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = reqwest::Url::parse(AUTHORIZE).unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", CLIENT_ID),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("response_mode", "query"),
            ("scope", SCOPE),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ]);
        Ok(Self {
            listener,
            url: url.into(),
            verifier,
            state,
            redirect,
            deadline: Instant::now() + LIFETIME,
        })
    }

    async fn receive(self) -> Result<(String, String, String), String> {
        let result = timeout_at(self.deadline, async {
            loop {
                let (mut stream, peer) = self.listener.accept().await
                    .map_err(|_| "No se pudo recibir la respuesta de Microsoft")?;
                if !peer.ip().is_loopback() { continue; }
                // A stray tab, favicon or incomplete connection cannot consume the login.
                let callback = match timeout(Duration::from_secs(3), read_callback(&mut stream, &self)).await {
                    Ok(callback) => callback,
                    Err(_) => continue,
                };
                let (status, body) = match &callback {
                    Callback::Code(_) => ("200 OK", "Autorización recibida. Vuelve a Noxmera para terminar. Authorization received. Return to Noxmera to finish."),
                    Callback::Denied => ("200 OK", "Autorización cancelada. Puedes volver a Noxmera. Authorization cancelled. You can return to Noxmera."),
                    Callback::Other => ("404 Not Found", "Not found"),
                    Callback::Invalid => ("400 Bad Request", "Invalid authorization response"),
                };
                let reply = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = timeout(Duration::from_secs(1), stream.write_all(reply.as_bytes())).await;
                match callback {
                    Callback::Code(code) => return Ok((code, self.verifier, self.redirect)),
                    Callback::Denied => return Err("Autorización cancelada o rechazada en Microsoft".into()),
                    _ => {},
                }
            }
        }).await;
        result.map_err(|_| "El inicio de sesión caducó. Inténtalo de nuevo".to_owned())?
    }
}

fn random_secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "No se pudo preparar el inicio de sesión")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Debug, PartialEq)]
enum Callback {
    Code(String),
    Denied,
    Invalid,
    Other,
}

async fn read_callback(stream: &mut TcpStream, login: &BrowserLogin) -> Callback {
    let mut bytes = Vec::new();
    while bytes.len() < MAX_HEADERS {
        let mut chunk = [0u8; 512];
        let Ok(count) = stream.read(&mut chunk).await else {
            return Callback::Invalid;
        };
        if count == 0 {
            return Callback::Invalid;
        }
        bytes.extend_from_slice(&chunk[..count]);
        if bytes.windows(4).any(|part| part == b"\r\n\r\n") {
            return parse_callback(&bytes, login);
        }
    }
    Callback::Invalid
}

fn parse_callback(bytes: &[u8], login: &BrowserLogin) -> Callback {
    if bytes.len() > MAX_HEADERS {
        return Callback::Invalid;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Callback::Invalid;
    };
    let mut lines = text.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split_whitespace();
    let (Some("GET"), Some(target), Some("HTTP/1.1" | "HTTP/1.0")) =
        (request.next(), request.next(), request.next())
    else {
        return Callback::Invalid;
    };
    if request.next().is_some() || !target.starts_with('/') {
        return Callback::Invalid;
    }
    let redirect = reqwest::Url::parse(&login.redirect).unwrap();
    let expected_host = format!("localhost:{}", redirect.port().unwrap());
    let hosts: Vec<_> = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
        .collect();
    if hosts.len() != 1 || !hosts[0].1.trim().eq_ignore_ascii_case(&expected_host) {
        return Callback::Invalid;
    }
    let Ok(url) = reqwest::Url::parse(&format!("http://{expected_host}{target}")) else {
        return Callback::Invalid;
    };
    if url.path() != "/auth" {
        return Callback::Other;
    }
    let mut state = None;
    let mut code = None;
    let mut error = None;
    for (key, value) in url.query_pairs() {
        let field = match key.as_ref() {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if field.replace(value.into_owned()).is_some() {
            return Callback::Invalid;
        }
    }
    if state.as_deref() != Some(login.state.as_str()) {
        return Callback::Invalid;
    }
    if error.is_some() && code.is_none() {
        return Callback::Denied;
    }
    match code {
        Some(code) if error.is_none() && !code.is_empty() && code.len() <= 4096 => {
            Callback::Code(code)
        }
        _ => Callback::Invalid,
    }
}

impl AuthService {
    pub async fn begin_browser(&self) -> Result<BrowserLogin, String> {
        BrowserLogin::new().await
    }

    pub async fn wait_browser(&self, login: BrowserLogin) -> Result<MinecraftProfile, String> {
        let (code, verifier, redirect) = login.receive().await?;
        let tokens: OAuthTokens = self
            .success(
                crate::network::client().post(&self.endpoints.token).form(&[
                    ("client_id", CLIENT_ID),
                    ("grant_type", "authorization_code"),
                    ("code", &code),
                    ("redirect_uri", &redirect),
                    ("code_verifier", &verifier),
                ]),
                "Microsoft",
            )
            .await?;
        self.minecraft_login(&tokens.access_token, tokens.refresh_token)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(login: &BrowserLogin, target: &str) -> Vec<u8> {
        let port = reqwest::Url::parse(&login.redirect)
            .unwrap()
            .port()
            .unwrap();
        format!("GET {target} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n").into_bytes()
    }

    #[tokio::test]
    async fn browser_url_uses_unique_pkce_state_and_loopback_only() {
        let login = BrowserLogin::new().await.unwrap();
        let second = BrowserLogin::new().await.unwrap();
        let url = reqwest::Url::parse(login.authorization_url()).unwrap();
        let params: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(url.host_str(), Some("login.microsoftonline.com"));
        assert_eq!(params["client_id"], CLIENT_ID);
        assert_eq!(params["redirect_uri"], login.redirect);
        assert_eq!(params["response_type"], "code");
        assert_eq!(params["prompt"], "select_account");
        assert_eq!(params["code_challenge_method"], "S256");
        assert_eq!(
            params["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(login.verifier.as_bytes()))
        );
        assert_eq!(login.verifier.len(), 43);
        assert_ne!(login.verifier, second.verifier);
        assert_ne!(login.state, second.state);
        assert_eq!(
            login.listener.local_addr().unwrap().ip(),
            std::net::Ipv4Addr::LOCALHOST
        );
        assert!(!url.as_str().contains(&login.verifier));
    }

    #[tokio::test]
    async fn callback_requires_matching_state_host_path_and_unambiguous_parameters() {
        let login = BrowserLogin::new().await.unwrap();
        let good = format!("/auth?state={}&code=FAKE-CODE", login.state);
        assert_eq!(
            parse_callback(&request(&login, &good), &login),
            Callback::Code("FAKE-CODE".into())
        );
        for target in [
            "/auth?code=FAKE-CODE".to_owned(),
            "/auth?state=WRONG&code=FAKE-CODE".into(),
            format!("{good}&state={}", login.state),
            format!("{good}&code=SECOND"),
            format!("{good}&error=access_denied"),
            format!("/auth?state={}&code=", login.state),
            format!("/auth?state={}&code={}", login.state, "a".repeat(4097)),
        ] {
            assert_eq!(
                parse_callback(&request(&login, &target), &login),
                Callback::Invalid
            );
        }
        assert_eq!(
            parse_callback(&request(&login, "/favicon.ico"), &login),
            Callback::Other
        );
        assert_eq!(
            parse_callback(
                &request(
                    &login,
                    &format!(
                        "/auth?state={}&error=access_denied&error_description=FAKE-SECRET",
                        login.state
                    )
                ),
                &login
            ),
            Callback::Denied
        );
        let wrong_host = String::from_utf8(request(&login, &good))
            .unwrap()
            .replace("Host: localhost:", "Host: attacker.example:");
        assert_eq!(
            parse_callback(wrong_host.as_bytes(), &login),
            Callback::Invalid
        );
        assert_eq!(
            parse_callback(&vec![b'a'; MAX_HEADERS + 1], &login),
            Callback::Invalid
        );
    }

    #[tokio::test]
    async fn stray_connections_do_not_consume_login_and_responses_never_echo_codes() {
        let login = BrowserLogin::new().await.unwrap();
        let addr = login.listener.local_addr().unwrap();
        let bad = request(&login, "/auth?state=WRONG&code=FAKE-SECRET");
        let good = request(
            &login,
            &format!("/auth?state={}&code=FAKE-CODE", login.state),
        );
        let task = tokio::spawn(login.receive());
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(&bad).await.unwrap();
        let mut response = vec![];
        timeout(Duration::from_secs(2), stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.starts_with(b"HTTP/1.1 400"));
        assert!(!String::from_utf8_lossy(&response).contains("FAKE-SECRET"));
        drop(stream);
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(&good[..12]).await.unwrap();
        tokio::task::yield_now().await;
        stream.write_all(&good[12..]).await.unwrap();
        response.clear();
        timeout(Duration::from_secs(2), stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.starts_with(b"HTTP/1.1 200"));
        let text = String::from_utf8(response).unwrap();
        assert!(text.contains("Cache-Control: no-store"));
        assert!(!text.contains("FAKE-CODE"));
        assert_eq!(task.await.unwrap().unwrap().0, "FAKE-CODE");
        assert!(TcpStream::connect(addr).await.is_err());
    }

    #[tokio::test]
    async fn deadline_and_cancellation_close_the_local_receiver() {
        let mut login = BrowserLogin::new().await.unwrap();
        let addr = login.listener.local_addr().unwrap();
        login.deadline = Instant::now();
        assert!(login.receive().await.unwrap_err().contains("caducó"));
        assert!(TcpStream::connect(addr).await.is_err());
        let login = BrowserLogin::new().await.unwrap();
        let addr = login.listener.local_addr().unwrap();
        let task = tokio::spawn(login.receive());
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(TcpStream::connect(addr).await.is_err());
    }
}
