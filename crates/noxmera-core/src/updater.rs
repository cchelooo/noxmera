//! Signed updates of the Windows installer, from the public GitHub releases and without an
//! account. GitHub only hosts the files: what decides is the Ed25519 signature on the
//! manifest, and the size and SHA-256 written in it.
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

pub const REPOSITORY: &str = "cchelooo/noxmera";
pub const RELEASES_URL: &str = "https://github.com/cchelooo/noxmera/releases";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PUBLIC_KEY: &str = include_str!("../../../static/updates/public-key.txt");
pub const MANIFEST_NAME: &str = "noxmera-update.json";
pub const SIGNATURE_NAME: &str = "noxmera-update.sig";
pub const MAX_INSTALLER: u64 = 128 * 1024 * 1024;
const MAX_MANIFEST: usize = 16 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub version: String,
    pub target: String,
    pub installer: String,
    pub size: u64,
    pub sha256: String,
    pub notes: String,
}

/// Keeps the signed bytes as they came, to check them again when the installer runs.
#[derive(Clone, Debug)]
pub struct AvailableUpdate {
    pub manifest: Manifest,
    manifest_bytes: Vec<u8>,
    signature: Vec<u8>,
    url: String,
}
impl AvailableUpdate {
    pub fn release_url(&self) -> String {
        format!("{RELEASES_URL}/tag/v{}", self.manifest.version)
    }
}

#[derive(Debug)]
pub enum CheckResult {
    NoRelease,
    UpToDate,
    Available(Box<AvailableUpdate>),
}

/// A verified download. Its folder is deleted on drop, unless [`Self::keep`] hands it to
/// the helper that installs it.
#[derive(Debug)]
pub struct PreparedUpdate {
    directory: tempfile::TempDir,
    pub update: AvailableUpdate,
}
impl PreparedUpdate {
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }
    pub fn keep(self) -> PathBuf {
        self.directory.keep()
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

fn version(text: &str) -> Result<semver::Version, String> {
    let version = semver::Version::parse(text).map_err(|_| "Versión de actualización no válida")?;
    if !version.pre.is_empty() || !version.build.is_empty() || text.len() > 64 {
        return Err("La actualización no pertenece al canal estable".into());
    }
    Ok(version)
}
/// The only address accepted for each file, instead of trusting the one in the API answer.
fn asset_url(version: &str, name: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{name}")
}
fn asset<'a>(release: &'a Release, name: &str, version: &str) -> Result<&'a Asset, String> {
    let matches: Vec<_> = release.assets.iter().filter(|a| a.name == name).collect();
    if matches.len() != 1 {
        return Err(format!("Falta un archivo único de actualización: {name}"));
    }
    let asset = matches[0];
    if asset.browser_download_url != asset_url(version, name) {
        return Err("Origen de actualización no permitido".into());
    }
    Ok(asset)
}

pub fn verify_manifest(
    bytes: &[u8],
    signature: &[u8],
    public_key: &str,
) -> Result<Manifest, String> {
    if bytes.len() > MAX_MANIFEST || signature.len() > 512 {
        return Err("Metadatos de actualización demasiado grandes".into());
    }
    let public: [u8; 32] = hex::decode(public_key.trim())
        .map_err(|_| "Clave pública de actualización no válida")?
        .try_into()
        .map_err(|_| "Clave pública de actualización no válida")?;
    let key = VerifyingKey::from_bytes(&public)
        .map_err(|_| "Clave pública de actualización no válida")?;
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(|s| hex::decode(s.trim()).ok())
        .and_then(|s| Signature::from_slice(&s).ok())
        .ok_or("Firma de actualización no válida")?;
    key.verify_strict(bytes, &signature)
        .map_err(|_| "La firma de la actualización no coincide con Noxmera")?;
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|_| "Manifiesto de actualización no válido")?;
    version(&manifest.version)?;
    if manifest.schema != 1
        || manifest.target != "windows-x86_64"
        || manifest.installer != format!("Noxmera-Setup-{}-windows-x64.exe", manifest.version)
        || manifest.size == 0
        || manifest.size > MAX_INSTALLER
        || manifest.sha256.len() != 64
        || !manifest.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || manifest.notes.len() > 8192
    {
        return Err("El manifiesto de actualización contiene valores no permitidos".into());
    }
    Ok(manifest)
}

fn client() -> Result<reqwest::Client, String> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    crate::network::shared(&CLIENT, || {
        reqwest::Client::builder()
            .user_agent(concat!("NoxmeraLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    return attempt.error("Too many update redirects");
                }
                if attempt.url().scheme() == "https"
                    && matches!(
                        attempt.url().host_str(),
                        Some(
                            "github.com"
                                | "api.github.com"
                                | "release-assets.githubusercontent.com"
                                | "objects.githubusercontent.com"
                        )
                    )
                {
                    attempt.follow()
                } else {
                    attempt.error("Untrusted update redirect")
                }
            }))
            .build()
    })
    .map_err(|_| "No se pudo preparar la conexión de actualizaciones".into())
}

