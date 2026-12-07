//! Bounded PNG library and official Minecraft skin/cape operations.
use crate::{
    LauncherPaths,
    accounts::{AccountRevision, AccountStore, MinecraftProfile},
    auth::AuthService,
    network,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_PNG: usize = 128 * 1024;
pub const MAX_SKINS: usize = 512;
const PROFILE: &str = "https://api.minecraftservices.com/minecraft/profile";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    #[default]
    #[serde(alias = "CLASSIC")]
    Classic,
    #[serde(alias = "SLIM")]
    Slim,
}
impl Model {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Slim => "slim",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibrarySkin {
    pub id: String,
    pub name: String,
    pub model: Model,
}
#[derive(Clone)]
pub struct SkinStore {
    root: PathBuf,
}
impl SkinStore {
    pub fn new(paths: &LauncherPaths) -> Self {
        Self {
            root: paths.skins(),
        }
    }
    pub fn folder(&self) -> Result<PathBuf, String> {
        reject_link(&self.root)?;
        fs::create_dir_all(&self.root).map_err(|_| "Could not create the skins folder")?;
        Ok(self.root.clone())
    }
    fn cache_path(&self, url: &str) -> Result<PathBuf, String> {
        let folder = self.folder()?.join("textures");
        reject_link(&folder)?;
        fs::create_dir_all(&folder).map_err(|_| "Could not create texture cache")?;
        Ok(folder.join(format!("{:x}.png", Sha256::digest(url.as_bytes()))))
    }
    /// Immutable texture URLs can be reused across page visits and offline starts.
    pub fn cached_texture(&self, url: &str) -> Result<Vec<u8>, String> {
        let bytes = read_bounded(&self.cache_path(url)?, MAX_PNG)?;
        decode_png(&bytes)?;
        Ok(bytes)
    }
    pub async fn texture(&self, url: &str) -> Result<Vec<u8>, String> {
        let store = self.clone();
        let address = url.to_owned();
        if let Ok(Ok(bytes)) =
            tokio::task::spawn_blocking(move || store.cached_texture(&address)).await
        {
            return Ok(bytes);
        }
        let bytes = download(url).await?;
        decode_png(&bytes)?;
        let store = self.clone();
        let address = url.to_owned();
        let cached = bytes.clone();
        // Cache failures must not prevent displaying a successfully downloaded texture.
        let _ = tokio::task::spawn_blocking(move || store.cache_texture(&address, &cached)).await;
        Ok(bytes)
    }
    fn cache_texture(&self, url: &str, bytes: &[u8]) -> Result<(), String> {
        decode_png(bytes)?;
        let path = self.cache_path(url)?;
        let mut entries = fs::read_dir(path.parent().ok_or("Invalid texture cache")?)
            .map_err(|_| "Could not read texture cache")?
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "png"))
            .map(|entry| {
                (
                    entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::UNIX_EPOCH),
                    entry.path(),
                )
            })
            .collect::<Vec<_>>();
        entries.sort_by_key(|(time, _)| *time);
        // Bound the disk cache independently of the view-owned decoded images.
        let remove = entries.len().saturating_sub(127);
        for (_, old) in entries.into_iter().take(remove) {
            let _ = fs::remove_file(old);
        }
        atomic_write(&path, bytes)
    }
    pub fn cached_appearance(&self, account: &AccountStore) -> Option<Appearance> {
        let uuid = account.load().ok()?.profile?.uuid;
        let bytes = read_bounded(&self.folder().ok()?.join("appearance-cache"), 64 * 1024).ok()?;
        let appearance: Appearance = serde_json::from_slice(&bytes).ok()?;
        (appearance.id == uuid).then_some(appearance)
    }
    pub fn cache_appearance(&self, appearance: &Appearance) -> Result<(), String> {
        let bytes = serde_json::to_vec(appearance).map_err(|_| "Could not cache appearance")?;
        if bytes.len() > 64 * 1024 {
            return Err("Appearance exceeds cache limit".into());
        }
        atomic_write(&self.folder()?.join("appearance-cache"), &bytes)
    }
    fn path(&self, id: &str, ext: &str) -> Result<PathBuf, String> {
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid skin identifier".into());
        }
        Ok(self.folder()?.join(format!("{id}.{ext}")))
    }
    pub fn list(&self) -> Result<Vec<LibrarySkin>, String> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(self.folder()?).map_err(|_| "Could not read the skins folder")? {
            let entry = entry.map_err(|_| "Could not read a skin entry")?;
            if entry.path().extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let bytes = read_bounded(&entry.path(), 4096)?;
            let skin: LibrarySkin =
                serde_json::from_slice(&bytes).map_err(|_| "Invalid skin metadata")?;
            if self.path(&skin.id, "json")? != entry.path() {
                return Err("Invalid skin metadata identifier".into());
            }
            let date = fs::metadata(self.path(&skin.id, "png")?)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            entries.push((date, skin));
            if entries.len() > MAX_SKINS {
                return Err("The skin library limit is 512 skins".into());
            }
        }
        entries.sort_by_key(|(date, skin)| (*date, skin.id.clone()));
        Ok(entries.into_iter().map(|(_, skin)| skin).collect())
    }
    pub fn read(&self, id: &str) -> Result<Vec<u8>, String> {
        read_bounded(&self.path(id, "png")?, MAX_PNG)
    }
    pub fn image_path(&self, id: &str) -> Result<PathBuf, String> {
        let path = self.path(id, "png")?;
        decode_skin(&read_bounded(&path, MAX_PNG)?)?;
        Ok(path)
    }
    pub fn rename(&self, id: &str, name: &str) -> Result<LibrarySkin, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("Skin name must contain 1–80 characters without control characters".into());
        }
        let path = self.path(id, "json")?;
        let mut skin: LibrarySkin = serde_json::from_slice(&read_bounded(&path, 4096)?)
            .map_err(|_| "Invalid skin metadata")?;
        if skin.id != id {
            return Err("Invalid skin metadata identifier".into());
        }
        self.image_path(id)?;
        skin.name = name.to_owned();
        atomic_write(
            &path,
            &serde_json::to_vec(&skin).map_err(|_| "Could not save skin metadata")?,
        )?;
        Ok(skin)
    }
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let meta = self.path(id, "json")?;
        let image = self.path(id, "png")?;
        // Validate both paths before removing either file. The metadata goes first, so
        // the entry is either fully listed or gone; a missing PNG still allows cleaning
        // up the entry after an interrupted deletion.
        reject_link(&meta)?;
        reject_link(&image)?;
        let saved = read_bounded(&meta, 4096)?;
        fs::remove_file(&meta).map_err(|_| "Could not delete skin metadata")?;
        if !image.exists() {
            return Ok(());
        }
        match crate::trash::move_one_to_trash(&image) {
            Ok(()) => Ok(()),
            Err(_) => {
                // Keep the entry rather than reporting a deletion that did not happen.
                atomic_write(&meta, &saved)?;
                Err("Could not delete skin image".into())
            }
        }
    }
    pub fn import_file(&self, path: &Path) -> Result<LibrarySkin, String> {
        let bytes = read_bounded(path, MAX_PNG)?;
        self.import(
            &bytes,
            path.file_stem().and_then(|s| s.to_str()).unwrap_or("Skin"),
            None,
        )
    }
    pub fn import(
        &self,
        bytes: &[u8],
        name: &str,
        model: Option<Model>,
    ) -> Result<LibrarySkin, String> {
        let image = decode_skin(bytes)?;
        let id = format!("{:x}", Sha256::digest(bytes));
        let meta = self.path(&id, "json")?;
        if meta.exists() {
            let mut skin: LibrarySkin = serde_json::from_slice(&read_bounded(&meta, 4096)?)
                .map_err(|_| "Invalid skin metadata")?;
            if skin.id != id {
                return Err("Invalid skin metadata identifier".into());
            }
            // Known ID: repair a missing or damaged image with the bytes just received.
            let png = self.path(&id, "png")?;
            let intact = read_bounded(&png, MAX_PNG)
                .is_ok_and(|current| format!("{:x}", Sha256::digest(&current)) == id);
            if !intact {
                atomic_write(&png, bytes)?;
            }
            if let Some(model) = model
                && model != skin.model
            {
                skin.model = model;
                atomic_write(
                    &meta,
                    &serde_json::to_vec(&skin).map_err(|_| "Could not save skin metadata")?,
                )?;
            }
            return Ok(skin);
        }
        if self.list()?.len() >= MAX_SKINS {
            return Err("The skin library limit is 512 skins".into());
        }
        let skin = LibrarySkin {
            id,
            name: name.chars().filter(|c| !c.is_control()).take(80).collect(),
            model: model.unwrap_or_else(|| detect_model(&image)),
        };
        atomic_write(&self.path(&skin.id, "png")?, bytes)?;
        atomic_write(
            &meta,
            &serde_json::to_vec(&skin).map_err(|_| "Could not save skin metadata")?,
        )?;
        Ok(skin)
    }
}
fn reject_link(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Skin files cannot be symbolic links".into());
    }
    Ok(())
}
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    reject_link(path)?;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid skin folder")?)
        .map_err(|_| "Could not prepare skin file")?;
    file.write_all(bytes)
        .map_err(|_| "Could not write skin file")?;
    file.persist(path).map_err(|_| "Could not save skin file")?;
    Ok(())
}
pub fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    reject_link(path)?;
    let file = File::open(path).map_err(|_| "Could not open skin file")?;
    if !file
        .metadata()
        .map_err(|_| "Could not read skin file")?
        .is_file()
    {
        return Err("Expected a skin file".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read skin file")?;
    if bytes.len() > limit {
        return Err("Skin file exceeds the size limit".into());
    }
    Ok(bytes)
}
fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.len() > MAX_PNG {
        return Err("Skin PNG exceeds 128 KiB".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(64);
    limits.max_image_height = Some(64);
    limits.max_alloc = Some(64 * 64 * 16);
    reader.limits(limits);
    reader
        .decode()
        .map(|i| i.into_rgba8())
        .map_err(|_| "Invalid skin PNG (expected 64×64 or 64×32)".to_string())
}
pub fn decode_skin(bytes: &[u8]) -> Result<RgbaImage, String> {
    let image = decode_png(bytes)?;
    if image.width() != 64 || !matches!(image.height(), 32 | 64) {
        return Err("Skin must be 64×64 or 64×32 pixels".into());
    }
    Ok(image)
}
pub fn decode_cape(bytes: &[u8]) -> Result<RgbaImage, String> {
    let image = decode_png(bytes)?;
    if image.dimensions() != (64, 32) {
        return Err("Cape must be 64×32 pixels".into());
    }
    Ok(image)
}
pub fn detect_model(image: &RgbaImage) -> Model {
    if image.height() == 64
        && (20..32).all(|y| image.get_pixel(54, y)[3] == 0 && image.get_pixel(55, y)[3] == 0)
    {
        Model::Slim
    } else {
        Model::Classic
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteSkin {
    pub url: String,
    #[serde(default)]
    pub variant: Model,
    #[serde(default)]
    pub state: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cape {
    pub id: String,
    pub url: String,
    pub alias: String,
    #[serde(default)]
    pub state: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Appearance {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub skins: Vec<RemoteSkin>,
    #[serde(default)]
    pub capes: Vec<Cape>,
}
impl Appearance {
    pub fn skin(&self) -> Option<&RemoteSkin> {
        self.skins
            .iter()
            .find(|s| s.state == "ACTIVE")
            .or(self.skins.first())
    }
    pub fn cape(&self) -> Option<&Cape> {
        self.capes.iter().find(|c| c.state == "ACTIVE")
    }
}
/// Public URL downloads never carry the account bearer token.
pub async fn download(url: &str) -> Result<Vec<u8>, String> {
    let mut url = reqwest::Url::parse(url.trim()).map_err(|_| "Invalid skin URL")?;
    if url.scheme() == "http" && url.host_str() == Some("textures.minecraft.net") {
        let _ = url.set_scheme("https");
    }
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err("Use an HTTPS image URL without credentials".into());
    }
    network::response_bytes(
        network::client().get(url).timeout(Duration::from_secs(15)),
        MAX_PNG,
    )
    .await
}
#[derive(Deserialize)]
struct PlayerIdentity {
    id: String,
}
#[derive(Deserialize)]
struct SessionProfile {
    properties: Vec<Property>,
}
#[derive(Deserialize)]
struct Property {
    name: String,
    value: String,
}
#[derive(Deserialize)]
struct Textures {
    textures: TextureMap,
}
#[derive(Deserialize)]
struct TextureMap {
    #[serde(rename = "SKIN")]
    skin: PlayerTexture,
}
#[derive(Deserialize)]
struct PlayerTexture {
    url: String,
    metadata: Option<TextureMetadata>,
}
#[derive(Deserialize)]
struct TextureMetadata {
    model: Option<Model>,
}
pub async fn copy_player(name: &str) -> Result<(Vec<u8>, Model), String> {
    if name.is_empty()
        || name.len() > 16
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Enter a Minecraft player name (1–16 characters)".into());
    }
    let bytes = network::response_bytes(
        network::client().get(format!(
            "https://api.mojang.com/users/profiles/minecraft/{name}"
        )),
        16 * 1024,
    )
    .await?;
    let player: PlayerIdentity = serde_json::from_slice(&bytes).map_err(|_| "Player not found")?;
    if player.id.len() != 32 || !player.id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid player identity".into());
    }
    let bytes = network::response_bytes(
        network::client().get(format!(
            "https://sessionserver.mojang.com/session/minecraft/profile/{}",
            player.id
        )),
        32 * 1024,
    )
    .await?;
    let session: SessionProfile =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid player textures")?;
    let property = session
        .properties
        .into_iter()
        .find(|p| p.name == "textures")
        .ok_or("Player has no skin")?;
    let bytes = STANDARD
        .decode(property.value)
        .map_err(|_| "Invalid player textures")?;
    let textures: Textures =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid player textures")?;
    let texture = textures.textures.skin;
    Ok((
        download(&texture.url).await?,
        texture.metadata.and_then(|m| m.model).unwrap_or_default(),
    ))
}
async fn authenticated(
    store: &AccountStore,
    expected_uuid: Option<&str>,
) -> Result<(MinecraftProfile, AccountRevision), String> {
    let reader = store.clone();
    let snapshot = tokio::task::spawn_blocking(move || reader.load())
        .await
        .map_err(|_| "Could not read the account")??;
    let profile = snapshot
        .profile
        .ok_or("Sign in to manage your Minecraft appearance")?;
    if expected_uuid.is_some_and(|id| id != profile.uuid) {
        return Err("The account changed. Reopen Skins before applying".into());
    }
    let profile = AuthService::default().validate(profile).await?;
    if expected_uuid.is_some_and(|id| id != profile.uuid) {
        return Err("The account changed. Reopen Skins before applying".into());
    }
    let writer = store.clone();
    tokio::task::spawn_blocking(move || {
        let revision = writer.save_revision(&profile, &snapshot.revision)?;
        Ok((profile, revision))
    })
    .await
    .map_err(|_| "Could not update the account")?
}
async fn get_profile(token: &str) -> Result<Appearance, String> {
    let bytes = network::response_bytes(
        network::client()
            .get(PROFILE)
            .bearer_auth(token)
            .timeout(Duration::from_secs(20)),
        64 * 1024,
    )
    .await?;
    serde_json::from_slice(&bytes).map_err(|_| "Invalid Minecraft appearance response".into())
}
pub async fn load_account(store: &AccountStore) -> Result<Appearance, String> {
    load_account_at(store, PROFILE).await
}
async fn load_account_at(store: &AccountStore, endpoint: &str) -> Result<Appearance, String> {
    let reader = store.clone();
    let snapshot = tokio::task::spawn_blocking(move || reader.load())
        .await
        .map_err(|_| "Could not read the account")??;
    let mut profile = snapshot
        .profile
        .ok_or("Sign in to manage your Minecraft appearance")?;
    // The appearance endpoint already validates the session. Avoid requesting the
    // same profile twice on every visit; refresh only after an actual 401.
    let (status, bytes) = network::response_with_status(
        network::client()
            .get(endpoint)
            .bearer_auth(&profile.access_token)
            .timeout(Duration::from_secs(15)),
        64 * 1024,
    )
    .await?;
    let (appearance, revision) = if status == reqwest::StatusCode::UNAUTHORIZED {
        let (refreshed, revision) = authenticated(store, Some(&profile.uuid)).await?;
        profile = refreshed;
        (get_profile(&profile.access_token).await?, revision)
    } else if status.is_success() {
        (
            serde_json::from_slice::<Appearance>(&bytes)
                .map_err(|_| "Invalid Minecraft appearance response")?,
            snapshot.revision,
        )
    } else {
        return Err(format!("Minecraft profile returned HTTP {status}"));
    };
    if appearance.id != profile.uuid {
        return Err("The account changed. Reopen Skins".into());
    }
    if let Some(skin) = appearance.skin() {
        profile.skin_url = skin.url.clone();
    }
    let writer = store.clone();
    tokio::task::spawn_blocking(move || writer.save(&profile, &revision))
        .await
        .map_err(|_| "Could not update the account")??;
    Ok(appearance)
}
async fn mutate(request: reqwest::RequestBuilder) -> Result<(), String> {
    // Do not expose response bodies containing account information.
    network::response_bytes(request.timeout(Duration::from_secs(20)), 64 * 1024)
        .await
        .map(|_| ())
}
pub async fn apply(
    store: &AccountStore,
    uuid: &str,
    skin: Option<(Vec<u8>, Model)>,
    cape: Option<Option<String>>,
) -> Result<Appearance, String> {
    if let Some((bytes, _)) = &skin {
        decode_skin(bytes)?;
    }
    let (mut profile, revision) = authenticated(store, Some(uuid)).await?;
    if store.load()?.revision != revision {
        return Err("The account changed. Reopen Skins before applying".into());
    }
    apply_changes(PROFILE, &profile.access_token, skin, cape).await?;
    let appearance = get_profile(&profile.access_token).await?;
    if let Some(skin) = appearance.skin() {
        profile.skin_url = skin.url.clone();
    }
    let writer = store.clone();
    tokio::task::spawn_blocking(move || writer.save(&profile, &revision))
        .await
        .map_err(|_| "Could not save appearance")??;
    Ok(appearance)
}

async fn apply_changes(
    base: &str,
    token: &str,
    skin: Option<(Vec<u8>, Model)>,
    cape: Option<Option<String>>,
) -> Result<(), String> {
    if let Some((bytes, model)) = skin {
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name("skin.png")
            .mime_str("image/png")
            .map_err(|_| "Invalid skin upload")?;
        let form = reqwest::multipart::Form::new()
            .text("variant", model.as_str())
            .part("file", part);
        mutate(
            network::client()
                .post(format!("{base}/skins"))
                .bearer_auth(token)
                .multipart(form),
        )
        .await?;
    }
    if let Some(cape) = cape {
        let request = if let Some(id) = cape {
            network::client()
                .put(format!("{base}/capes/active"))
                .json(&serde_json::json!({"capeId":id}))
        } else {
            network::client().delete(format!("{base}/capes/active"))
        };
        mutate(request.bearer_auth(token)).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbaImage::new(w, h)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }
    fn saved_account(paths: &LauncherPaths, uuid: &str) -> AccountStore {
        let account = AccountStore::new(paths.clone());
        let revision = account.load().unwrap().revision;
        account
            .save(
                &MinecraftProfile {
                    name: "Test".into(),
                    uuid: uuid.into(),
                    skin_url: String::new(),
                    access_token: "FAKE-TOKEN".into(),
                    refresh_token: None,
                },
                &revision,
            )
            .unwrap();
        account
    }
    #[tokio::test]
    async fn texture_cache_works_offline_and_rejects_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let store = SkinStore::new(&LauncherPaths::new(dir.path()));
        let url = "https://textures.minecraft.net/texture/fixture";
        let bytes = png(64, 32);
        store.cache_texture(url, &bytes).unwrap();
        // No HTTP fixture: a cache hit must succeed with no reachable endpoint.
        assert_eq!(store.texture(url).await.unwrap(), bytes);
        fs::write(store.cache_path(url).unwrap(), b"broken").unwrap();
        assert!(store.cached_texture(url).is_err());
        assert!(store.cache_texture(url, &png(128, 128)).is_err());
        for i in 0..130 {
            store
                .cache_texture(&format!("https://cache/{i}"), &bytes)
                .unwrap();
        }
        assert_eq!(
            fs::read_dir(store.folder().unwrap().join("textures"))
                .unwrap()
                .count(),
            128
        );
    }
    #[test]
    fn appearance_cache_is_account_scoped_and_does_not_contain_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(dir.path());
        let store = SkinStore::new(&paths);
        let account = saved_account(&paths, "user-a");
        let appearance: Appearance =
            serde_json::from_value(serde_json::json!({"id":"user-a", "name":"Test"})).unwrap();
        store.cache_appearance(&appearance).unwrap();
        assert_eq!(store.cached_appearance(&account).unwrap().id, "user-a");
        let bytes = fs::read(store.folder().unwrap().join("appearance-cache")).unwrap();
        assert!(!String::from_utf8(bytes).unwrap().contains("FAKE-TOKEN"));
        let account = saved_account(&paths, "user-b");
        assert!(store.cached_appearance(&account).is_none());
        account.logout(&account.load().unwrap().revision).unwrap();
        assert!(store.cached_appearance(&account).is_none());
    }
    #[tokio::test]
    async fn healthy_session_loads_appearance_with_one_request() {
        use std::{net::TcpListener, thread};
        let dir = tempfile::tempdir().unwrap();
        let account = saved_account(&LauncherPaths::new(dir.path()), "user-a");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/profile", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let n = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..n]).starts_with("GET /profile"));
            let body = r#"{"id":"user-a","name":"Test","skins":[],"capes":[]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            // Listener closes after this one request: a redundant validation fails.
        });
        assert_eq!(load_account_at(&account, &url).await.unwrap().id, "user-a");
        server.join().unwrap();
    }
    #[test]
    fn bounded_library_deduplicates_and_rejects_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = SkinStore::new(&LauncherPaths::new(dir.path()));
        let first = store
            .import(&png(64, 64), "Test", Some(Model::Slim))
            .unwrap();
        assert_eq!(
            store.import(&png(64, 64), "Duplicate", None).unwrap().id,
            first.id
        );
        assert_eq!(store.list().unwrap().len(), 1);
        assert_eq!(store.list().unwrap()[0].model, Model::Slim);
        assert_eq!(
            decode_skin(&store.read(&first.id).unwrap())
                .unwrap()
                .dimensions(),
            (64, 64)
        );
        assert!(store.import(&png(128, 128), "Bad", None).is_err());
        assert!(store.read("../accounts").is_err());
        assert!(decode_skin(&vec![0; MAX_PNG + 1]).is_err());
        assert!(decode_skin(&png(64, 32)).is_ok());
        assert!(decode_cape(&png(64, 64)).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn library_actions_reject_links_without_touching_targets() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let store = SkinStore::new(&LauncherPaths::new(dir.path()));
        let skin = store.import(&png(64, 64), "Original", None).unwrap();
        let image = store.image_path(&skin.id).unwrap();
        let outside = dir.path().join("outside.png");
        fs::rename(&image, &outside).unwrap();
        symlink(&outside, &image).unwrap();
        assert!(store.image_path(&skin.id).is_err());
        assert!(store.rename(&skin.id, "Renamed").is_err());
        assert!(store.delete(&skin.id).is_err());
        assert_eq!(fs::read(&outside).unwrap(), png(64, 64));
        assert_eq!(store.list().unwrap()[0].name, "Original");
    }
    #[test]
    /// Review A5: reimporting a known skin restores a lost or damaged PNG and keeps
    /// its own name/model; deleting never leaves an entry without its image.
    fn reimport_repairs_the_image_and_delete_keeps_entries_whole() {
        let dir = tempfile::tempdir().unwrap();
        let store = SkinStore::new(&LauncherPaths::new(dir.path()));
        let bytes = png(64, 64);
        let skin = store.import(&bytes, "Mine", Some(Model::Slim)).unwrap();
        let image = store.folder().unwrap().join(format!("{}.png", skin.id));
        for damage in [None, Some(b"not a png".as_slice())] {
            match damage {
                None => fs::remove_file(&image).unwrap(),
                Some(junk) => fs::write(&image, junk).unwrap(),
            }
            let again = store.import(&bytes, "Other name", None).unwrap();
            assert_eq!((again.name.as_str(), again.model), ("Mine", Model::Slim));
            assert_eq!(store.read(&skin.id).unwrap(), bytes);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // The image cannot be deleted: the entry stays listed and readable.
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&image)
                .unwrap();
            assert!(store.delete(&skin.id).is_err());
            drop(held);
            assert_eq!(store.list().unwrap().len(), 1);
            assert_eq!(store.read(&skin.id).unwrap(), bytes);
        }
        store.delete(&skin.id).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(!image.exists());
    }
    #[test]
    fn library_rename_and_delete_preserve_identity_and_other_skins() {
        let dir = tempfile::tempdir().unwrap();
        let store = SkinStore::new(&LauncherPaths::new(dir.path()));
        let skin = store
            .import(&png(64, 64), "Original", Some(Model::Slim))
            .unwrap();
        let other = store.import(&png(64, 32), "Other", None).unwrap();
        let before = store
            .list()
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect::<Vec<_>>();
        let renamed = store.rename(&skin.id, "  Nueva skin ñ  ").unwrap();
        assert_eq!(renamed.id, skin.id);
        assert_eq!(renamed.model, Model::Slim);
        assert_eq!(renamed.name, "Nueva skin ñ");
        let reopened = SkinStore::new(&LauncherPaths::new(dir.path()));
        assert_eq!(
            reopened
                .list()
                .unwrap()
                .into_iter()
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            before
        );
        assert_eq!(
            reopened
                .import(&png(64, 64), "Duplicate", None)
                .unwrap()
                .name,
            renamed.name
        );
        assert_eq!(
            fs::read(reopened.image_path(&skin.id).unwrap()).unwrap(),
            png(64, 64)
        );
        for bad in ["", "   ", "bad\nname", &"x".repeat(81)] {
            assert!(reopened.rename(&skin.id, bad).is_err());
        }
        assert!(reopened.delete("../outside").is_err());
        reopened.delete(&skin.id).unwrap();
        assert!(reopened.read(&skin.id).is_err());
        let remaining = reopened.list().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, other.id);
        assert!(reopened.read(&other.id).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_library_and_import_symlinks() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let store = SkinStore::new(&LauncherPaths::new(dir.path()));
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), dir.path().join("skins")).unwrap();
        assert!(store.list().is_err());
        let png_path = outside.path().join("test.png");
        fs::write(&png_path, png(64, 64)).unwrap();
        symlink(png_path, dir.path().join("link.png")).unwrap();
        assert!(store.import_file(&dir.path().join("link.png")).is_err());
    }
    #[tokio::test]
    async fn official_upload_and_cape_contract_and_errors_hide_response_bodies() {
        use std::{net::TcpListener, thread};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for status in [
                "200 OK",
                "204 No Content",
                "204 No Content",
                "400 Bad Request",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut chunk = [0; 4096];
                    let n = stream.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
                        let length = header
                            .lines()
                            .find_map(|line| {
                                line.strip_prefix("content-length: ")
                                    .and_then(|n| n.parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                requests.push(bytes);
                let body = if status.starts_with("400") {
                    "FAKE-PRIVATE-RESPONSE"
                } else {
                    ""
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            requests
        });
        apply_changes(
            &base,
            "FAKE-TOKEN",
            Some((png(64, 64), Model::Slim)),
            Some(Some("OWNED-CAPE".into())),
        )
        .await
        .unwrap();
        apply_changes(&base, "FAKE-TOKEN", None, Some(None))
            .await
            .unwrap();
        let error = apply_changes(&base, "FAKE-TOKEN", None, Some(None))
            .await
            .unwrap_err();
        assert!(error.contains("400"));
        assert!(!error.contains("FAKE-PRIVATE"));
        assert!(!error.contains("FAKE-TOKEN"));
        let requests = server.join().unwrap();
        let upload = String::from_utf8_lossy(&requests[0]);
        assert!(upload.starts_with("POST /skins HTTP/1.1"));
        assert!(upload.contains("name=\"variant\"\r\n\r\nslim"));
        assert!(upload.contains("name=\"file\"; filename=\"skin.png\""));
        assert!(upload.contains("image/png"));
        assert!(upload.contains("Bearer FAKE-TOKEN"));
        let cape = String::from_utf8_lossy(&requests[1]);
        assert!(cape.starts_with("PUT /capes/active HTTP/1.1"));
        assert!(cape.contains("{\"capeId\":\"OWNED-CAPE\"}"));
        assert!(String::from_utf8_lossy(&requests[2]).starts_with("DELETE /capes/active HTTP/1.1"));
    }
    #[test]
    fn active_skin_cape_and_slim_detection() {
        let a: Appearance = serde_json::from_value(serde_json::json!({"id":"id","name":"Player","skins":[{"url":"old","state":"INACTIVE","variant":"classic"},{"url":"new","state":"ACTIVE","variant":"SLIM"}],"capes":[{"id":"cape","url":"url","alias":"Cape","state":"ACTIVE"}]})).unwrap();
        assert_eq!(a.skin().unwrap().url, "new");
        assert_eq!(a.skin().unwrap().variant, Model::Slim);
        assert_eq!(a.cape().unwrap().id, "cape");
        assert_eq!(detect_model(&RgbaImage::new(64, 64)), Model::Slim);
        assert_eq!(
            detect_model(&RgbaImage::from_pixel(64, 64, image::Rgba([0, 0, 0, 255]))),
            Model::Classic
        );
    }
}
