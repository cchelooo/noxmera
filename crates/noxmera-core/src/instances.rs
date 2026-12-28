//! Instances on disk: a folder each, described by its `instance.json`.
use crate::{LauncherPaths, memory, storage::validate_name};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const MAX_INSTANCE_DIRECTORIES: usize = 10_000;
pub const MAX_PAGE_SIZE: usize = 100;
pub const DEFAULT_GROUP: &str = "ungrouped";

pub fn normalize_group(group: &str) -> Result<String, InstanceError> {
    let group = group.trim();
    if group.is_empty() || group.eq_ignore_ascii_case(DEFAULT_GROUP) {
        return Ok(DEFAULT_GROUP.into());
    }
    if group.chars().count() > 64
        || group
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>'))
    {
        return Err(InstanceError::Invalid(
            "El grupo admite hasta 64 caracteres, sin controles ni < >".into(),
        ));
    }
    Ok(group.into())
}

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("{0}")]
    Invalid(String),
    #[error("No se pudo acceder a {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("Configuración inválida en {path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("La configuración cambió en otra ventana. Recarga antes de guardar")]
    Conflict,
}

fn io_error(path: &Path, source: std::io::Error) -> InstanceError {
    InstanceError::Io {
        path: path.into(),
        source,
    }
}

#[derive(Debug, Default, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub name: String,
    pub version: String,
    pub group: Option<String>,
    pub icon: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub java_distro: Option<String>,
    pub java_bin: Option<String>,
    pub min_memory: Option<u32>,
    pub max_memory: Option<u32>,
    pub override_mod_loader: Option<bool>,
    #[serde(default)]
    pub launch_settings: crate::instance_options::LaunchSettings,
    pub modpack_id: Option<String>,
    pub modpack_version: Option<String>,
    pub modpack_provider: Option<String>,
    /// Preserve fields written by newer versions when saving older configurations.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Instance {
    pub fn new(name: String, version: String) -> Self {
        Self {
            name,
            version,
            group: Some(DEFAULT_GROUP.into()),
            icon: Some("📦".into()),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstanceSettings {
    pub java_bin: Option<String>,
    pub min_memory: Option<u32>,
    pub max_memory: Option<u32>,
    pub override_mod_loader: Option<bool>,
    /// Version of the loader the instance already has; its Minecraft and loader are fixed.
    pub loader_version: Option<String>,
    pub launch_settings: crate::instance_options::LaunchSettings,
}

impl From<&Instance> for InstanceSettings {
    fn from(instance: &Instance) -> Self {
        Self {
            java_bin: instance.java_bin.clone(),
            min_memory: instance.min_memory,
            max_memory: instance.max_memory,
            override_mod_loader: instance.override_mod_loader,
            loader_version: instance.loader_version.clone(),
            launch_settings: instance.launch_settings.clone(),
        }
    }
}

#[derive(Debug)]
pub struct InstanceDocument {
    pub instance: Instance,
    revision: Vec<u8>,
}

impl InstanceDocument {
    pub fn revision(&self) -> &[u8] {
        &self.revision
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct InstancePage {
    pub instances: Vec<Instance>,
    pub offset: usize,
    /// Directory count; corrupt configurations are reported separately.
    pub total: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct InstanceStore {
    paths: LauncherPaths,
}

impl InstanceStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }

    pub fn paths(&self) -> &LauncherPaths {
        &self.paths
    }

    pub fn directory(&self, name: &str) -> Result<PathBuf, InstanceError> {
        validate_name(name).map_err(InstanceError::Invalid)?;
        let path = self.paths.instances().join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(path),
            Ok(_) => Err(InstanceError::Invalid(
                "La instancia debe ser un directorio local, sin enlaces simbólicos".into(),
            )),
            Err(error) => Err(io_error(&path, error)),
        }
    }

    pub(crate) fn names(&self) -> Result<Vec<String>, InstanceError> {
        let root = self.paths.instances();
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_error(&root, error)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| io_error(&root, error))?;
            let file_type = entry
                .file_type()
                .map_err(|error| io_error(&entry.path(), error))?;
            if !file_type.is_dir() || file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().into_string().map_err(|_| {
                InstanceError::Invalid("Hay una instancia con nombre no UTF-8".into())
            })?;
            names.push(name);
            if names.len() > MAX_INSTANCE_DIRECTORIES {
                return Err(InstanceError::Invalid(
                    "Se superó el límite de 10.000 directorios de instancias".into(),
                ));
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    pub fn list_page(&self, offset: usize, limit: usize) -> Result<InstancePage, InstanceError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(InstanceError::Invalid(format!(
                "El tamaño de página debe estar entre 1 y {MAX_PAGE_SIZE}"
            )));
        }
        let names = self.names()?;
        let mut page = InstancePage {
            offset,
            total: names.len(),
            ..InstancePage::default()
        };
        for name in names.iter().skip(offset).take(limit) {
            match self.load(name) {
                Ok(mut document) => {
                    // Listing never retains extension metadata or image payloads.
                    document.instance.extra.clear();
                    document.instance.icon = None;
                    page.instances.push(document.instance);
                }
                Err(error) => page.warnings.push(format!("{name}: {error}")),
            }
        }
        Ok(page)
    }

    /// All library entries with small icon references, without image/extension payloads.
    /// The existing directory/configuration limits still apply; UI virtualizes these summaries.
    pub fn list_summaries(&self) -> Result<InstancePage, InstanceError> {
        let names = self.names()?;
        let mut report = InstancePage {
            total: names.len(),
            ..Default::default()
        };
        let mut failures = 0;
        for name in names {
            match self.load(&name).and_then(|document| {
                let group =
                    normalize_group(document.instance.group.as_deref().unwrap_or(DEFAULT_GROUP))?;
                Ok((document, group))
            }) {
                Ok((document, group)) => {
                    let instance = document.instance;
                    report.instances.push(Instance {
                        name: instance.name,
                        version: summary_text(instance.version, 128),
                        loader: instance.loader.map(|loader| summary_text(loader, 64)),
                        group: Some(group),
                        icon: instance.icon.filter(|id| crate::icons::valid_reference(id)),
                        ..Default::default()
                    });
                }
                Err(error) => {
                    failures += 1;
                    if report.warnings.len() < 20 {
                        report.warnings.push(format!("{name}: {error}"));
                    }
                }
            }
        }
        if failures > 20 {
            report.warnings.push(format!(
                "{} configuraciones adicionales no se pudieron leer",
                failures - 20
            ));
        }
        Ok(report)
    }

    pub fn set_group(&self, name: &str, group: &str) -> Result<(), InstanceError> {
        let group = normalize_group(group)?;
        let _lock = self.lock_mutations()?;
        let directory = self.directory(name)?;
        let mut document = self.load(name)?;
        document.instance.group = Some(group);
        write_config(&directory.join("instance.json"), &document.instance)
    }

    /// Change only the icon under the same lock as all other instance mutations.
    pub fn set_icon(&self, name: &str, icon: Option<&str>) -> Result<(), InstanceError> {
        self.set_icon_checked(name, icon, None).map(|_| ())
    }

    /// Attach delayed artwork only if no other edit changed the instance meanwhile.
    pub fn set_icon_if_revision(
        &self,
        name: &str,
        icon: &str,
        expected: &[u8],
    ) -> Result<bool, InstanceError> {
        self.set_icon_checked(name, Some(icon), Some(expected))
    }

    fn set_icon_checked(
        &self,
        name: &str,
        icon: Option<&str>,
        expected: Option<&[u8]>,
    ) -> Result<bool, InstanceError> {
        if icon.is_some_and(|id| !crate::icons::valid_reference(id)) {
            return Err(InstanceError::Invalid("Invalid icon reference".into()));
        }
        let _lock = self.lock_mutations()?;
        if let Some(id) = icon.and_then(crate::icons::custom_id) {
            let root = self.paths.icons();
            reject_symlink(&root)?;
            let path = root.join(format!("{id}.png"));
            reject_symlink(&path)?;
            if !path.is_file() {
                return Err(InstanceError::Invalid("Icon is no longer available".into()));
            }
        }
        let directory = self.directory(name)?;
        let mut document = self.load(name)?;
        if expected.is_some_and(|revision| document.revision() != revision) {
            return Ok(false);
        }
        document.instance.icon = icon.map(str::to_owned);
        write_config(&directory.join("instance.json"), &document.instance)?;
        Ok(true)
    }

    pub fn load(&self, name: &str) -> Result<InstanceDocument, InstanceError> {
        let path = self.directory(name)?.join("instance.json");
        let revision = read_config(&path)?;
        let mut instance: Instance = serde_json::from_slice(&revision)
            .map_err(|source| InstanceError::Json { path, source })?;
        // The directory is the identity, including legacy rename inconsistencies.
        instance.name = name.to_owned();
        Ok(InstanceDocument { instance, revision })
    }

    pub fn create(&self, instance: &Instance) -> Result<(), InstanceError> {
        self.create_named(instance, false).map(|_| ())
    }

    /// Allocates and writes the name under the same cross-process lock.
    /// Existing directories/files/symlinks are never overwritten.
    pub fn create_unique(&self, instance: &Instance) -> Result<Instance, InstanceError> {
        self.create_named(instance, true)
    }

    /// Publish a complete import without replacing its options with the shared profile.
    /// Staging is on the same filesystem and outside the visible instance library.
    pub(crate) fn publish_import(
        &self,
        staged: &Path,
        instance: &Instance,
    ) -> Result<Instance, InstanceError> {
        crate::storage::validate_portable_name(&instance.name).map_err(InstanceError::Invalid)?;
        let _lock = self.lock_mutations()?;
        let root = self.paths.instances();
        fs::create_dir_all(&root).map_err(|error| io_error(&root, error))?;
        let mut saved = instance.clone();
        for number in 1..=MAX_INSTANCE_DIRECTORIES {
            saved.name = if number == 1 {
                instance.name.clone()
            } else {
                numbered_name(&instance.name, number)
            };
            let destination = root.join(&saved.name);
            if fs::symlink_metadata(&destination).is_ok() {
                continue;
            }
            crate::activity::initialize(staged).map_err(InstanceError::Invalid)?;
            write_config(&staged.join("instance.json"), &saved)?;
            #[cfg(feature = "network")]
            let global_binding =
                crate::global::binding_at(staged).map_err(InstanceError::Invalid)?;
            fs::rename(staged, &destination).map_err(|error| io_error(&destination, error))?;
            #[cfg(feature = "network")]
            if let Some(bound) = &global_binding
                && let Err(error) = crate::global::save_binding_at(&destination, bound)
            {
                fs::rename(&destination, staged)
                    .map_err(|rollback| io_error(&destination, rollback))?;
                crate::global::save_binding_at(staged, bound).map_err(InstanceError::Invalid)?;
                return Err(InstanceError::Invalid(error));
            }
            return Ok(saved);
        }
        Err(InstanceError::Invalid(
            "No hay un nombre disponible para importar".into(),
        ))
    }

    fn create_named(&self, instance: &Instance, unique: bool) -> Result<Instance, InstanceError> {
        crate::storage::validate_portable_name(&instance.name).map_err(InstanceError::Invalid)?;
        if instance.version.trim().is_empty() {
            return Err(InstanceError::Invalid(
                "Falta la versión de Minecraft".into(),
            ));
        }
        self.validate_memory(instance.min_memory, instance.max_memory)?;
        let _lock = self.lock_mutations()?;
        let common_profile = crate::minecraft_settings::SettingsStore::new(self.paths.clone())
            .load()
            .map_err(InstanceError::Invalid)?
            .filter(|profile| profile.enabled);
        let common_options = common_profile
            .as_ref()
            .map(|profile| profile.options_for(&instance.version))
            .transpose()
            .map_err(InstanceError::Invalid)?;
        let root = self.paths.instances();
        fs::create_dir_all(&root).map_err(|error| io_error(&root, error))?;
        let mut saved = instance.clone();
        saved.group = Some(normalize_group(
            instance.group.as_deref().unwrap_or(DEFAULT_GROUP),
        )?);
        #[cfg(feature = "mods")]
        let common_sodium = crate::sodium_settings::SettingsStore::new(self.paths.clone())
            .inherited()
            .map_err(InstanceError::Invalid)?;
        for number in 1..=MAX_INSTANCE_DIRECTORIES {
            if number > 1 {
                saved.name = numbered_name(&instance.name, number);
            }
            let directory = root.join(&saved.name);
            match fs::create_dir(&directory) {
                Ok(()) => {}
                Err(error) if unique && error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => return Err(io_error(&directory, error)),
            }
            let options_path = directory.join("options.txt");
            let result = (|| {
                if let Some(options) = &common_options {
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&options_path)
                        .and_then(|mut file| {
                            file.write_all(options.as_bytes())?;
                            file.sync_all()
                        })
                        .map_err(|error| io_error(&options_path, error))?;
                    crate::minecraft_settings::stage_fullscreen(&directory, options)
                        .map_err(InstanceError::Invalid)?;
                }
                #[cfg(feature = "mods")]
                crate::extras_settings::SettingsStore::new(self.paths.clone())
                    .stage_new(&directory)
                    .map_err(InstanceError::Invalid)?;
                #[cfg(feature = "mods")]
                if let Some(bytes) = &common_sodium {
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(directory.join(crate::sodium_settings::PENDING))
                        .and_then(|mut file| {
                            file.write_all(bytes)?;
                            file.sync_all()
                        })
                        .map_err(|error| io_error(&directory, error))?;
                }
                #[cfg(feature = "mods")]
                crate::xaero_settings::SettingsStore::new(self.paths.clone())
                    .stage_new(&directory)
                    .map_err(InstanceError::Invalid)?;
                #[cfg(feature = "mods")]
                crate::sodium_extra_settings::SettingsStore::new(self.paths.clone())
                    .stage_new(&directory)
                    .map_err(InstanceError::Invalid)?;
                #[cfg(feature = "mods")]
                crate::litematica_settings::SettingsStore::new(self.paths.clone())
                    .stage_new(&directory)
                    .map_err(InstanceError::Invalid)?;
                #[cfg(feature = "mods")]
                for component in crate::recipe_settings::Component::ALL {
                    crate::recipe_settings::SettingsStore::new(self.paths.clone(), component)
                        .stage_new(&directory)
                        .map_err(InstanceError::Invalid)?;
                }
                crate::activity::initialize(&directory).map_err(InstanceError::Invalid)?;
                write_config(&directory.join("instance.json"), &saved)
            })();
            if let Err(error) = result {
                #[cfg(feature = "mods")]
                for component in crate::xaero_settings::Component::ALL {
                    let _ = fs::remove_file(directory.join(component.pending()));
                }
                #[cfg(feature = "mods")]
                if common_sodium.is_some() {
                    let _ = fs::remove_file(directory.join(crate::sodium_settings::PENDING));
                }
                #[cfg(feature = "mods")]
                let _ = fs::remove_file(directory.join(crate::sodium_extra_settings::PENDING));
                #[cfg(feature = "mods")]
                let _ = fs::remove_file(directory.join(crate::litematica_settings::PENDING));
                #[cfg(feature = "mods")]
                let _ =
                    fs::remove_file(directory.join(crate::minecraft_settings::mod_keys::PENDING));
                #[cfg(feature = "mods")]
                for component in crate::recipe_settings::Component::ALL {
                    let _ = fs::remove_file(directory.join(component.pending()));
                }
                if common_options.is_some() {
                    let _ = fs::remove_file(
                        directory.join(crate::minecraft_settings::FULLSCREEN_PENDING),
                    );
                    let _ = fs::remove_file(options_path);
                }
                let _ = fs::remove_file(directory.join(crate::activity::FILE));
                let _ = fs::remove_dir(&directory);
                return Err(error);
            }
            return Ok(saved);
        }
        Err(InstanceError::Invalid(
            "No se pudo encontrar un nombre disponible para la instancia".into(),
        ))
    }

    pub fn save_settings(
        &self,
        name: &str,
        settings: &InstanceSettings,
        expected: Option<&[u8]>,
    ) -> Result<InstanceDocument, InstanceError> {
        self.validate_memory(settings.min_memory, settings.max_memory)?;
        settings
            .launch_settings
            .validate()
            .map_err(InstanceError::Invalid)?;
        let _lock = self.lock_mutations()?;
        let directory = self.directory(name)?;
        let mut document = self.load(name)?;
        if expected.is_some_and(|expected| expected != document.revision) {
            return Err(InstanceError::Conflict);
        }
        if settings.loader_version != document.instance.loader_version {
            let modded = document
                .instance
                .loader
                .as_deref()
                .is_some_and(|loader| loader != "vanilla");
            let valid = settings
                .loader_version
                .as_deref()
                .is_some_and(|version| crate::storage::validate_portable_name(version).is_ok());
            if !modded || !valid {
                return Err(InstanceError::Invalid("Versión del loader inválida".into()));
            }
            document.instance.loader_version = settings.loader_version.clone();
        }
        document.instance.java_bin = settings
            .java_bin
            .clone()
            .filter(|path| !path.trim().is_empty());
        document.instance.min_memory = settings.min_memory;
        document.instance.max_memory = settings.max_memory;
        document.instance.override_mod_loader = settings.override_mod_loader;
        document.instance.launch_settings = settings.launch_settings.clone();
        write_config(&directory.join("instance.json"), &document.instance)?;
        self.load(name)
    }

    /// Gives `name` back what `before` had of what «Ayer funcionaba» compares: the
    /// loader's version, Java and memory, and with `pack` the version of its modpack.
    #[cfg(feature = "network")]
    pub(crate) fn return_to(
        &self,
        name: &str,
        before: &Instance,
        pack: bool,
    ) -> Result<(), InstanceError> {
        let _lock = self.lock_mutations()?;
        let directory = self.directory(name)?;
        let mut now = self.load(name)?.instance;
        if now.loader == before.loader {
            now.loader_version = before.loader_version.clone();
        }
        now.java_bin = before.java_bin.clone();
        now.min_memory = before.min_memory;
        now.max_memory = before.max_memory;
        let arguments = &before.launch_settings;
        now.launch_settings.java_arguments = arguments.java_arguments.clone();
        now.launch_settings.override_java_arguments = arguments.override_java_arguments;
        if pack {
            now.modpack_version = before.modpack_version.clone();
            let receipt = before.extra.get(crate::mod_catalog::modpack::RECEIPT);
            if let Some(receipt) = receipt {
                let key = crate::mod_catalog::modpack::RECEIPT.to_owned();
                now.extra.insert(key, receipt.clone());
            }
        }
        write_config(&directory.join("instance.json"), &now)
    }

    /// The answer to a memory recommendation: the instance's own maximum memory, when the
    /// user took one, and the recommendation it answered, so it is not asked again.
    pub fn answer_memory_advice(
        &self,
        name: &str,
        maximum: Option<u32>,
        recommended: u32,
    ) -> Result<(), InstanceError> {
        let _lock = self.lock_mutations()?;
        let directory = self.directory(name)?;
        let mut document = self.load(name)?;
        if let Some(maximum) = maximum {
            self.validate_memory(document.instance.min_memory, Some(maximum))?;
            document.instance.max_memory = Some(maximum);
        }
        document
            .instance
            .extra
            .insert(memory::ADVICE_KEY.into(), recommended.into());
        write_config(&directory.join("instance.json"), &document.instance)
    }

    /// For callers already holding `lock_mutations` (a Global update's commit).
    #[cfg(feature = "network")]
    pub(crate) fn set_loader_version_locked(
        &self,
        name: &str,
        version: Option<&str>,
    ) -> Result<(), InstanceError> {
        let directory = self.directory(name)?;
        let mut document = self.load(name)?;
        document.instance.loader_version = version.map(str::to_owned);
        write_config(&directory.join("instance.json"), &document.instance)
    }

    fn validate_memory(
        &self,
        minimum: Option<u32>,
        maximum: Option<u32>,
    ) -> Result<(), InstanceError> {
        let defaults = crate::launcher_settings::LauncherSettings::load(self.paths.root())
            .map_err(InstanceError::Invalid)?;
        memory::arguments(
            Some(minimum.unwrap_or(defaults.java.minimum_memory)),
            Some(maximum.unwrap_or(defaults.java.maximum_memory)),
        )
        .map(|_| ())
        .map_err(InstanceError::Invalid)
    }

    pub fn rename(&self, old: &str, new: &str) -> Result<(), InstanceError> {
        crate::storage::validate_portable_name(new).map_err(InstanceError::Invalid)?;
        let _lock = self.lock_mutations()?;
        let old_path = self.directory(old)?;
        let new_path = self.paths.instances().join(new);
        if new_path
            .try_exists()
            .map_err(|error| io_error(&new_path, error))?
        {
            return Err(InstanceError::Invalid("Nombre ya en uso".into()));
        }
        let mut document = self.load(old)?;
        #[cfg(feature = "network")]
        let global_binding =
            crate::global::binding_at(&old_path).map_err(InstanceError::Invalid)?;
        fs::rename(&old_path, &new_path).map_err(|error| io_error(&old_path, error))?;
        document.instance.name = new.to_owned();
        let renamed = (|| {
            write_config(&new_path.join("instance.json"), &document.instance)?;
            #[cfg(feature = "network")]
            if let Some(bound) = &global_binding {
                crate::global::save_binding_at(&new_path, bound).map_err(InstanceError::Invalid)?;
            }
            Ok::<_, InstanceError>(())
        })();
        if let Err(error) = renamed {
            fs::rename(&new_path, &old_path).map_err(|rollback| io_error(&new_path, rollback))?;
            document.instance.name = old.to_owned();
            write_config(&old_path.join("instance.json"), &document.instance)?;
            #[cfg(feature = "network")]
            if let Some(bound) = &global_binding {
                crate::global::save_binding_at(&old_path, bound).map_err(InstanceError::Invalid)?;
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn delete(&self, name: &str) -> Result<(), InstanceError> {
        let _lock = self.lock_mutations()?;
        let directory = self.directory(name)?;
        // To the Recycle Bin, like every other deletion in the launcher.
        crate::trash::move_one_to_trash(&directory).map_err(InstanceError::Invalid)
    }

    pub(crate) fn lock_mutations(&self) -> Result<File, InstanceError> {
        let root = self.paths.root();
        fs::create_dir_all(root).map_err(|error| io_error(root, error))?;
        let path = root.join(".noxmera-instances.lock");
        reject_symlink(&path)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|error| io_error(&path, error))?;
        file.lock().map_err(|error| io_error(&path, error))?;
        #[cfg(feature = "network")]
        crate::mod_catalog::modpack::merge::recover_locked(self).map_err(InstanceError::Invalid)?;
        Ok(file)
    }
}

fn numbered_name(base: &str, number: usize) -> String {
    let suffix = format!("({number})");
    let mut end = base.len().min(255 - suffix.len());
    while !base.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &base[..end])
}

fn summary_text(text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // Allocate just the summary instead of retaining the original string's capacity.
    text[..end].to_owned()
}

fn reject_symlink(path: &Path) -> Result<(), InstanceError> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(InstanceError::Invalid(format!(
            "No se permiten enlaces simbólicos: {}",
            path.display()
        )));
    }
    Ok(())
}