/// Reads at most `limit` bytes, whether or not the server says how many it sends.
async fn bounded(
    request: reqwest::RequestBuilder,
    limit: usize,
) -> Result<(reqwest::StatusCode, Vec<u8>), String> {
    let mut response = request
        .send()
        .await
        .map_err(|_| "No se pudo consultar el servidor de actualizaciones")?;
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err("Respuesta de actualización demasiado grande".into());
    }
    let mut bytes = vec![];
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Se interrumpió la respuesta de actualización")?
    {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err("Respuesta de actualización demasiado grande".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, bytes))
}
fn status_ok(status: reqwest::StatusCode) -> Result<(), String> {
    if status.is_success() {
        Ok(())
    } else if matches!(status.as_u16(), 403 | 429) {
        Err("GitHub ha limitado las consultas. Inténtalo más tarde".into())
    } else {
        Err(format!(
            "El servidor de actualizaciones respondió HTTP {}",
            status.as_u16()
        ))
    }
}

pub async fn check(current: &str) -> Result<CheckResult, String> {
    let client = client()?;
    let (status, bytes) = bounded(
        client
            .get(format!(
                "https://api.github.com/repos/{REPOSITORY}/releases/latest"
            ))
            .header("Accept", "application/vnd.github+json")
            .timeout(Duration::from_secs(20)),
        256 * 1024,
    )
    .await?;
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(CheckResult::NoRelease);
    }
    status_ok(status)?;
    let release: Release =
        serde_json::from_slice(&bytes).map_err(|_| "GitHub devolvió una versión no válida")?;
    if release.draft || release.prerelease || release.assets.len() > 32 {
        return Err("La versión publicada no es estable".into());
    }
    let released = release
        .tag_name
        .strip_prefix('v')
        .ok_or("La etiqueta de versión no es válida")?;
    if version(released)? <= version(current)? {
        return Ok(CheckResult::UpToDate);
    }
    let metadata = asset(&release, MANIFEST_NAME, released)?;
    let signature = asset(&release, SIGNATURE_NAME, released)?;
    if metadata.size > MAX_MANIFEST as u64 || signature.size > 512 {
        return Err("Metadatos de actualización demasiado grandes".into());
    }
    let (status, bytes) = bounded(
        client
            .get(&metadata.browser_download_url)
            .timeout(Duration::from_secs(20)),
        MAX_MANIFEST,
    )
    .await?;
    status_ok(status)?;
    let (status, signature) = bounded(
        client
            .get(&signature.browser_download_url)
            .timeout(Duration::from_secs(20)),
        512,
    )
    .await?;
    status_ok(status)?;
    let manifest = verify_manifest(&bytes, &signature, PUBLIC_KEY)?;
    if manifest.version != released {
        return Err("La versión firmada no coincide con la publicación".into());
    }
    let installer = asset(&release, &manifest.installer, released)?;
    if installer.size != manifest.size {
        return Err("El tamaño publicado no coincide con la actualización firmada".into());
    }
    Ok(CheckResult::Available(Box::new(AvailableUpdate {
        manifest,
        manifest_bytes: bytes,
        signature,
        url: installer.browser_download_url.clone(),
    })))
}

