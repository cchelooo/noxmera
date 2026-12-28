//! The Global service: its address, signing in with the Minecraft account and its requests.
//! Sessions stay in memory only, and are dropped before they expire.
use super::*;
mod transport;
use crate::{InstanceStore, accounts::AccountStore, network};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub(super) use transport::{
    BatchPart, DOWNLOAD_BYTES, DOWNLOAD_PARTS, DOWNLOAD_SLOTS, DownloadLocation, HEADER,
    MAX_UPLOAD_SLOTS, PARTS, PAYLOAD,
};

// Manifests of large packs travel in these responses; still a bounded read.
const LIMIT: usize = 16 * 1024 * 1024;
const RETIRED: &str = "Global instance is no longer published";
// Public service address only. Credentials remain in the Worker and Minecraft vault.
const DEFAULT_ENDPOINT: &str = "https://noxmera-global.noxmera-launcher.workers.dev/";
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceSettings {
    pub endpoint: String,
}
impl ServiceSettings {
    pub fn default_endpoint() -> &'static str {
        option_env!("NOXMERA_GLOBAL_ENDPOINT")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(DEFAULT_ENDPOINT)
    }
    pub fn load(store: &InstanceStore) -> Result<Self, String> {
        let path = store.paths().root().join("global-service.json");
        if let Some(bytes) = crate::instance_files::read(&path, 8192)? {
            let mut value: Self =
                serde_json::from_slice(&bytes).map_err(|_| "Invalid Global service settings")?;
            if value.endpoint.trim().is_empty() {
                value.endpoint = Self::default_endpoint().into();
            }
            endpoint(&value.endpoint)?;
            Ok(value)
        } else {
            Ok(Self {
                endpoint: Self::default_endpoint().into(),
            })
        }
    }
    pub fn save(&self, store: &InstanceStore) -> Result<(), String> {
        if !self.endpoint.is_empty() {
            endpoint(&self.endpoint)?;
        }
        let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
        let path = store.paths().root().join("global-service.json");
        let before = crate::instance_files::read(&path, 8192)?;
        crate::instance_files::replace(
            &path,
            &serde_json::to_vec(self).map_err(|_| "Invalid Global service settings")?,
            before.as_deref(),
            8192,
        )
    }
}
fn endpoint(value: &str) -> Result<Url, String> {
    let url: Url = value
        .trim()
        .parse()
        .map_err(|_| "Invalid Global service address")?;
    let local = cfg!(debug_assertions)
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
    if (url.scheme() != "https" && !local)
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Global requires an HTTPS service address".into());
    }
    Ok(url)
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceStatus {
    pub schema: u32,
    pub publisher_uuid: String,
    pub repository: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    token: String,
    expires: u64,
    identity: Identity,
}
struct Cached {
    endpoint: String,
    session: Session,
    #[cfg(test)]
    downloads: Option<String>,
}
fn cache() -> &'static tokio::sync::Mutex<VecDeque<Cached>> {
    static CACHE: OnceLock<tokio::sync::Mutex<VecDeque<Cached>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}
fn unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Seconds this computer's clock is behind (`+`) or ahead (`-`) of Global's, as
/// measured at the last sign-in; `i64::MIN` until then.
static CLOCK_SKEW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);

/// How far this computer's clock is from Global's (seconds; positive when it runs
/// behind), once a sign-in has measured it.
pub fn clock_skew() -> Option<i64> {
    let skew = CLOCK_SKEW.load(std::sync::atomic::Ordering::Relaxed);
    (skew != i64::MIN).then_some(skew)
}

/// The service's lifetimes checked on the service's clock: a computer whose clock
/// is minutes off still signs in (Mojang's own checks happen server-side).
fn check_challenge(expires: u64, server_now: u64) -> Result<(), String> {
    if expires < server_now || expires > server_now + 180 {
        return Err("Invalid Global authentication challenge".into());
    }
    Ok(())
}
fn check_session(expires: u64, server_now: u64) -> Result<(), String> {
    // The session is issued a moment after the challenge's clock reading.
    if expires <= server_now || expires > server_now + 7200 + 60 {
        return Err("Invalid Global login response".into());
    }
    Ok(())
}
/// A server time in this computer's clock, for the session cache.
fn local_time(server_time: u64, skew: i64) -> u64 {
    server_time.saturating_add_signed(-skew)
}

