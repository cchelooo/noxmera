//! CurseForge client packs. A pending pack owns its private staging until completed or dropped.
use super::*;
use crate::mod_catalog::{CatalogApi, reuse};
use serde::Deserialize;
use std::{collections::HashSet, path::Path};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CurseManifest {
    manifest_type: String,
    manifest_version: u32,
    name: String,
    version: String,
    minecraft: Minecraft,
    files: Vec<Reference>,
    overrides: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Minecraft {
    version: String,
    mod_loaders: Vec<Loader>,
    /// MiB the pack author recommends, when the CurseForge app exported it.
    #[serde(default)]
    recommended_ram: Option<u32>,
}
#[derive(Deserialize)]
struct Loader {
    id: String,
    primary: bool,
}
#[derive(Deserialize)]
struct Reference {
    #[serde(rename = "projectID")]
    project: u32,
    #[serde(rename = "fileID")]
    file: u32,
    required: bool,
}
type ArchivePreparation = (archive::Pack, tempfile::TempDir, Instance, Vec<(u32, u32)>);

#[derive(Clone, Debug)]
pub struct ManualFile {
    pub name: String,
    pub url: String,
    pub size: u64,
}
struct Resolved {
    descriptor: DownloadFile,
    kind: ContentKind,
    ready: bool,
}
pub struct PreparedCurseForgePack {
    store: InstanceStore,
    choice: ChosenMod,
    pack: archive::Pack,
    staging: tempfile::TempDir,
    instance: Instance,
    files: Vec<Resolved>,
    missing: Vec<ManualFile>,
    optional: bool,
}

pub async fn prepare_curseforge(
    api: CatalogApi,
    store: InstanceStore,
    choice: ChosenMod,
    file: DownloadFile,
    optional: bool,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<PreparedCurseForgePack, String> {
    if choice.provider != Provider::CurseForge || !file.name.to_ascii_lowercase().ends_with(".zip")
    {
        return Err("Selecciona un modpack de CurseForge".into());
    }
    crate::mod_catalog::numeric_id(&choice.project)?;
    crate::mod_catalog::numeric_id(&choice.version)?;
    crate::mod_catalog::check_files(&file, Provider::CurseForge)?;
    let mut guard = control.abort_on_drop();
    let temporary = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = temporary.path().join("pack.zip");
    let mut reporter = Reporter::new(std::slice::from_ref(&file), progress.clone());
    reporter.value.file = file.name.clone();
    reporter.value.file_index = 1;
    reporter.emit(true);
    download_with_client(&file, &path, &control, &mut reporter, &client()?).await?;
    let mut result = prepare_archive(api, store, choice, path, optional, control, progress).await;
    if let Ok(pack) = &mut result {
        pack.pack.retain_archive(temporary);
    }
    guard.finish();
    result
}

/// A CurseForge modpack ZIP chosen from disk (Import): prepared like a catalog
/// download, with no CurseForge project behind the new instance.
pub async fn prepare_local_curseforge(
    api: CatalogApi,
    store: InstanceStore,
    path: PathBuf,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<PreparedCurseForgePack, String> {
    let local = ChosenMod {
        provider: Provider::CurseForge,
        project: String::new(),
        version: String::new(),
        title: String::new(),
        icon: None,
    };
    prepare_archive(api, store, local, path, false, control, progress).await
}

fn read_archive(
    store: &InstanceStore,
    path: &Path,
    optional: bool,
    control: &DownloadControl,
) -> Result<ArchivePreparation, String> {
    let mut zip = archive::open(path, control)?;
    let manifest: CurseManifest = archive::read_manifest(&mut zip, "manifest.json")?;
    if manifest.manifest_type != "minecraftModpack"
        || manifest.manifest_version != 1
        || manifest.files.len() > 10_000
        || manifest.minecraft.mod_loaders.len() > 8
    {
        return Err("Formato de manifiesto CurseForge no compatible".into());
    }
    crate::instance_import::archive::validate_path(&manifest.overrides)?;
    if manifest.overrides.contains('/') || manifest.overrides.eq_ignore_ascii_case("manifest.json")
    {
        return Err("Carpeta de overrides CurseForge inválida".into());
    }
    let mut dependencies = BTreeMap::from([("minecraft".into(), manifest.minecraft.version)]);
    // The primary loader is authoritative; additional alternatives must never be installed together.
    let loaders = &manifest.minecraft.mod_loaders;
    let primary: Vec<_> = loaders.iter().filter(|loader| loader.primary).collect();
    let loader = match primary.as_slice() {
        [loader] => Some(*loader),
        [] if loaders.len() == 1 => loaders.first(),
        [] if loaders.is_empty() => None,
        _ => return Err("El modpack no especifica un loader principal único".into()),
    };
    if let Some(loader) = loader {
        let (kind, version) = loader
            .id
            .split_once('-')
            .ok_or("Loader CurseForge inválido")?;
        let key = match kind {
            "forge" => "forge",
            "fabric" => "fabric-loader",
            "quilt" => "quilt-loader",
            "neoforge" => "neoforge",
            _ => return Err("Loader CurseForge no compatible".into()),
        };
        dependencies.insert(key.into(), version.into());
    }
    let mut projects = HashSet::new();
    let mut ids = HashSet::new();
    for reference in &manifest.files {
        if reference.project == 0
            || reference.file == 0
            || !projects.insert(reference.project)
            || !ids.insert(reference.file)
        {
            return Err("El manifiesto CurseForge contiene IDs inválidos o duplicados".into());
        }
    }
    let references = manifest
        .files
        .into_iter()
        .filter(|file| file.required || optional)
        .map(|file| (file.project, file.file))
        .collect();
    let recommended_ram = manifest.minecraft.recommended_ram;
    let normalized = Manifest {
        format_version: 1,
        game: "minecraft".into(),
        version_id: manifest.version,
        name: manifest.name,
        dependencies,
        files: vec![],
    };
    let prefix = format!("{}/", manifest.overrides);
    let (pack, staging, mut instance) =
        archive::prepare_contents(store, zip, normalized, optional, &[&prefix], control)?;
    if let Some(ram) = recommended_ram.filter(|ram| (1024..=65_536).contains(ram)) {
        instance
            .extra
            .insert(crate::memory::RECOMMENDED_KEY.into(), ram.into());
    }
    Ok((pack, staging, instance, references))
}

async fn prepare_archive(
    api: CatalogApi,
    store: InstanceStore,
    choice: ChosenMod,
    path: PathBuf,
    optional: bool,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<PreparedCurseForgePack, String> {
    let mut guard = control.abort_on_drop();
    let reader_store = store.clone();
    let cancellation = control.clone();
    let (pack, staging, mut instance, references) = tokio::task::spawn_blocking(move || {
        read_archive(&reader_store, &path, optional, &cancellation)
    })
    .await
    .map_err(|_| "No se pudo leer el modpack CurseForge")??;
    let entries = api.cf_pack_files(&references, &control).await?;
    if !choice.title.trim().is_empty() {
        instance.name = archive::display_name(&choice.title);
    }
    let descriptors: Vec<_> = entries
        .iter()
        .map(|entry| {
            let mut file = entry.descriptor.clone();
            file.name = format!("{}/{}", entry.kind.folder(), file.name);
            file
        })
        .collect();
    archive::validate_downloads(&pack, &descriptors)?;
    let locals: Vec<_> = [
        ContentKind::Mod,
        ContentKind::ResourcePack,
        ContentKind::Shader,
        ContentKind::DataPack,
    ]
    .into_iter()
    .map(|kind| {
        let wanted: Vec<_> = entries
            .iter()
            .zip(&descriptors)
            .filter(|(entry, _)| entry.kind == kind)
            .map(|(_, file)| file.clone())
            .collect();
        (kind, LocalFiles::new(store.clone(), kind, &wanted))
    })
    .collect();
    let locals = tokio::sync::Mutex::new(locals);
    let reporter = Reporter::new(&descriptors, progress);
    let client = client()?;
    let (files, _) =
        crate::mod_catalog::batch::run(reporter, entries.len(), |index, mut reporter| {
            let entry = &entries[index];
            let descriptor = &descriptors[index];
            let control = &control;
            let locals = &locals;
            let staging = &staging;
            let client = &client;
            async move {
                control.check()?;
                reporter.value.file_index = index + 1;
                reporter.value.file = descriptor.name.clone();
                reporter.value.phase = DownloadPhase::CheckingLocal;
                reporter.emit(true);
                let target = staging.path().join("data").join(&descriptor.name);
                tokio::fs::create_dir_all(target.parent().ok_or("Ruta inválida")?)
                    .await
                    .map_err(|e| e.to_string())?;
                let reused = {
                    let mut locals = locals.lock().await;
                    let local = &mut locals
                        .iter_mut()
                        .find(|(kind, _)| *kind == entry.kind)
                        .unwrap()
                        .1;
                    local.copy(descriptor, &target, control).await?
                };
                let ready = if reused {
                    reporter.value.reused_bytes += descriptor.size;
                    reporter.value.phase = DownloadPhase::Reusing;
                    true
                } else if entry.automatic {
                    reporter.value.phase = DownloadPhase::Downloading;
                    reporter.emit(true);
                    download_with_client(descriptor, &target, control, &mut reporter, client)
                        .await?;
                    true
                } else {
                    false
                };
                reporter.emit(true);
                Ok(Resolved {
                    descriptor: descriptor.clone(),
                    kind: entry.kind,
                    ready,
                })
            }
        })
        .await?;
    let missing = files
        .iter()
        .zip(entries)
        .filter(|(file, _)| !file.ready)
        .map(|(file, entry)| ManualFile {
            name: file.descriptor.name.clone(),
            url: entry.page,
            size: file.descriptor.size,
        })
        .collect();
    control.check()?;
    guard.finish();
    Ok(PreparedCurseForgePack {
        store,
        choice,
        pack,
        staging,
        instance,
        files,
        missing,
        optional,
    })
}

impl PreparedCurseForgePack {
    pub fn missing_files(&self) -> &[ManualFile] {
        &self.missing
    }
    /// Sizes of the files still missing: a cheap filter before hashing a folder's
    /// files (e.g. watching Downloads for browser downloads).
    pub fn missing_sizes(&self) -> Vec<u64> {
        self.files
            .iter()
            .filter(|file| !file.ready)
            .map(|file| file.descriptor.size)
            .collect()
    }
    pub fn title(&self) -> &str {
        &self.instance.name
    }
    pub fn icon_url(&self) -> Option<&str> {
        self.choice.icon.as_deref()
    }

    /// Match selected files by exact size/hash, including browser-renamed downloads.
    /// Invalid selections leave this pending pack intact for a retry.
    pub async fn add_files(
        &mut self,
        paths: Vec<PathBuf>,
        control: DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<usize, String> {
        let mut guard = control.abort_on_drop();
        let result = self.add_files_inner(paths, &control, progress).await;
        guard.finish();
        result
    }

    async fn add_files_inner(
        &mut self,
        paths: Vec<PathBuf>,
        control: &DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<usize, String> {
        if paths.len() > 10_000 {
            return Err("Selecciona como máximo 10.000 archivos".into());
        }
        let descriptors: Vec<_> = self
            .files
            .iter()
            .filter(|file| !file.ready)
            .map(|file| file.descriptor.clone())
            .collect();
        let mut reporter = Reporter::new(&descriptors, progress);
        let mut added = 0;
        for source in paths {
            control.check()?;
            let metadata = tokio::fs::symlink_metadata(&source)
                .await
                .map_err(|_| "No se pudo leer el archivo seleccionado")?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || !self
                    .files
                    .iter()
                    .any(|f| !f.ready && f.descriptor.size == metadata.len())
            {
                continue;
            }
            let path = source.clone();
            let cancellation = control.clone();
            let hash = tokio::task::spawn_blocking(move || {
                reuse::hash_file(&path, metadata.len(), &cancellation)
            })
            .await
            .map_err(|_| "No se pudo verificar el archivo")??;
            let Some(file) = self.files.iter_mut().find(|file| {
                !file.ready
                    && hash
                        .as_ref()
                        .is_some_and(|hash| hash.eq_ignore_ascii_case(&file.descriptor.sha1))
            }) else {
                continue;
            };
            let target = self.staging.path().join("data").join(&file.descriptor.name);
            reporter.value.file = file.descriptor.name.clone();
            reporter.value.phase = DownloadPhase::CheckingLocal;
            reporter.emit(true);
            if !reuse::copy_verified(&source, &target, &file.descriptor, control).await? {
                return Err("El archivo seleccionado cambió o no coincide con el modpack".into());
            }
            file.ready = true;
            self.missing
                .retain(|missing| missing.name != file.descriptor.name);
            reporter.value.reused_bytes += file.descriptor.size;
            reporter.value.file_index += 1;
            reporter.emit(true);
            added += 1;
        }
        if added == 0 {
            return Err("Ningún archivo seleccionado coincide con el tamaño y SHA-1 que requiere el modpack".into());
        }
        control.check()?;
        Ok(added)
    }

    pub async fn install(
        self,
        control: DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<Instance, String> {
        let _guard = control.abort_on_drop();
        if !self.missing.is_empty() || self.files.iter().any(|file| !file.ready) {
            return Err("Faltan archivos manuales del modpack".into());
        }
        control.check()?;
        let Self {
            store,
            choice,
            mut pack,
            staging,
            mut instance,
            files,
            optional,
            ..
        } = self;
        let descriptors: Vec<_> = files.iter().map(|f| f.descriptor.clone()).collect();
        let mut reporter = Reporter::new(&descriptors, progress);
        reporter.value.total_bytes += pack.override_bytes;
        reporter.value.reused_bytes = descriptors.iter().map(|file| file.size).sum();
        reporter.value.file_count += pack.override_count();
        reporter.value.file_index = files.len();
        reporter.value.phase = DownloadPhase::Installing;
        reporter.emit(true);
        let cache_store = store.clone();
        let cache_control = control.clone();
        let published = tokio::task::spawn_blocking(move || {
            archive::extract(&mut pack, &staging.path().join("data"), &control, &mut reporter)?;
            // A pack imported from a file has no CurseForge project to update from.
            if !choice.project.is_empty() {
                super::update::record(&staging.path().join("data"), &choice, &control)?;
                instance.modpack_id = Some(choice.project.clone());
                instance.modpack_version = Some(choice.version.clone());
                instance.modpack_provider = Some("curseforge".into());
                instance.extra.insert("noxmeraModpack".into(), serde_json::json!({"schema":1,"project":choice.project,"release":choice.version,"packVersion":pack.manifest.version_id,"includeOptional":optional,"projectName":choice.title,"fileInventory":1}));
            }
            stage_sync(&store, &staging.path().join("data"), &instance.version)?;
            control.begin_commit()?;
            store.publish_import(&staging.path().join("data"), &instance).map_err(|e| e.to_string())
        }).await.map_err(|_| "No se pudo guardar el modpack CurseForge")??;
        if let Ok(directory) = cache_store.directory(&published.name) {
            for file in &files {
                let local = LocalFiles::new(cache_store.clone(), file.kind, &[]);
                let _ = local
                    .remember(
                        &file.descriptor,
                        &directory.join(&file.descriptor.name),
                        &cache_control,
                    )
                    .await;
            }
        }
        Ok(published)
    }
}

fn client() -> Result<reqwest::Client, String> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    crate::network::shared(&CLIENT, || {
        reqwest::Client::builder()
            .user_agent(concat!("NoxmeraLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let url = attempt.url();
                let allowed = url.scheme() == "https"
                    && url.port_or_known_default() == Some(443)
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.host_str().is_some_and(|host| {
                        host == "forgecdn.net" || host.ends_with(".forgecdn.net")
                    });
                if attempt.previous().len() >= 5 || !allowed {
                    attempt.error("Destino de descarga CurseForge no permitido")
                } else {
                    attempt.follow()
                }
            }))
            .build()
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