pub async fn download(
    root: &Path,
    update: AvailableUpdate,
    mut progress: impl FnMut(u64, u64) + Send,
) -> Result<PreparedUpdate, String> {
    if verify_manifest(&update.manifest_bytes, &update.signature, PUBLIC_KEY)? != update.manifest {
        return Err("Los metadatos de la descarga cambiaron".into());
    }
    download_with_client(root, update, client()?, &mut progress).await
}
async fn download_with_client(
    root: &Path,
    update: AvailableUpdate,
    client: reqwest::Client,
    progress: &mut (impl FnMut(u64, u64) + Send),
) -> Result<PreparedUpdate, String> {
    let cache = root.join("updates");
    if std::fs::symlink_metadata(&cache).is_ok_and(|m| !m.is_dir() || m.file_type().is_symlink()) {
        return Err("La carpeta de actualizaciones no es válida".into());
    }
    std::fs::create_dir_all(&cache)
        .map_err(|_| "No se pudo crear la carpeta de actualizaciones")?;
    prune_finished(&cache);
    let directory = tempfile::Builder::new()
        .prefix("noxmera-update-")
        .tempdir_in(cache)
        .map_err(|_| "No se pudo preparar la descarga")?;
    let destination = directory.path().join("installer.exe");
    let mut response = client
        .get(&update.url)
        .send()
        .await
        .map_err(|_| "No se pudo descargar la actualización")?;
    status_ok(response.status())?;
    if response
        .content_length()
        .is_some_and(|size| size != update.manifest.size)
    {
        return Err("El tamaño de la descarga no coincide".into());
    }
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&destination)
        .await
        .map_err(|_| "No se pudo preparar el instalador")?;
    let mut digest = Sha256::new();
    let mut count = 0u64;
    progress(0, update.manifest.size);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Se interrumpió la descarga de actualización")?
    {
        if chunk.len() as u64 > update.manifest.size.saturating_sub(count) {
            return Err("La descarga supera el tamaño firmado".into());
        }
        file.write_all(&chunk)
            .await
            .map_err(|_| "No se pudo guardar la actualización")?;
        digest.update(&chunk);
        count += chunk.len() as u64;
        progress(count, update.manifest.size);
    }
    file.sync_all()
        .await
        .map_err(|_| "No se pudo guardar la actualización")?;
    if count != update.manifest.size
        || hex::encode(digest.finalize()) != update.manifest.sha256.to_ascii_lowercase()
    {
        return Err("La actualización descargada no coincide con el archivo firmado".into());
    }
    std::fs::write(directory.path().join(MANIFEST_NAME), &update.manifest_bytes)
        .map_err(|_| "No se pudieron guardar los metadatos")?;
    std::fs::write(directory.path().join(SIGNATURE_NAME), &update.signature)
        .map_err(|_| "No se pudo guardar la firma")?;
    Ok(PreparedUpdate { directory, update })
}

/// Deletes the folders of finished updates (the helper leaves a `result.txt`). A folder
/// with anything unexpected in it is left alone.
fn prune_finished(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    let names = [
        "installer.exe",
        "update-helper.exe",
        MANIFEST_NAME,
        SIGNATURE_NAME,
        "handoff.json",
        "ready",
        "cancel",
        "result.txt",
    ];
    for entry in entries.take(32).flatten() {
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with("noxmera-update-")
            || !entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
        {
            continue;
        }
        let directory = entry.path();
        if !std::fs::symlink_metadata(directory.join("result.txt"))
            .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
        {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&directory) else {
            continue;
        };
        let files: Vec<_> = files.take(10).collect();
        if files.len() > names.len()
            || files.iter().any(|file| {
                file.as_ref().map_or(true, |file| {
                    !names.contains(&file.file_name().to_string_lossy().as_ref())
                        || !file
                            .file_type()
                            .is_ok_and(|kind| kind.is_file() && !kind.is_symlink())
                })
            })
        {
            continue;
        }
        for file in files.into_iter().flatten() {
            let _ = std::fs::remove_file(file.path());
        }
        let _ = std::fs::remove_dir(directory);
    }
}

/// Everything again, right before running the installer: the download may have been sitting
/// on disk since another session.
pub fn verify_prepared(directory: &Path, current: &str) -> Result<Manifest, String> {
    verify_prepared_with_key(directory, current, PUBLIC_KEY)
}
fn verify_prepared_with_key(
    directory: &Path,
    current: &str,
    key: &str,
) -> Result<Manifest, String> {
    let read = |name: &str, limit: usize| -> Result<Vec<u8>, String> {
        let path = directory.join(name);
        let meta =
            std::fs::symlink_metadata(&path).map_err(|_| "Falta un archivo de actualización")?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit as u64 {
            return Err("Archivo de actualización no permitido".into());
        }
        let mut bytes = vec![];
        std::fs::File::open(path)
            .map_err(|_| "No se pudo leer la actualización")?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "No se pudo leer la actualización")?;
        if bytes.len() > limit {
            return Err("Archivo de actualización demasiado grande".into());
        }
        Ok(bytes)
    };
    let manifest = verify_manifest(
        &read(MANIFEST_NAME, MAX_MANIFEST)?,
        &read(SIGNATURE_NAME, 512)?,
        key,
    )?;
    if version(&manifest.version)? <= version(current)? {
        return Err("La actualización ya no es más reciente que el launcher".into());
    }
    let path = directory.join("installer.exe");
    let meta = std::fs::symlink_metadata(&path).map_err(|_| "Falta el instalador descargado")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() != manifest.size {
        return Err("El instalador preparado no coincide".into());
    }
    let mut file = std::fs::File::open(path).map_err(|_| "No se pudo abrir el instalador")?;
    let mut digest = Sha256::new();
    let count = std::io::copy(&mut file.by_ref().take(manifest.size + 1), &mut digest)
        .map_err(|_| "No se pudo verificar el instalador")?;
    if count != manifest.size
        || hex::encode(digest.finalize()) != manifest.sha256.to_ascii_lowercase()
    {
        return Err("El instalador cambió después de descargarlo".into());
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests;
