//! Client installations of Modrinth packs, published only when complete.
mod archive;
mod curseforge;
pub mod merge;
pub use curseforge::{
    ManualFile, PreparedCurseForgePack, prepare_curseforge, prepare_local_curseforge,
};
pub use merge::update;

/// A modpack file chosen from disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalModpack {
    /// `.mrpack` (`modrinth.index.json`).
    Modrinth,
    /// CurseForge export ZIP (`manifest.json`).
    CurseForge,
}
/// What kind of modpack `path` is, by its index file; None for other ZIPs
/// (instance exports go through the usual ZIP import).
pub fn local_modpack(path: &std::path::Path) -> Option<LocalModpack> {
    let file = std::fs::File::open(path).ok()?;
    let zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    let has = |name: &str| zip.index_for_name(name).is_some();
    if has("modrinth.index.json") {
        Some(LocalModpack::Modrinth)
    } else if has("manifest.json") && !has("instance.cfg") && !has("mmc-pack.json") {
        Some(LocalModpack::CurseForge)
    } else {
        None
    }
}
/// Install a `.mrpack` chosen from disk, named after its own manifest.
pub async fn install_local(
    store: InstanceStore,
    path: PathBuf,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Instance, String> {
    install_shared(store, String::new(), path, control, progress).await
}
#[cfg(test)]
mod tests;

use super::{
    ChosenMod, DownloadControl, DownloadFile, DownloadPhase, DownloadProgressCallback, Provider,
    install::{Reporter, download_with_client, download_with_hashes},
    reuse::LocalFiles,
};
use crate::{Instance, InstanceStore, content::ContentKind};
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format_version: u32,
    game: String,
    version_id: String,
    name: String,
    files: Vec<PackFile>,
    dependencies: BTreeMap<String, String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackFile {
    path: String,
    hashes: Hashes,
    env: Option<Environment>,
    downloads: Vec<String>,
    file_size: u64,
}
#[derive(Deserialize)]
struct Hashes {
    sha1: String,
    sha512: String,
}
#[derive(Deserialize)]
struct Environment {
    client: Support,
    #[serde(rename = "server")]
    _server: Support,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Support {
    Required,
    Optional,
    Unsupported,
}
struct AbortOnDrop(DownloadControl);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
impl PackFile {
    fn include(&self, optional: bool) -> bool {
        self.env.as_ref().is_none_or(|env| {
            env.client == Support::Required || (optional && env.client == Support::Optional)
        })
    }
    fn download(&self, url: &str) -> DownloadFile {
        DownloadFile {
            name: self.path.clone(),
            url: url.into(),
            sha1: self.hashes.sha1.clone(),
            size: self.file_size,
        }
    }
}

/// What an instance keeps of the modpack it came from.
pub(crate) const RECEIPT: &str = "noxmeraModpack";
/// The version of the modpack, as its author writes it.
pub(crate) fn version_name(instance: &Instance) -> Option<&str> {
    let name = instance.extra.get(RECEIPT)?["packVersion"].as_str();
    name.or(instance.modpack_version.as_deref())
}

/// Legacy modpack records without a successful installation must remain blocked.
pub fn is_installed(instance: &Instance) -> bool {
    let Some(receipt) = instance.extra.get(RECEIPT) else {
        return false;
    };
    receipt["schema"] == 1
        && matches!(
            instance.modpack_provider.as_deref(),
            Some("modrinth" | "curseforge")
        )
        && receipt["project"].as_str() == instance.modpack_id.as_deref()
        && receipt["release"].as_str() == instance.modpack_version.as_deref()
        && instance.modpack_id.is_some()
        && instance.modpack_version.is_some()
}

/// Download a selected catalog release and create an independent instance.
pub async fn install(
    store: InstanceStore,
    choice: ChosenMod,
    file: DownloadFile,
    include_optional: bool,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Instance, String> {
    if choice.provider != Provider::Modrinth || !file.name.ends_with(".mrpack") {
        return Err("Selecciona un modpack de Modrinth".into());
    }
    super::validate_id(&choice.project)?;
    super::validate_id(&choice.version)?;
    super::check_files(&file, Provider::Modrinth)?;
    control.check()?;
    let client = client()?;
    let temporary = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = temporary.path().join("pack.mrpack");
    let mut reporter = Reporter::new(std::slice::from_ref(&file), progress.clone());
    reporter.value.file = file.name.clone();
    reporter.value.file_index = 1;
    reporter.emit(true);
    download_with_client(&file, &path, &control, &mut reporter, &client).await?;
    install_archive(store, choice, path, include_optional, control, progress).await
}

/// Install a `.mrpack` built from a shared instance: an independent instance
/// named `title`, with no Modrinth project behind it (nothing to update from).
pub async fn install_shared(
    store: InstanceStore,
    title: String,
    path: PathBuf,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Instance, String> {
    let shared = ChosenMod {
        provider: Provider::Modrinth,
        project: String::new(),
        version: String::new(),
        title,
        icon: None,
    };
    install_archive(store, shared, path, false, control, progress).await
}

async fn install_archive(
    store: InstanceStore,
    choice: ChosenMod,
    path: PathBuf,
    include_optional: bool,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Instance, String> {
    // A shared instance has a title but no Modrinth project: no pack identity.
    let catalog = !choice.project.is_empty();
    let _abort_on_drop = AbortOnDrop(control.clone());
    let cancellation = control.clone();
    let preparation_store = store.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        archive::prepare(&preparation_store, &path, include_optional, &cancellation)
    })
    .await
    .map_err(|_| "No se pudo leer el modpack")??;
    let (mut pack, staging, mut instance) = prepared;
    if !choice.title.trim().is_empty() {
        instance.name = archive::display_name(&choice.title);
    }
    let mut files: Vec<_> = pack
        .files
        .iter()
        .map(|f| f.download(&f.downloads[0]))
        .collect();
    let local = tokio::sync::Mutex::new(LocalFiles::new(store.clone(), ContentKind::Mod, &files));
    let mut reporter = Reporter::new(&files, progress);
    reporter.value.total_bytes += pack.override_bytes;
    reporter.value.file_count += pack.override_count();
    let client = client()?;
    let actual_bytes = std::sync::atomic::AtomicU64::new(pack.override_bytes);
    let (sizes, mut reporter) = super::batch::run(reporter, pack.files.len(), |index, mut reporter| {
        let file = &pack.files[index];
        let control = &control;
        let local = &local;
        let client = &client;
        let staging = &staging;
        let actual_bytes = &actual_bytes;
        async move {
            control.check()?;
            reporter.value.file_index = index + 1;
            reporter.value.file = file.path.clone();
            reporter.value.phase = DownloadPhase::CheckingLocal;
            reporter.emit(true);
            let target = staging.path().join("data").join(&file.path);
            tokio::fs::create_dir_all(target.parent().ok_or("Ruta inválida")?)
                .await
                .map_err(|e| e.to_string())?;
            let descriptor = file.download(&file.downloads[0]);
            let reused = local
                .lock()
                .await
                .copy_with_sha512(&descriptor, &target, control, Some(&file.hashes.sha512))
                .await?;
            if reused {
                reporter.value.reused_bytes += tokio::fs::metadata(&target).await.map_err(|e| e.to_string())?.len();
                reporter.value.phase = DownloadPhase::Reusing;
            } else {
                reporter.value.phase = DownloadPhase::Downloading;
                reporter.emit(true);
                let before = reporter.value.downloaded_bytes;
                let mut result = Err("El modpack no tiene URLs de descarga".into());
                for url in &file.downloads {
                    control.check()?;
                    reporter.value.downloaded_bytes = before;
                    result = download_with_hashes(
                        &file.download(url),
                        &target,
                        control,
                        &mut reporter,
                        client,
                        Some(&file.hashes.sha512),
                    )
                    .await;
                    if result.is_ok() {
                        break;
                    }
                }
                result?;
            }
            let size = tokio::fs::metadata(&target).await.map_err(|e| e.to_string())?.len();
            record_actual_bytes(actual_bytes, size)?;
            if size != file.file_size {
                log::warn!("Verified mrpack file {} has {} bytes instead of declared {}; both hashes match", file.path, size, file.file_size);
            }
            reporter.emit(true);
            Ok(size)
        }
    })
    .await?;
    for (file, size) in files.iter_mut().zip(sizes) {
        file.size = size;
    }
    reporter.value.total_bytes = actual_bytes.load(std::sync::atomic::Ordering::Relaxed);
    reporter.value.phase = DownloadPhase::Installing;
    reporter.value.file = "Applying modpack configuration…".into();
    reporter.emit(true);
    let cache_store = store.clone();
    let cache_control = control.clone();
    let published = tokio::task::spawn_blocking(move || {
        archive::extract(
            &mut pack,
            &staging.path().join("data"),
            &control,
            &mut reporter,
        )?;
        reporter.emit(true);
        let staged_directory = staging.path().join("data");
        if catalog {
            update::record(&staged_directory, &choice, &control)?;
            instance.modpack_id = Some(choice.project.clone());
            instance.modpack_version = Some(choice.version.clone());
            instance.modpack_provider = Some("modrinth".into());
            instance.extra.insert(
                "noxmeraModpack".into(),
                serde_json::json!({
                    "schema": 1, "project": choice.project, "release": choice.version,
                    "packVersion": pack.manifest.version_id, "includeOptional": include_optional,
                    "projectName": choice.title, "fileInventory": 1,
                }),
            );
        }
        stage_sync(&store, &staged_directory, &instance.version)?;
        control.begin_commit()?;
        store
            .publish_import(&staging.path().join("data"), &instance)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "No se pudo guardar el modpack")??;
    if let Ok(directory) = cache_store.directory(&published.name) {
        let local = local.into_inner();
        for file in &files {
            if let Ok(source) = crate::storage::safe_relative(&directory, &file.name) {
                let _ = local.remember(file, &source, &cache_control).await;
            }
        }
    }
    Ok(published)
}

fn record_actual_bytes(total: &std::sync::atomic::AtomicU64, size: u64) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    total
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            used.checked_add(size)
                .filter(|bytes| *bytes <= archive::MAX_BYTES)
        })
        .map(|_| ())
        .map_err(|_| "El modpack supera 16 GiB".to_owned())
}

pub(crate) fn stage_sync(
    store: &InstanceStore,
    directory: &std::path::Path,
    version: &str,
) -> Result<(), String> {
    log::info!("Sync: applying saved personal profiles to instance");
    crate::minecraft_settings::SettingsStore::new(store.paths().clone())
        .stage_new(directory, version)?;
    crate::sodium_settings::SettingsStore::new(store.paths().clone()).stage_new(directory)?;
    crate::sodium_settings::apply_pending(directory, version)?;
    crate::xaero_settings::SettingsStore::new(store.paths().clone()).stage_new(directory)?;
    crate::xaero_settings::apply_pending(directory)?;
    crate::sodium_extra_settings::SettingsStore::new(store.paths().clone()).stage_new(directory)?;
    crate::sodium_extra_settings::apply_pending(directory)?;
    crate::litematica_settings::SettingsStore::new(store.paths().clone()).stage_new(directory)?;
    crate::litematica_settings::apply_pending(directory)?;
    crate::extras_settings::SettingsStore::new(store.paths().clone()).stage_new(directory)?;
    for component in crate::recipe_settings::Component::ALL {
        crate::recipe_settings::SettingsStore::new(store.paths().clone(), component)
            .stage_new(directory)?;
        let (applied, pending) = crate::recipe_settings::apply_pending(directory, component)?;
        log::info!(
            "Sync {}: {applied} applied, {pending} pending compatibility",
            component.name()
        );
    }
    for pending in [
        ".noxmera-minecraft-settings.json",
        crate::sodium_settings::PENDING,
        crate::xaero_settings::Component::Minimap.pending(),
        crate::xaero_settings::Component::WorldMap.pending(),
        crate::sodium_extra_settings::PENDING,
        crate::litematica_settings::PENDING,
    ] {
        if directory.join(pending).is_file() {
            log::info!(
                "Sync: {pending} retained until compatible game/mod configuration is available"
            );
        }
    }
    Ok(())
}

fn allowed_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "cdn.modrinth.com"
                    | "github.com"
                    | "raw.githubusercontent.com"
                    | "gitlab.com"
                    | "objects.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}
fn client() -> Result<reqwest::Client, String> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    crate::network::shared(&CLIENT, || {
        reqwest::Client::builder()
            .user_agent(concat!("NoxmeraLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 || !allowed_url(attempt.url()) {
                    attempt.error("Destino de descarga de modpack no permitido")
                } else {
                    attempt.follow()
                }
            }))
            .build()
    })
    .map_err(|e| e.to_string())
}