fn read_config(path: &Path) -> Result<Vec<u8>, InstanceError> {
    reject_symlink(path)?;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| io_error(path, error))?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, error))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(InstanceError::Invalid(
            "instance.json supera el límite de 256 KiB".into(),
        ));
    }
    Ok(bytes)
}

fn write_config(path: &Path, instance: &Instance) -> Result<(), InstanceError> {
    reject_symlink(path)?;
    let bytes = serde_json::to_vec_pretty(instance).map_err(|source| InstanceError::Json {
        path: path.into(),
        source,
    })?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(InstanceError::Invalid(
            "La configuración supera el límite de 256 KiB".into(),
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| InstanceError::Invalid("Destino sin directorio padre".into()))?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| io_error(parent, error))?;
    temporary
        .write_all(&bytes)
        .map_err(|error| io_error(path, error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| io_error(path, error))?;
    temporary
        .persist(path)
        .map_err(|error| io_error(path, error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(root: &tempfile::TempDir) -> InstanceStore {
        InstanceStore::new(LauncherPaths::new(root.path()))
    }

    #[test]
    fn group_changes_preserve_settings_and_default_legacy_instances() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        let mut instance = Instance::new("Speed".into(), "26.3".into());
        instance.group = None;
        instance.loader = Some("fabric".into());
        instance.java_bin = Some("/java/custom".into());
        instance
            .extra
            .insert("futureField".into(), serde_json::json!({"a": 2}));
        store.create(&instance).unwrap();
        let original = store.load("Speed").unwrap();
        assert_eq!(original.instance.group.as_deref(), Some(DEFAULT_GROUP));
        store.set_group("Speed", "  speedrun  ").unwrap();
        let document = store.load("Speed").unwrap();
        assert_eq!(document.instance.group.as_deref(), Some("speedrun"));
        assert_eq!(document.instance.java_bin, instance.java_bin);
        assert_eq!(document.instance.extra, instance.extra);
        assert!(matches!(
            store.save_settings(
                "Speed",
                &InstanceSettings::from(&original.instance),
                Some(original.revision())
            ),
            Err(InstanceError::Conflict)
        ));
        for invalid in ["bad\nname".to_owned(), "<speedrun>".into(), "ñ".repeat(65)] {
            assert!(store.set_group("Speed", &invalid).is_err());
            assert_eq!(
                store.load("Speed").unwrap().instance.group.as_deref(),
                Some("speedrun")
            );
        }
        store.set_group("Speed", "").unwrap();
        assert_eq!(
            store.load("Speed").unwrap().instance.group.as_deref(),
            Some(DEFAULT_GROUP)
        );
        let path = store.directory("Speed").unwrap().join("instance.json");
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("group");
        std::fs::write(path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(
            store.list_summaries().unwrap().instances[0]
                .group
                .as_deref(),
            Some(DEFAULT_GROUP)
        );
    }

    #[test]
    fn summaries_include_every_instance_without_retaining_payloads() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        for index in 0..47 {
            let mut instance = Instance::new(format!("Item-{index:02}"), "26.3".into());
            instance.icon = Some("x".repeat(4096));
            instance
                .extra
                .insert("payload".into(), serde_json::json!("x".repeat(4096)));
            if index == 46 {
                instance.group = Some("speedrun".into());
                instance.version = "ñ".repeat(200);
            }
            store.create(&instance).unwrap();
        }
        let page = store.list_summaries().unwrap();
        assert_eq!(page.instances.len(), 47);
        assert_eq!(page.instances[46].group.as_deref(), Some("speedrun"));
        assert_eq!(page.instances[46].version.len(), 128);
        assert_eq!(
            store.load("Item-46").unwrap().instance.version,
            "ñ".repeat(200)
        );
        assert!(
            page.instances
                .iter()
                .all(|i| i.icon.is_none() && i.extra.is_empty() && i.java_bin.is_none())
        );
        let invalid = store.directory("Item-00").unwrap().join("instance.json");
        std::fs::write(
            invalid,
            br#"{"name":"Item-00","version":"26.3","group":"bad\nname"}"#,
        )
        .unwrap();
        let page = store.list_summaries().unwrap();
        assert_eq!(page.instances.len(), 46);
        assert_eq!(page.warnings.len(), 1);
        assert_eq!(page.total, 47);
    }

    #[test]
    fn unique_creation_numbers_existing_names_and_preserves_config() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        let mut instance = Instance::new("26.3".into(), "26.3".into());
        instance.loader = Some("fabric".into());
        instance.loader_version = Some("0.16.10".into());
        for expected in ["26.3", "26.3(2)", "26.3(3)"] {
            let saved = store.create_unique(&instance).unwrap();
            assert_eq!(saved.name, expected);
            assert_eq!(store.load(expected).unwrap().instance, saved);
            assert_eq!(saved.loader_version, instance.loader_version);
        }
        assert!(store.create(&instance).is_err());
    }
    #[test]
    fn unique_creation_handles_concurrent_requests_without_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        let jobs: Vec<_> = (0..4)
            .map(|_| {
                let store = store.clone();
                std::thread::spawn(move || {
                    store
                        .create_unique(&Instance::new("Mi instancia".into(), "1.21.1".into()))
                        .unwrap()
                        .name
                })
            })
            .collect();
        let mut names: Vec<_> = jobs.into_iter().map(|job| job.join().unwrap()).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "Mi instancia",
                "Mi instancia(2)",
                "Mi instancia(3)",
                "Mi instancia(4)"
            ]
        );
        assert_eq!(store.list_page(0, 20).unwrap().total, 4);
    }
    #[test]
    fn numbered_names_keep_long_unicode_names_portable() {
        let name = "ñ".repeat(127);
        let numbered = numbered_name(&name, 9999);
        assert!(numbered.ends_with("(9999)"));
        assert!(numbered.len() <= 255);
        assert!(crate::storage::validate_portable_name(&numbered).is_ok());
    }

    #[test]
    fn the_loader_version_is_a_setting_only_where_there_is_a_loader() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        store
            .create(&Instance::new("Plain".into(), "1.21.1".into()))
            .unwrap();
        let mut modded = Instance::new("Modded".into(), "1.21.1".into());
        modded.loader = Some("fabric".into());
        modded.loader_version = Some("0.19.5".into());
        store.create(&modded).unwrap();
        let save = |name: &str, version: Option<&str>| {
            let before = store.load(name).unwrap();
            let mut settings = InstanceSettings::from(&before.instance);
            settings.loader_version = version.map(str::to_owned);
            store.save_settings(name, &settings, Some(before.revision()))
        };
        let saved = save("Modded", Some("0.20.1")).unwrap().instance;
        assert_eq!(saved.loader_version.as_deref(), Some("0.20.1"));
        assert_eq!(saved.loader.as_deref(), Some("fabric"));
        assert_eq!(saved.version, "1.21.1");
        for (name, version) in [
            ("Modded", None),
            ("Modded", Some("../0.20.1")),
            ("Plain", Some("0.20.1")),
        ] {
            assert!(save(name, version).is_err(), "{name} {version:?}");
        }
        assert_eq!(
            store.load("Modded").unwrap().instance.loader_version,
            saved.loader_version
        );
    }

    #[test]
    fn shares_legacy_format_and_preserves_unknown_fields() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        let mut instance = Instance::new("Vanilla".into(), "1.21.1".into());
        instance.loader_version = Some("0.16.0".into());
        instance
            .extra
            .insert("futureOption".into(), serde_json::json!({"enabled":true}));
        store.create(&instance).unwrap();
        let before = store.load("Vanilla").unwrap();
        let mut settings = InstanceSettings::from(&before.instance);
        settings.max_memory = Some(4096);
        let saved = store
            .save_settings("Vanilla", &settings, Some(before.revision()))
            .unwrap();
        assert_eq!(saved.instance.max_memory, Some(4096));
        assert_eq!(saved.instance.loader_version, instance.loader_version);
        assert_eq!(saved.instance.extra, instance.extra);
        let disk =
            fs::read_to_string(store.directory("Vanilla").unwrap().join("instance.json")).unwrap();
        assert!(disk.contains("maxMemory"));
        assert!(!disk.contains("max_memory"));
    }

    #[test]
    fn stale_editor_cannot_overwrite_newer_configuration() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        store
            .create(&Instance::new("A".into(), "1.21.1".into()))
            .unwrap();
        let before = store.load("A").unwrap();
        let mut settings = InstanceSettings::from(&before.instance);
        settings.max_memory = Some(3072);
        store
            .save_settings("A", &settings, Some(before.revision()))
            .unwrap();
        settings.max_memory = Some(4096);
        assert!(matches!(
            store.save_settings("A", &settings, Some(before.revision())),
            Err(InstanceError::Conflict)
        ));
        assert_eq!(store.load("A").unwrap().instance.max_memory, Some(3072));
    }

    #[test]
    fn pages_are_sorted_and_corruption_is_visible() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        for name in ["C", "A", "B"] {
            store
                .create(&Instance::new(name.into(), "1.21.1".into()))
                .unwrap();
        }
        fs::write(
            store.directory("B").unwrap().join("instance.json"),
            "broken",
        )
        .unwrap();
        let first = store.list_page(0, 2).unwrap();
        assert_eq!(first.total, 3);
        assert_eq!(first.instances[0].name, "A");
        assert_eq!(first.warnings.len(), 1);
        assert_eq!(store.list_page(2, 2).unwrap().instances[0].name, "C");
        assert!(store.list_page(0, 101).is_err());
    }

    #[test]
    fn rejects_invalid_paths_and_memory_without_changing_disk() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        assert!(
            store
                .create(&Instance::new("../escape".into(), "1.21.1".into()))
                .is_err()
        );
        store
            .create(&Instance::new("A".into(), "1.21.1".into()))
            .unwrap();
        let before = store.load("A").unwrap();
        let mut settings = InstanceSettings::from(&before.instance);
        settings.min_memory = Some(8192);
        assert!(store.save_settings("A", &settings, None).is_err());
        assert_eq!(store.load("A").unwrap().revision(), before.revision());
    }

    #[test]
    fn rename_preserves_configuration_and_duplicate_create_is_safe() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        let instance = Instance::new("A".into(), "1.21.1".into());
        store.create(&instance).unwrap();
        assert!(store.create(&instance).is_err());
        store.rename("A", "Renombrada").unwrap();
        assert_eq!(
            store.load("Renombrada").unwrap().instance.name,
            "Renombrada"
        );
        assert!(store.directory("A").is_err());
    }

    #[test]
    fn oversized_metadata_is_rejected_before_parsing() {
        let root = tempfile::tempdir().unwrap();
        let store = store(&root);
        store
            .create(&Instance::new("A".into(), "1.21.1".into()))
            .unwrap();
        let path = store.directory("A").unwrap().join("instance.json");
        fs::write(path, vec![b' '; MAX_CONFIG_BYTES as usize + 1]).unwrap();
        assert!(matches!(store.load("A"), Err(InstanceError::Invalid(_))));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_instances_and_metadata_are_never_written() {
        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let store = store(&root);
        store
            .create(&Instance::new("A".into(), "1.21.1".into()))
            .unwrap();
        std::os::unix::fs::symlink(external.path(), store.paths.instances().join("Outside"))
            .unwrap();
        assert!(store.delete("Outside").is_err());
        let path = store.directory("A").unwrap().join("instance.json");
        let document = store.load("A").unwrap();
        fs::remove_file(&path).unwrap();
        let external_config = external.path().join("config.json");
        fs::write(&external_config, "original").unwrap();
        std::os::unix::fs::symlink(&external_config, &path).unwrap();
        assert!(
            store
                .save_settings("A", &InstanceSettings::from(&document.instance), None)
                .is_err()
        );
        assert_eq!(fs::read_to_string(external_config).unwrap(), "original");
    }
}