#[derive(Clone)]
pub struct Client {
    endpoint: Url,
    http: reqwest::Client,
    token: Arc<str>,
    pub identity: Identity,
    #[cfg(test)]
    pub(super) downloads: Option<String>,
}
impl Client {
    #[cfg(test)]
    pub(super) async fn fixture(endpoint: &str, identity: Identity, token: String) {
        cache().lock().await.push_back(Cached {
            endpoint: endpoint.into(),
            session: Session {
                token,
                expires: unix() + 3600,
                identity,
            },
            downloads: Some(endpoint.trim_end_matches('/').into()),
        });
    }
    pub async fn connect(store: &InstanceStore) -> Result<Self, String> {
        let read = store.clone();
        let (settings, account) = tokio::task::spawn_blocking(move || {
            Ok::<_, String>((
                ServiceSettings::load(&read)?,
                AccountStore::new(read.paths().clone()).load()?,
            ))
        })
        .await
        .map_err(|_| "Could not read Global settings")??;
        if settings.endpoint.is_empty() {
            return Err("Global service is not configured yet".into());
        }
        let profile = account
            .profile
            .ok_or("Sign in with Minecraft to use Global")?;
        let actor = Identity {
            uuid: uuid(&profile.uuid)?,
            name: profile.name.clone(),
        };
        actor.validate()?;
        let endpoint = endpoint(&settings.endpoint)?;
        // Every connection shares one pool, so each operation skips a new TLS handshake.
        static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
        let http = crate::network::shared(&HTTP, || {
            reqwest::Client::builder()
                .user_agent(concat!("NoxmeraGlobal/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(180))
                // Up to eight parallel transfers reuse their connections (TLS once).
                .pool_max_idle_per_host(8)
                .redirect(reqwest::redirect::Policy::none())
                .build()
        })
        .map_err(|_| "Could not prepare Global connection")?;
        let mut sessions = cache().lock().await;
        sessions.retain(|cached| cached.session.expires > unix() + 30);
        if let Some(cached) = sessions.iter().find(|cached| {
            cached.endpoint == endpoint.as_str() && cached.session.identity.uuid == actor.uuid
        }) {
            return Ok(Self {
                endpoint,
                http,
                token: cached.session.token.clone().into(),
                identity: cached.session.identity.clone(),
                #[cfg(test)]
                downloads: cached.downloads.clone(),
            });
        }
        let original = profile.clone();
        let refreshed = crate::auth::AuthService::default()
            .validate(profile)
            .await?;
        let actor = Identity {
            uuid: uuid(&refreshed.uuid)?,
            name: refreshed.name.clone(),
        };
        actor.validate()?;
        if original.name != refreshed.name
            || original.uuid != refreshed.uuid
            || original.skin_url != refreshed.skin_url
            || original.access_token != refreshed.access_token
            || original.refresh_token != refreshed.refresh_token
        {
            let writer = AccountStore::new(store.paths().clone());
            let expected = account.revision;
            let persisted = refreshed.clone();
            tokio::task::spawn_blocking(move || writer.update_profile(&persisted, &expected))
                .await
                .map_err(|_| "Could not validate Minecraft account")??;
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Challenge {
            id: String,
            server_id: String,
            expires: u64,
        }
        let (challenge, server_now): (Challenge, _) = read_response_dated(
            http.post(
                endpoint
                    .join("v1/auth/challenge")
                    .map_err(|_| "Invalid service path")?,
            )
            .json(&actor),
        )
        .await?;
        let local_now = unix();
        let server_now = server_now.unwrap_or(local_now);
        let skew = server_now as i64 - local_now as i64;
        CLOCK_SKEW.store(skew, std::sync::atomic::Ordering::Relaxed);
        if skew.abs() >= 60 {
            log::warn!("Global: this computer's clock is {skew} s off the service's");
        }
        validate_hex(&challenge.id, 32)?;
        validate_hex(&challenge.server_id, 40)?;
        use sha1::{Digest, Sha1};
        let proof = format!(
            "Noxmera Global v1\n{}\n{}",
            endpoint.origin().ascii_serialization(),
            challenge.id
        );
        if hex::encode(Sha1::digest(proof.as_bytes())) != challenge.server_id {
            return Err("Global authentication challenge belongs to another service".into());
        }
        check_challenge(challenge.expires, server_now)?;
        let proof = super::certificate::proof(
            &http,
            &refreshed,
            &endpoint.origin().ascii_serialization(),
            &challenge.id,
            &store.paths().root().join("global-signed-profile.json"),
        )
        .await?;
        let session: Session = read_response(
            http.post(
                endpoint
                    .join("v1/auth/complete")
                    .map_err(|_| "Invalid service path")?,
            )
            .json(&proof),
        )
        .await?;
        let mut session = session;
        session.identity.validate()?;
        validate_hex(&session.token, 64)?;
        if session.identity.uuid != actor.uuid {
            return Err("Invalid Global login response".into());
        }
        check_session(session.expires, server_now)?;
        // Cached sessions are compared with this computer's clock.
        session.expires = local_time(session.expires, skew);
        let result = Self {
            endpoint: endpoint.clone(),
            http,
            token: session.token.clone().into(),
            identity: session.identity.clone(),
            #[cfg(test)]
            downloads: None,
        };
        sessions.push_back(Cached {
            endpoint: endpoint.to_string(),
            session,
            #[cfg(test)]
            downloads: None,
        });
        while sessions.len() > 8 {
            sessions.pop_front();
        }
        Ok(result)
    }
    pub fn endpoint(&self) -> &str {
        self.endpoint.as_str()
    }
    pub(crate) fn curseforge_request(
        &self,
        method: Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, String> {
        if !path.starts_with('/') || path.contains(['?', '#', '\\']) || path.contains("..") {
            return Err("Invalid CurseForge service path".into());
        }
        let url = self
            .endpoint
            .join(&format!("v1/curseforge{path}"))
            .map_err(|_| "Invalid CurseForge service path")?;
        Ok(self
            .http
            .request(method, url)
            .bearer_auth(&*self.token)
            .timeout(Duration::from_secs(30)))
    }
    async fn api<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, String> {
        let url = self
            .endpoint
            .join(&format!("v1/{path}"))
            .map_err(|_| "Invalid Global path")?;
        let mut request = self.http.request(method, url).bearer_auth(&*self.token);
        request = request.header("X-Noxmera-Transfer", "2");
        if path == "instances" {
            request = request.header("X-Noxmera-Resume", "1");
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let result = read_response(request).await;
        if result.as_ref().is_err_and(|error| {
            error.contains("Global login expired") || error.contains("Sign in with Minecraft")
        }) {
            cache().lock().await.retain(|cached| {
                cached.endpoint != self.endpoint.as_str()
                    || cached.session.identity.uuid != self.identity.uuid
            });
        }
        result
    }
    pub async fn status(&self) -> Result<ServiceStatus, String> {
        let status: ServiceStatus = self.api(Method::GET, "status", None).await?;
        validate_hex(&status.publisher_uuid, 32)?;
        if status.schema != SCHEMA || status.repository.len() > 256 {
            return Err("Invalid Global service status".into());
        }
        Ok(status)
    }
    pub async fn capabilities(&self) -> Result<Capabilities, String> {
        match self.optional_get("capabilities").await? {
            Some(value) => Ok(value),
            None => {
                let status = self.status().await?;
                Ok(Capabilities {
                    can_publish: status.publisher_uuid == self.identity.uuid,
                    is_admin: false,
                    legacy: true,
                })
            }
        }
    }
    pub async fn publishers(&self) -> Result<Vec<Publisher>, String> {
        let users: Vec<Publisher> = self.api(Method::GET, "publishers", None).await?;
        if users.len() > 2048 {
            return Err("Too many Global users".into());
        }
        for user in &users {
            user.identity().validate()?;
        }
        Ok(users)
    }
    pub async fn set_publisher(&self, id: &str, enabled: bool) -> Result<(), String> {
        validate_hex(id, 32)?;
        let _: Vec<Publisher> = self
            .api(
                Method::POST,
                "publishers",
                Some(serde_json::json!({"uuid":id,"enabled":enabled})),
            )
            .await?;
        Ok(())
    }
    pub async fn artwork(&self, id: &str) -> Result<Option<Artwork>, String> {
        validate_hex(id, 32)?;
        let value: Option<Artwork> = self
            .optional_get::<Option<Artwork>>(&format!("instances/{id}/artwork"))
            .await?
            .flatten();
        if let Some(value) = &value {
            value.validate()?;
        }
        Ok(value)
    }
    /// Optional extensions can be absent on the deployed v1 service. Only HTTP
    /// 404 negotiates legacy behavior; denied access, outages and invalid JSON fail.
    async fn optional_get<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, String> {
        let url = self
            .endpoint
            .join(&format!("v1/{path}"))
            .map_err(|_| "Invalid Global path")?;
        let (status, bytes) =
            network::response_with_status(self.http.get(url).bearer_auth(&*self.token), LIMIT)
                .await
                .map_err(|_| "Could not connect to Global")?;
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let result = decode_response(status, &bytes).map(Some);
        if result.as_ref().is_err_and(|error| {
            error.contains("Global login expired") || error.contains("Sign in with Minecraft")
        }) {
            cache().lock().await.retain(|cached| {
                cached.endpoint != self.endpoint.as_str()
                    || cached.session.identity.uuid != self.identity.uuid
            });
        }
        result
    }
    pub async fn set_artwork(
        &self,
        id: &str,
        reference: Option<&str>,
        revision: u64,
    ) -> Result<(), String> {
        validate_hex(id, 32)?;
        let _: Artwork = self
            .api(
                Method::POST,
                &format!("instances/{id}/artwork"),
                Some(serde_json::json!({"reference":reference,"expected_revision":revision})),
            )
            .await?;
        Ok(())
    }
    pub async fn catalog(&self) -> Result<Vec<Summary>, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Page {
            entries: Vec<Summary>,
            next_offset: Option<usize>,
        }
        let mut result = vec![];
        let mut offset = 0;
        for _ in 0..25 {
            let page: Page = self
                .api(Method::GET, &format!("catalog?offset={offset}"), None)
                .await?;
            if page.entries.len() > 40 {
                return Err("Invalid Global catalog page".into());
            }
            for entry in &page.entries {
                entry.validate()?;
            }
            result.extend(page.entries);
            match page.next_offset {
                Some(next) if next == offset + 40 => offset = next,
                None => return Ok(result),
                _ => return Err("Invalid Global catalog pagination".into()),
            }
        }
        Err("Global catalog exceeds its size limit".into())
    }
    pub async fn details(&self, id: &str) -> Result<Details, String> {
        validate_hex(id, 32)?;
        if let Some(value) = self
            .optional_get::<Details>(&format!("instances/{id}/pack"))
            .await?
        {
            value.validate()?;
            value.access.can_update(id, &self.identity.uuid)?;
            return Ok(value);
        }
        let value: Details = match self
            .optional_get(&format!("instances/{id}/content"))
            .await?
        {
            Some(value) => value,
            None => {
                self.api(Method::GET, &format!("instances/{id}"), None)
                    .await?
            }
        };
        value.validate()?;
        value.access.can_update(id, &self.identity.uuid)?;
        Ok(value)
    }
    pub(super) async fn details_if_published(&self, id: &str) -> Result<Option<Details>, String> {
        match self.details(id).await {
            Ok(value) => Ok(Some(value)),
            Err(error) if error == RETIRED => Ok(None),
            Err(error) => Err(error),
        }
    }
    pub async fn create(&self, source: &Manifest) -> Result<Access, String> {
        let value:Access=self.api(Method::POST,"instances",Some(serde_json::json!({"name":source.name,"minecraft":source.minecraft,"loader":source.loader,"loader_version":source.loader_version}))).await?;
        value.validate()?;
        value.can_manage(&self.identity.uuid)?;
        Ok(value)
    }
    pub async fn publish(&self, source: &Manifest) -> Result<Details, String> {
        source.validate()?;
        let pack_supported = self.pack_supported().await?;
        if !pack_supported && !source.content.pack_files.is_empty() {
            return Err("Sharing modpack configuration requires the Global service update".into());
        }
        let supported = self.content_supported().await?;
        if !supported && !source.content.is_empty() {
            return Err(
                "Shared servers and resource packs require the Global service update".into(),
            );
        }
        let action = if pack_supported {
            "pack"
        } else if supported {
            "content"
        } else {
            "publish"
        };
        let value: Details = self
            .api(
                Method::POST,
                &format!("instances/{}/{action}", source.instance_id),
                Some(serde_json::to_value(source).map_err(|_| "Invalid manifest")?),
            )
            .await?;
        value.validate()?;
        if value.manifest != *source {
            return Err("Published Global manifest does not match".into());
        }
        Ok(value)
    }
    pub async fn content_supported(&self) -> Result<bool, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Feature {
            enabled: bool,
        }
        Ok(self
            .optional_get::<Feature>("content-capabilities")
            .await?
            .is_some_and(|value| value.enabled))
    }
    pub async fn pack_supported(&self) -> Result<bool, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Feature {
            enabled: bool,
        }
        Ok(self
            .optional_get::<Feature>("pack-capabilities")
            .await?
            .is_some_and(|value| value.enabled))
    }
    pub async fn can_retire(&self) -> Result<bool, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Moderation {
            can_retire: bool,
        }
        Ok(self
            .optional_get::<Moderation>("moderation-capabilities")
            .await?
            .is_some_and(|value| value.can_retire))
    }
    pub async fn admin_retire(&self, id: &str, expected_revision: u64) -> Result<(), String> {
        validate_hex(id, 32)?;
        let _: serde_json::Value = self
            .api(
                Method::POST,
                &format!("instances/{id}/admin-retire"),
                Some(serde_json::json!({"expected_revision":expected_revision})),
            )
            .await?;
        Ok(())
    }
    pub async fn upload(&self, id: &str, hash: &str, bytes: Vec<u8>) -> Result<(), String> {
        validate_hex(id, 32)?;
        validate_hex(hash, 64)?;
        let response: serde_json::Value = read_response(
            self.http
                .put(
                    self.endpoint
                        .join(&format!("v1/instances/{id}/chunks/{hash}"))
                        .map_err(|_| "Invalid path")?,
                )
                .bearer_auth(&*self.token)
                .header("Content-Type", "application/octet-stream")
                .body(bytes),
        )
        .await?;
        if response["stored"] != true {
            return Err("Global mod chunk was not stored".into());
        }
        Ok(())
    }
    pub async fn chunk_url(&self, id: &str, chunk: &Chunk) -> Result<String, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Location {
            url: String,
            size: u64,
            sha256: String,
        }
        validate_hex(id, 32)?;
        validate_hex(&chunk.sha256, 64)?;
        let result: Location = self
            .api(
                Method::GET,
                &format!("instances/{id}/chunks/{}", chunk.sha256),
                None,
            )
            .await?;
        if result.size != chunk.size || result.sha256 != chunk.sha256 {
            return Err("Invalid Global chunk response".into());
        }
        let url: Url = result
            .url
            .parse()
            .map_err(|_| "Invalid Global download address")?;
        let suffix = format!(
            "/releases/download/noxmera-global-{id}/{}.bin",
            chunk.sha256
        );
        if url.scheme() != "https"
            || url.host_str() != Some("github.com")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.path().ends_with(&suffix)
        {
            return Err("Global download is outside its GitHub release".into());
        }
        #[cfg(test)]
        if let Some(base) = &self.downloads {
            return Ok(format!("{base}/download/{}", chunk.sha256));
        }
        Ok(result.url)
    }
    pub async fn members(&self, id: &str) -> Result<Vec<Member>, String> {
        validate_hex(id, 32)?;
        let value: Vec<Member> = self
            .api(Method::GET, &format!("instances/{id}/members"), None)
            .await?;
        if value.len() > 2048 {
            return Err("Too many Global members".into());
        }
        for member in &value {
            Identity {
                uuid: member.uuid.clone(),
                name: member.name.clone(),
            }
            .validate()?;
        }
        Ok(value)
    }
    pub async fn set_role(
        &self,
        id: &str,
        member: &Identity,
        role: Role,
        revision: u64,
    ) -> Result<Access, String> {
        validate_hex(id, 32)?;
        member.validate()?;
        let result:Access=self.api(Method::POST,&format!("instances/{id}/members"),Some(serde_json::json!({"uuid":member.uuid,"name":member.name,"role":role,"expected_revision":revision}))).await?;
        result.validate()?;
        if result.instance_id != id {
            return Err("Global permissions belong to another instance".into());
        }
        Ok(result)
    }
    pub async fn report(&self, id: &str, revision: u64) -> Result<(), String> {
        validate_hex(id, 32)?;
        let _: serde_json::Value = self
            .api(
                Method::POST,
                &format!("instances/{id}/membership"),
                Some(serde_json::json!({"installed_revision":revision})),
            )
            .await?;
        Ok(())
    }
    pub async fn unfollow(&self, id: &str) -> Result<(), String> {
        validate_hex(id, 32)?;
        let _: serde_json::Value = self
            .api(Method::DELETE, &format!("instances/{id}/membership"), None)
            .await?;
        Ok(())
    }
    /// Shared instances: an authenticated JSON call under `v1/shares`.
    pub(super) async fn share_api<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, String> {
        self.api(method, path, body).await
    }
    /// Shared instances: upload one chunk of a share being created.
    pub(super) async fn put_share_chunk(
        &self,
        token: &str,
        hash: &str,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        validate_hex(token, 32)?;
        validate_hex(hash, 64)?;
        let response: serde_json::Value = read_response(
            self.http
                .put(
                    self.endpoint
                        .join(&format!("v1/shares/{token}/chunks/{hash}"))
                        .map_err(|_| "Invalid path")?,
                )
                .bearer_auth(&*self.token)
                .header("Content-Type", "application/octet-stream")
                .body(bytes),
        )
        .await?;
        if response["stored"] != true {
            return Err("The shared file was not stored".into());
        }
        Ok(())
    }
    /// Shared instances: download one chunk of exactly `size` bytes.
    pub(super) async fn share_chunk(
        &self,
        token: &str,
        hash: &str,
        size: usize,
    ) -> Result<Vec<u8>, String> {
        validate_hex(token, 32)?;
        validate_hex(hash, 64)?;
        let url = self
            .endpoint
            .join(&format!("v1/shares/{token}/chunks/{hash}"))
            .map_err(|_| "Invalid Global path")?;
        let (status, bytes) =
            network::response_with_status(self.http.get(url).bearer_auth(&*self.token), size)
                .await
                .map_err(|_| "Could not connect to Global")?;
        if !status.is_success() {
            return decode_response::<serde_json::Value>(status, &bytes).map(|_| Vec::new());
        }
        if bytes.len() != size
            || hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes)) != hash
        {
            return Err("A shared file does not match its hash".into());
        }
        Ok(bytes)
    }
    pub async fn unpublish(&self, id: &str) -> Result<(), String> {
        validate_hex(id, 32)?;
        let _: serde_json::Value = self
            .api(Method::DELETE, &format!("instances/{id}"), None)
            .await?;
        Ok(())
    }
}
/// [`read_response`] plus the service's clock (its `Date` header), when it sent one.
async fn read_response_dated<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> Result<(T, Option<u64>), String> {
    let (status, bytes, date) = network::response_with_date(request, LIMIT)
        .await
        .map_err(|_| "Could not connect to Global")?;
    Ok((decode_response(status, &bytes)?, date))
}
async fn read_response<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, String> {
    let (status, bytes) = network::response_with_status(request, LIMIT)
        .await
        .map_err(|_| "Could not connect to Global")?;
    decode_response(status, &bytes)
}
fn decode_response<T: DeserializeOwned>(
    status: reqwest::StatusCode,
    bytes: &[u8],
) -> Result<T, String> {
    if !status.is_success() {
        #[derive(Deserialize)]
        struct Error {
            error: String,
        }
        return Err(serde_json::from_slice::<Error>(bytes)
            .ok()
            .filter(|error| {
                error.error.len() <= 512
                    && !error.error.chars().any(char::is_control)
                    && (error.error != RETIRED || status == reqwest::StatusCode::NOT_FOUND)
            })
            .map(|error| error.error)
            .unwrap_or_else(|| format!("Global service returned HTTP {}", status.as_u16())));
    }
    serde_json::from_slice(bytes).map_err(|_| "Invalid Global service response".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sign_in_lifetimes_follow_the_service_clock_not_this_computer() {
        let server = 1_796_529_000;
        // The service issues a challenge for 120 s and a session for an hour.
        for local in [
            server - 600,
            server - 90,
            server,
            server + 150,
            server + 3600,
        ] {
            let skew = server as i64 - local as i64;
            assert!(
                check_challenge(server + 120, server).is_ok(),
                "local {local}"
            );
            assert!(check_session(server + 3600, server).is_ok());
            // The cached session expires at the same instant on this clock.
            assert_eq!(local_time(server + 3600, skew), local + 3600);
        }
        assert!(check_challenge(server - 1, server).is_err());
        assert!(check_challenge(server + 181, server).is_err());
        assert!(check_session(server, server).is_err());
        assert!(check_session(server + 7200 + 61, server).is_err());
    }
    #[tokio::test]
    async fn retirement_requires_the_explicit_404_and_keeps_links_on_denial_or_outage() {
        let retired = r#"{"error":"Global instance is no longer published"}"#;
        let missing = r#"{"error":"Unknown Global endpoint"}"#;
        let (url, _, task) = super::super::http_test::responses(vec![
            (403, r#"{"error":"Denied"}"#),
            (503, retired),
            (404, missing),
            (404, missing),
            (404, missing),
            (404, retired),
            (404, retired),
            (404, retired),
        ])
        .await;
        let client = Client {
            endpoint: format!("{url}/").parse().unwrap(),
            http: reqwest::Client::new(),
            token: "fixture".into(),
            identity: Identity {
                uuid: "1".repeat(32),
                name: "Owner".into(),
            },
            downloads: None,
        };
        let (_temp, store, root, mut bound) = super::super::local::tests::fixture();
        bound.endpoint = client.endpoint().into();
        super::super::local::save_binding(&root, &bound).unwrap();
        for expected in [
            "Denied",
            "Global service returned HTTP 503",
            "Unknown Global endpoint",
        ] {
            assert_eq!(
                super::super::refresh_with_client(&store, "Pack", &client)
                    .await
                    .unwrap_err(),
                expected
            );
            assert_eq!(
                super::super::binding(&store, "Pack").unwrap(),
                Some(bound.clone())
            );
        }
        assert!(
            super::super::refresh_with_client(&store, "Pack", &client)
                .await
                .unwrap()
                .is_none()
        );
        assert!(super::super::binding(&store, "Pack").unwrap().is_none());
        assert!(root.join("mods/old.jar").exists());
        assert_eq!(
            std::fs::read(root.join("saves/world/level.dat")).unwrap(),
            b"world"
        );
        task.await.unwrap();
    }
    #[test]
    fn default_missing_empty_and_custom_connection_settings_do_not_change_user_data() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        let path = root.path().join("global-service.json");
        assert_eq!(
            ServiceSettings::load(&store).unwrap().endpoint,
            ServiceSettings::default_endpoint()
        );
        assert!(!path.exists());
        std::fs::write(&path, b"{\"endpoint\":\"\"}").unwrap();
        assert_eq!(
            ServiceSettings::load(&store).unwrap().endpoint,
            ServiceSettings::default_endpoint()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"endpoint\":\"\"}");
        ServiceSettings {
            endpoint: "https://example.test/".into(),
        }
        .save(&store)
        .unwrap();
        assert_eq!(
            ServiceSettings::load(&store).unwrap().endpoint,
            "https://example.test/"
        );
        ServiceSettings {
            endpoint: String::new(),
        }
        .save(&store)
        .unwrap();
        assert_eq!(
            ServiceSettings::load(&store).unwrap().endpoint,
            ServiceSettings::default_endpoint()
        );
    }
    #[tokio::test]
    async fn pack_details_still_read_a_strict_v1_service_after_two_missing_extensions() {
        let body=serde_json::json!({"manifest":{"schema":1,"instance_id":"a".repeat(32),"revision":1,"name":"Old pack","minecraft":"1.21.1","loader":null,"loader_version":null,"mods":[]},"access":{"schema":1,"instance_id":"a".repeat(32),"revision":1,"owner":{"uuid":"1".repeat(32),"name":"Owner"},"editors":{},"blocked":[]}}).to_string();
        let (url, count, task) =
            super::super::http_test::responses(vec![(404, "{}"), (404, "{}"), (200, &body)]).await;
        let client = Client {
            endpoint: format!("{url}/").parse().unwrap(),
            http: reqwest::Client::new(),
            token: "fixture".into(),
            identity: Identity {
                uuid: "1".repeat(32),
                name: "Owner".into(),
            },
            downloads: None,
        };
        let details = client.details(&"a".repeat(32)).await.unwrap();
        assert_eq!(details.manifest.name, "Old pack");
        task.await.unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 3);
    }
    #[tokio::test]
    async fn pack_negotiation_keeps_denials_and_service_errors_instead_of_falling_back() {
        let (url, count, task) = super::super::http_test::responses(vec![
            (404, r#"{"error":"Unknown Global endpoint"}"#),
            (200, r#"{"enabled":true}"#),
            (403, r#"{"error":"Denied"}"#),
            (503, r#"{"error":"Unavailable"}"#),
            (200, "{}"),
            (409, r#"{"error":"Update the launcher"}"#),
        ])
        .await;
        let client = Client {
            endpoint: format!("{url}/").parse().unwrap(),
            http: reqwest::Client::new(),
            token: "fixture".into(),
            identity: Identity {
                uuid: "1".repeat(32),
                name: "Owner".into(),
            },
            downloads: None,
        };
        assert!(!client.pack_supported().await.unwrap());
        assert!(client.pack_supported().await.unwrap());
        assert_eq!(client.pack_supported().await.unwrap_err(), "Denied");
        assert_eq!(client.pack_supported().await.unwrap_err(), "Unavailable");
        assert_eq!(
            client.pack_supported().await.unwrap_err(),
            "Invalid Global service response"
        );
        assert_eq!(
            client.details(&"a".repeat(32)).await.unwrap_err(),
            "Update the launcher"
        );
        task.await.unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 6);
    }
    #[tokio::test]
    async fn moderation_capability_falls_back_only_when_the_endpoint_is_missing() {
        let (url, _, task) = super::super::http_test::responses(vec![
            (404, r#"{"error":"Unknown Global endpoint"}"#),
            (200, r#"{"can_retire":true}"#),
            (403, r#"{"error":"Denied"}"#),
            (503, r#"{"error":"Unavailable"}"#),
            (200, "{}"),
        ])
        .await;
        let client = Client {
            endpoint: format!("{url}/").parse().unwrap(),
            http: reqwest::Client::new(),
            token: "fixture".into(),
            identity: Identity {
                uuid: "1".repeat(32),
                name: "Owner".into(),
            },
            downloads: None,
        };
        assert!(!client.can_retire().await.unwrap());
        assert!(client.can_retire().await.unwrap());
        assert_eq!(client.can_retire().await.unwrap_err(), "Denied");
        assert_eq!(client.can_retire().await.unwrap_err(), "Unavailable");
        assert_eq!(
            client.can_retire().await.unwrap_err(),
            "Invalid Global service response"
        );
        task.await.unwrap();
    }
    #[tokio::test]
    async fn legacy_extensions_only_fall_back_on_404_and_keep_denials_and_errors() {
        let (url,count,task)=super::super::http_test::responses(vec![
            (404,r#"{"error":"Unknown Global endpoint"}"#),
            (200,r#"{"schema":1,"publisher_uuid":"11111111111111111111111111111111","repository":"owner/downloads"}"#),
            (404,r#"{"error":"Unknown Global endpoint"}"#),
            (403,r#"{"error":"Denied"}"#),
            (503,r#"{"error":"Unavailable"}"#),
            (200,"{}"),
            (401,r#"{"error":"Global login expired"}"#),
        ]).await;
        let client = Client {
            endpoint: format!("{url}/").parse().unwrap(),
            http: reqwest::Client::new(),
            token: "fixture".into(),
            identity: Identity {
                uuid: "1".repeat(32),
                name: "Owner".into(),
            },
            downloads: None,
        };
        let capabilities = client.capabilities().await.unwrap();
        assert!(capabilities.legacy && capabilities.can_publish);
        assert!(!capabilities.is_admin);
        assert!(client.artwork(&"a".repeat(32)).await.unwrap().is_none());
        assert_eq!(client.capabilities().await.unwrap_err(), "Denied");
        assert_eq!(client.capabilities().await.unwrap_err(), "Unavailable");
        assert_eq!(
            client.capabilities().await.unwrap_err(),
            "Invalid Global service response"
        );
        Client::fixture(
            client.endpoint.as_str(),
            client.identity.clone(),
            "fixture".into(),
        )
        .await;
        assert!(
            cache()
                .lock()
                .await
                .iter()
                .any(|entry| entry.endpoint == client.endpoint.as_str())
        );
        assert_eq!(
            client.content_supported().await.unwrap_err(),
            "Global login expired"
        );
        assert!(
            !cache()
                .lock()
                .await
                .iter()
                .any(|entry| entry.endpoint == client.endpoint.as_str())
        );
        task.await.unwrap();
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 7);
    }
}
