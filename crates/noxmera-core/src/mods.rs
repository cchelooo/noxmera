//! Local JAR metadata and mutations. Never loads Java classes or whole archives.
use crate::{
    InstanceStore,
    content::ContentKind,
    storage::{safe_relative, validate_portable_name},
};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const PAGE_SIZE: usize = 100;
const TEXT_LIMIT: u64 = 64 * 1024;
// Embedded icons can exceed 128 KiB (3D Skin Layers is ~342 KiB).
// Decoding has separate pixel/allocation limits in the native thumbnail reader.
const ICON_LIMIT: u64 = 2 * 1024 * 1024;
const JAR_LIMIT: u64 = 512 * 1024 * 1024;
// Cobblemon 1.7.3 has 52,100 entries; larger asset indexes can require ZIP64.
// These bound metadata work/allocation, independently of the streamed JAR size.
// Chisel 26.1.2 ships 129,982 entries in a 14.8 MiB index: twice that fits.
// The index is validated by streaming; reading metadata keeps a temporary map.
const JAR_ENTRIES_LIMIT: u64 = 262_144;
const JAR_CENTRAL_LIMIT: u64 = 32 * 1024 * 1024;
#[cfg(feature = "network")]
#[path = "mods/changes.rs"]
mod changes;
#[path = "mods/fabric_json.rs"]
pub(crate) mod fabric_json;
#[path = "mods/fingerprints.rs"]
pub(crate) mod fingerprints;
#[path = "mods/archive.rs"]
mod jar_archive;
#[cfg(feature = "network")]
#[path = "mods/jar_cache.rs"]
mod jar_cache;
#[path = "mods/order.rs"]
mod order;
pub mod packs;
#[cfg(feature = "network")]
mod removal;
mod replace;
#[cfg(feature = "network")]
#[path = "mods/review.rs"]
pub mod review;
mod sharing;
mod unpack;
#[cfg(feature = "network")]
pub(crate) use changes::{FOLDER as CHANGES, Incoming, SameMod};
#[cfg(feature = "network")]
pub use changes::{Leaving, ModChange};
pub use order::{compare_entries, natural_cmp, sort_entries};
#[cfg(feature = "network")]
pub use removal::{Aftermath, Unused, toggle_unused};
#[cfg(feature = "network")]
pub(crate) use review::JarReader;
#[derive(Clone, Debug)]
pub struct ModEntry {
    pub file_name: String,
    pub name: String,
    pub version: String,
    pub authors: String,
    pub description: String,
    pub homepage: Option<String>,
    pub modified: u64,
    pub file_stamp: (u64, Option<std::time::SystemTime>),
    pub enabled: bool,
    pub icon_path: Option<String>,
    pub warning: Option<String>,
    /// Declared by a resource or data pack.
    pub pack_formats: Option<packs::Formats>,
    /// The pack is for another Minecraft version.
    pub pack_issue: Option<packs::PackIssue>,
}
#[cfg(feature = "network")]
#[derive(Clone, Debug)]
pub struct ExistingFile {
    pub file_name: String,
    pub sha1: String,
    pub size: u64,
}
#[cfg(feature = "network")]
pub type InstalledModIds = Vec<(String, Vec<String>)>;
pub struct ModPage {
    pub entries: Vec<ModEntry>,
    pub total: usize,
    pub offset: usize,
}
/// What [`ModStore::add`] did with the selected files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    /// Files whose name was already in the list.
    pub existing: Vec<String>,
    /// Files left out, with the reason.
    pub refused: Vec<(String, String)>,
    /// ZIPs whose packs or mods were taken out of them (see `unpack`).
    pub unpacked: Vec<String>,
}
#[derive(Clone)]
pub struct ModStore {
    kind: ContentKind,
    world: Option<String>,
    instances: InstanceStore,
    name: String,
}

impl ModStore {
    pub fn new(instances: InstanceStore, name: String) -> Self {
        Self {
            instances,
            name,
            kind: ContentKind::Mod,
            world: None,
        }
    }
    pub fn for_content(instances: InstanceStore, name: String, kind: ContentKind) -> Self {
        Self {
            instances,
            name,
            kind,
            world: None,
        }
    }
    pub fn for_world(instances: InstanceStore, name: String, world: String) -> Self {
        Self {
            instances,
            name,
            kind: ContentKind::DataPack,
            world: Some(world),
        }
    }
    pub fn kind(&self) -> ContentKind {
        self.kind
    }
    pub fn folder(&self, configs: bool) -> Result<PathBuf, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let path = if configs {
            safe_relative(
                &self
                    .instances
                    .directory(&self.name)
                    .map_err(|e| e.to_string())?,
                "config",
            )?
        } else {
            self.directory()?
        };
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(path)
    }
    /// The list's folder, without creating it or waiting for a change in progress.
    pub fn location(&self) -> Option<PathBuf> {
        self.directory().ok()
    }
    fn directory(&self) -> Result<PathBuf, String> {
        let instance = self
            .instances
            .directory(&self.name)
            .map_err(|e| e.to_string())?;
        let base = if let Some(world) = &self.world {
            crate::storage::validate_name(world)?;
            let base = safe_relative(&safe_relative(&instance, "saves")?, world)?;
            if !base.is_dir() {
                return Err("El mundo ya no existe".into());
            }
            base
        } else {
            instance
        };
        safe_relative(&base, self.kind.folder())
    }
    fn file(&self, name: &str) -> Result<PathBuf, String> {
        crate::storage::validate_name(name)?;
        if !self.kind.accepts(name) {
            return Err("Tipo de archivo incompatible con esta sección".into());
        }
        let path = safe_relative(&self.directory()?, name)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("El mod debe ser un archivo local regular".into());
        }
        Ok(path)
    }
    pub fn list_page(&self, offset: usize) -> Result<ModPage, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        self.page_from_names(&self.names()?, offset)
    }
    fn names(&self) -> Result<Vec<String>, String> {
        let folder = self.directory()?;
        if !folder.exists() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if self.kind.accepts(&name) && entry.file_type().map_err(|e| e.to_string())?.is_file() {
                names.push(name);
                if names.len() > 10_000 {
                    return Err("La instancia supera el límite de 10.000 mods".into());
                }
            }
        }
        names.sort_by_cached_key(|name| name.to_lowercase());
        Ok(names)
    }
    pub fn search_names(
        &self,
        text: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<String>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        if text.len() > 256 {
            return Err("Search is too long".into());
        }
        let query = crate::search::Query::new(text);
        let names = self.names()?;
        let mut matches = Vec::new();
        for name in names {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Search cancelled".into());
            }
            if query.matches(&[&name]) {
                matches.push(name);
                continue;
            }
            let entry = self.entry(&name)?;
            if query.matches(&[&name, &entry.name, &entry.authors, &entry.version]) {
                matches.push(name);
            }
        }
        Ok(matches)
    }
    /// Every file matching `text`, read and ordered by `order` (the column
    /// titles of the editor). An entry of `known` whose size and modification
    /// time did not change is reused instead of opening the file again, so a
    /// reload only reads what changed.
    pub fn list_sorted(
        &self,
        text: &str,
        order: crate::launcher_settings::ContentOrder,
        known: &std::collections::HashMap<String, ModEntry>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<ModEntry>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        if text.len() > 256 {
            return Err("Search is too long".into());
        }
        let query = crate::search::Query::new(text);
        let mut entries = Vec::new();
        for name in self.names()? {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Search cancelled".into());
            }
            let entry = match known.get(&name) {
                Some(entry) if self.stamp(&name)? == entry.file_stamp => entry.clone(),
                _ => self.entry(&name)?,
            };
            if query.matches(&[&name, &entry.name, &entry.authors, &entry.version]) {
                entries.push(entry);
            }
        }
        self.judge_packs(&mut entries);
        sort_entries(&mut entries, order);
        Ok(entries)
    }
    fn stamp(&self, name: &str) -> Result<(u64, Option<std::time::SystemTime>), String> {
        let metadata = fs::metadata(self.file(name)?).map_err(|e| e.to_string())?;
        Ok((metadata.len(), metadata.modified().ok()))
    }
    pub fn list_named_page(&self, names: &[String], offset: usize) -> Result<ModPage, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        if names.len() > 10_000 {
            return Err("Too many files".into());
        }
        self.page_from_names(names, offset)
    }
    fn page_from_names(&self, names: &[String], offset: usize) -> Result<ModPage, String> {
        let total = names.len();
        let offset = if total == 0 {
            0
        } else {
            offset.min((total - 1) / PAGE_SIZE * PAGE_SIZE)
        };
        let mut entries = names
            .iter()
            .skip(offset)
            .take(PAGE_SIZE)
            .map(|name| self.entry(name))
            .collect::<Result<Vec<_>, _>>()?;
        self.judge_packs(&mut entries);
        Ok(ModPage {
            entries,
            total,
            offset,
        })
    }
    /// Marks the packs that are for another Minecraft version. Done for the whole
    /// list, reused entries included: the instance may have changed version.
    fn judge_packs(&self, entries: &mut [ModEntry]) {
        if entries.iter().all(|entry| entry.pack_formats.is_none()) {
            return;
        }
        let game = self.instances.load(&self.name).ok().and_then(|document| {
            packs::Game::find(
                self.kind,
                &document.instance.version,
                self.instances.paths().root(),
            )
        });
        for entry in entries {
            entry.pack_issue = game
                .as_ref()
                .zip(entry.pack_formats)
                .and_then(|(game, formats)| formats.issue(self.kind, game));
        }
    }
    fn entry(&self, name: &str) -> Result<ModEntry, String> {
        entry_at(&self.file(name)?, name, self.kind)
    }
    #[cfg(feature = "network")]
    pub fn find_installed(
        &self,
        candidates: &[(String, u64)],
    ) -> Result<Option<ExistingFile>, String> {
        self.find_file(candidates, true)
    }
    /// One of these files, by SHA-1 and size, among the mods that are on, or off.
    #[cfg(feature = "network")]
    pub(crate) fn find_file(
        &self,
        candidates: &[(String, u64)],
        on: bool,
    ) -> Result<Option<ExistingFile>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let folder = self.directory()?;
        if !folder.exists() || candidates.is_empty() {
            return Ok(None);
        }
        let mut count = 0;
        let mut checked = 0u64;
        for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !self.kind.accepts(&name)
                || is_enabled(&name) != on
                || !entry.file_type().map_err(|e| e.to_string())?.is_file()
            {
                continue;
            }
            count += 1;
            if count > 10_000 {
                return Err("La instancia supera 10.000 mods".into());
            }
            let size = entry.metadata().map_err(|e| e.to_string())?.len();
            if !candidates.iter().any(|(_, expected)| *expected == size) {
                continue;
            }
            checked += size;
            if checked > 1024 * 1024 * 1024 {
                return Err("La verificación de mods instalados supera 1 GiB".into());
            }
            let path = self.file(&name)?;
            let sha1 = file_sha1(&path)?;
            if candidates
                .iter()
                .any(|(expected, _)| sha1.eq_ignore_ascii_case(expected))
            {
                return Ok(Some(ExistingFile {
                    file_name: name,
                    sha1,
                    size,
                }));
            }
        }
        Ok(None)
    }
    #[cfg(feature = "network")]
    pub(crate) fn add_downloads(
        &self,
        sources: &[PathBuf],
        revision: &[u8],
        existing: &[ExistingFile],
    ) -> Result<usize, String> {
        self.add_checked(sources, revision, |this| {
            this.check_reviewed(None, existing)
        })
    }
    /// The instance still has the mods that the plan was reviewed against.
    #[cfg(feature = "network")]
    fn check_reviewed(
        &self,
        snapshot: Option<&InstalledModIds>,
        existing: &[ExistingFile],
    ) -> Result<(), String> {
        if let Some(expected) = snapshot
            && &self.installed_mod_ids()? != expected
        {
            return Err("Los mods de la instancia cambiaron. Revisa los cambios de nuevo.".into());
        }
        for expected in existing {
            let path = self.file(&expected.file_name).map_err(
                |_| "Una dependencia instalada cambió o fue retirada; revisa la selección de nuevo",
            )?;
            if fs::metadata(&path).map_err(|e| e.to_string())?.len() != expected.size
                || !file_sha1(&path)?.eq_ignore_ascii_case(&expected.sha1)
            {
                return Err(
                    "Un mod instalado cambió durante la descarga; revisa la selección de nuevo"
                        .into(),
                );
            }
        }
        Ok(())
    }

    #[cfg(feature = "network")]
    pub fn installed_mod_ids(&self) -> Result<InstalledModIds, String> {
        mod_ids_in_folder(&self.directory()?, false)
    }
    pub fn icon(&self, entry: &ModEntry) -> Result<Option<Vec<u8>>, String> {
        if entry.icon_path.is_none() {
            return Ok(None);
        }
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        icon_at(&self.file(&entry.file_name)?, entry)
    }
    pub fn set_enabled(&self, names: &[String], enabled: bool) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let mut moves = Vec::new();
        for name in names {
            let source = self.file(name)?;
            if enabled == is_enabled(name) {
                continue;
            }
            let target_name = if enabled {
                name[..name.len() - 9].to_owned()
            } else {
                format!("{name}.disabled")
            };
            let target = safe_relative(&self.directory()?, &target_name)?;
            if target.try_exists().map_err(|e| e.to_string())? {
                return Err(format!("Ya existe {target_name}; no se sobrescribirá"));
            }
            if !moves.iter().any(|(previous, _)| previous == &source) {
                moves.push((source, target));
            }
        }
        // Enabling must not leave two active JARs with the same mod ID.
        if enabled && self.kind == ContentKind::Mod && !moves.is_empty() {
            let enabling: Vec<PathBuf> = moves.iter().map(|(source, _)| source.clone()).collect();
            check_incoming(&self.directory()?, &enabling, false, self.review_flavor()?)?;
        }
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (source, target) in moves {
            if let Err(error) = fs::rename(&source, &target) {
                for (old, new) in moved.iter().rev() {
                    fs::rename(new, old)
                        .map_err(|rollback| format!("No se pudo revertir el cambio: {rollback}"))?;
                }
                return Err(file_in_use(error));
            }
            moved.push((source, target));
        }
        Ok(())
    }
    /// Read what the check before installing needs from every active mod, so the
    /// first install of a session does not wait for it. Blocking and read-only
    /// (no lock): call it in the background when a mods download opens.
    #[cfg(feature = "network")]
    pub fn warm_install_check(&self) {
        if self.kind != ContentKind::Mod {
            return;
        }
        let (Ok(folder), Ok(flavor)) = (self.directory(), self.review_flavor()) else {
            return;
        };
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten().take(10_000) {
            let name = entry.file_name();
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && name
                    .to_str()
                    .is_some_and(|name| is_mod(name) && is_enabled(name))
            {
                jar_cache::read(&entry.path(), flavor);
            }
        }
    }
    fn review_flavor(&self) -> Result<Option<review::Flavor>, String> {
        let instance = self
            .instances
            .load(&self.name)
            .map_err(|e| e.to_string())?
            .instance;
        Ok(instance
            .loader
            .as_deref()
            .and_then(|loader| review::Flavor::from_loader(loader, &instance.version)))
    }
    pub fn remove(&self, names: &[String]) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let paths = names
            .iter()
            .map(|name| self.file(name))
            .collect::<Result<Vec<_>, _>>()?;
        let paths: Vec<_> = paths
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        crate::trash::move_to_trash(&paths)
    }
    /// Adds the files that fit and reports the rest: a mod that is already there
    /// (or that cannot be added) does not keep the others out. Nothing is
    /// overwritten. An error means that nothing was added.
    pub fn add(&self, sources: &[PathBuf]) -> Result<Added, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let folder = self.directory()?;
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        // One active JAR per mod ID, as in catalog downloads.
        let mut mods = match self.kind {
            ContentKind::Mod => Some(ModSet::active(&folder, self.review_flavor()?)?),
            _ => None,
        };
        let mut result = Added::default();
        let label = |source: &Path| {
            let name = source.file_name().unwrap_or_default();
            name.to_string_lossy().into_owned()
        };
        // Deleted on return, once its files were copied.
        let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        for source in sources {
            match unpack::expand(self.kind, source, scratch.path()) {
                Ok(None) => files.push(source.clone()),
                Ok(Some(found)) => {
                    result.unpacked.push(label(source));
                    files.extend(found);
                }
                Err(error) => result.refused.push((label(source), error)),
            }
        }
        let mut staged: Vec<(tempfile::NamedTempFile, PathBuf)> = Vec::new();
        for source in &files {
            let (name, target) = match self.check_source(&folder, source) {
                Ok(checked) => checked,
                Err(error) => {
                    result.refused.push((label(source), error));
                    continue;
                }
            };
            // Its disabled (or enabled) twin counts too: with both in the folder,
            // neither can be switched without overwriting the other.
            let twin = match name.len().checked_sub(".disabled".len()) {
                Some(end) if !is_enabled(name) => folder.join(&name[..end]),
                _ => folder.join(format!("{name}.disabled")),
            };
            let taken = |path: &Path| path.exists() || staged.iter().any(|(_, at)| at == path);
            if taken(&target) || taken(&twin) {
                result.existing.push(name.to_owned());
                continue;
            }
            if is_enabled(name)
                && let Some(mods) = &mut mods
                && let Err(error) = mods.admit(source)
            {
                result.refused.push((label(source), error));
                continue;
            }
            staged.push((stage(&folder, source)?, target));
        }
        result.added = publish(staged)?;
        Ok(result)
    }
    /// All or nothing: a download that does not fit leaves the folder as it was.
    #[cfg(any(feature = "network", test))]
    pub(crate) fn add_checked(
        &self,
        sources: &[PathBuf],
        revision: &[u8],
        check: impl FnOnce(&Self) -> Result<(), String>,
    ) -> Result<usize, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let document = self.instances.load(&self.name).map_err(|e| e.to_string())?;
        if document.revision() != revision {
            return Err("La instancia cambió durante la descarga. Vuelve a abrir Descargar".into());
        }
        check(self)?;
        let folder = self.directory()?;
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut staged: Vec<(tempfile::NamedTempFile, PathBuf)> = Vec::new();
        let mut incoming = Vec::new();
        for source in sources {
            let (name, target) = self.check_source(&folder, source)?;
            if target.exists() && same_bytes(source, &self.file(name)?)? {
                continue;
            }
            if target.exists() || staged.iter().any(|(_, other)| other == &target) {
                return Err(format!("Ya existe {name}; no se sobrescribirá"));
            }
            staged.push((stage(&folder, source)?, target));
            if is_enabled(name) {
                incoming.push(source.clone());
            }
        }
        if self.kind == ContentKind::Mod {
            check_incoming(&folder, &incoming, true, self.review_flavor()?)?;
        }
        publish(staged)
    }
    /// The portable name and destination of a file that this list accepts.
    fn check_source<'a>(
        &self,
        folder: &Path,
        source: &'a Path,
    ) -> Result<(&'a str, PathBuf), String> {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Nombre de archivo inválido")?;
        validate_portable_name(name)?;
        if !self.kind.accepts(name) {
            return Err("Selecciona un JAR para Mods o un ZIP para packs".into());
        }
        let metadata = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > JAR_LIMIT {
            return Err("Mod inválido: debe ser un archivo regular de hasta 512 MiB".into());
        }
        archive(source)?;
        Ok((name, safe_relative(folder, name)?))
    }
    pub fn export(&self, name: &str, target: &Path) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let source = self.file(name)?;
        let parent = target.parent().ok_or("Destino inválido")?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        let count = std::io::copy(
            &mut File::open(source)
                .map_err(|e| e.to_string())?
                .take(JAR_LIMIT + 1),
            &mut temporary,
        )
        .map_err(|e| e.to_string())?;
        if count > JAR_LIMIT {
            return Err("El mod supera 512 MiB".into());
        }
        temporary
            .persist_noclobber(target)
            .map_err(|_| "El destino ya existe o no se pudo exportar el mod")?;
        Ok(())
    }
    /// SHA-1 of one listed file, to find its catalog page (and icon) by hash.
    #[cfg(feature = "network")]
    pub fn sha1(&self, name: &str) -> Result<String, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let path = self.file(name)?;
        if fs::metadata(&path).map_err(|e| e.to_string())?.len() > JAR_LIMIT {
            return Err("El archivo es demasiado grande".into());
        }
        file_sha1(&path)
    }
}

/// A verified copy next to its destination, not visible in the list yet.
fn stage(folder: &Path, source: &Path) -> Result<tempfile::NamedTempFile, String> {
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    let mut input = File::open(source)
        .map_err(|e| e.to_string())?
        .take(JAR_LIMIT + 1);
    let count = std::io::copy(&mut input, &mut file).map_err(|e| e.to_string())?;
    if count > JAR_LIMIT {
        return Err("El mod supera 512 MiB".into());
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(file)
}
/// Gives every staged file its name, or none of them.
fn publish(staged: Vec<(tempfile::NamedTempFile, PathBuf)>) -> Result<usize, String> {
    let mut published = Vec::new();
    for (file, target) in staged {
        if let Err(error) = file.persist_noclobber(&target) {
            for path in published {
                fs::remove_file(path)
                    .map_err(|e| format!("No se pudo revertir la importación: {e}"))?;
            }
            return Err(error.to_string());
        }
        published.push(target);
    }
    Ok(published.len())
}

/// Windows refuses to rename or delete a file a running Minecraft keeps open
/// (a loaded mod, the active resource pack): say so instead of the OS text.
fn file_in_use(error: std::io::Error) -> String {
    // ERROR_SHARING_VIOLATION
    if cfg!(windows) && error.raw_os_error() == Some(32) {
        "Minecraft está usando el archivo; ciérralo para cambiarlo".into()
    } else {
        error.to_string()
    }
}

#[cfg(feature = "network")]
fn file_sha1(path: &Path) -> Result<String, String> {
    use sha1::{Digest, Sha1};
    let mut input = File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha1::new();
    let mut buffer = [0; 8192];
    loop {
        let len = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if len == 0 {
            break;
        }
        hash.update(&buffer[..len]);
    }
    Ok(hex::encode(hash.finalize()))
}
#[cfg(any(feature = "network", test))]
pub(crate) fn same_bytes(first: &Path, second: &Path) -> Result<bool, String> {
    let mut a = File::open(first).map_err(|e| e.to_string())?;
    let mut b = File::open(second).map_err(|e| e.to_string())?;
    let size = a.metadata().map_err(|e| e.to_string())?.len();
    if size > JAR_LIMIT || size != b.metadata().map_err(|e| e.to_string())?.len() {
        return Ok(false);
    }
    let mut left = [0; 8192];
    let mut right = [0; 8192];
    loop {
        let count = a.read(&mut left).map_err(|e| e.to_string())?;
        if count == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..count])
            .map_err(|e| e.to_string())?;
        if left[..count] != right[..count] {
            return Ok(false);
        }
    }
}
pub(crate) fn jar_ids(path: &Path) -> Result<Vec<String>, String> {
    ids_in(&mut archive(path)?)
}
fn mcmod_entries(metadata: &Value) -> &[Value] {
    metadata
        .as_array()
        .or_else(|| metadata.get("modList").and_then(Value::as_array))
        .map_or(&[], Vec::as_slice)
}
fn ids_in(zip: &mut JarArchive) -> Result<Vec<String>, String> {
    let names = [
        "fabric.mod.json",
        "quilt.mod.json",
        "META-INF/neoforge.mods.toml",
        "META-INF/mods.toml",
        "mcmod.info",
    ];
    let Some(name) = names.into_iter().find(|name| contains_entry(zip, name)) else {
        return Ok(vec![]);
    };
    let bytes = read_entry(zip, name, TEXT_LIMIT)?;
    let mut ids = Vec::new();
    if name.ends_with(".toml") {
        let value: toml::Value =
            toml::from_str(std::str::from_utf8(&bytes).map_err(|_| "Metadatos no son UTF-8")?)
                .map_err(|_| "Metadatos TOML inválidos")?;
        if let Some(mods) = value.get("mods").and_then(toml::Value::as_array) {
            for item in mods {
                if let Some(id) = item.get("modId").and_then(toml::Value::as_str) {
                    ids.push(id.to_owned());
                }
            }
        }
    } else {
        let value: Value = if name == "fabric.mod.json" {
            fabric_json::parse(&bytes)?
        } else {
            serde_json::from_slice(&bytes).map_err(|_| "Metadatos JSON inválidos")?
        };
        match name {
            "fabric.mod.json" => {
                if let Some(id) = value.get("id").and_then(Value::as_str) {
                    ids.push(id.to_owned());
                }
            }
            "quilt.mod.json" => {
                if let Some(id) = value
                    .get("quilt_loader")
                    .and_then(|v| v.get("id"))
                    .and_then(Value::as_str)
                {
                    ids.push(id.to_owned());
                }
            }
            _ => {
                for item in mcmod_entries(&value) {
                    if let Some(id) = item.get("modid").and_then(Value::as_str) {
                        ids.push(id.to_owned());
                    }
                }
            }
        }
    }
    if ids.len() > 64 || ids.iter().any(|id| id.is_empty() || id.len() > 128) {
        return Err("El JAR declara demasiados mods o IDs inválidos".into());
    }
    Ok(ids)
}
/// Enabled mod JARs of a folder with the mod IDs each declares. Unreadable files
/// are listed without IDs; the count is bounded like the other folder scans.
pub fn enabled_mod_ids(folder: &Path) -> Vec<(String, Vec<String>)> {
    mod_ids_in_folder(folder, true).unwrap_or_default()
}

fn mod_ids_in_folder(
    folder: &Path,
    active_only: bool,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.to_string()),
    };
    let mut found = Vec::new();
    for entry in entries.flatten().take(10_000) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !entry.file_type().is_ok_and(|kind| kind.is_file())
            || !is_mod(&name)
            || (active_only && !is_enabled(&name))
        {
            continue;
        }
        let ids = jar_cache::read(&entry.path(), None)
            .map(|(ids, _)| ids.as_ref().clone())
            .unwrap_or_default();
        found.push((name, ids));
    }
    found.sort();
    Ok(found)
}
/// The active mods of a folder plus the ones being added or enabled: one active
/// JAR per mod ID, and no incompatibility declared in either direction (reviews
/// A2/A3), as `flavor` reads them.
struct ModSet {
    flavor: Option<review::Flavor>,
    active: std::collections::HashSet<String>,
    incoming: std::collections::HashSet<String>,
    jars: Vec<review::Jar>,
}
impl ModSet {
    fn active(folder: &Path, flavor: Option<review::Flavor>) -> Result<Self, String> {
        Self::active_except(folder, flavor, &[])
    }
    /// As if the files in `leaving` were already gone.
    fn active_except(
        folder: &Path,
        flavor: Option<review::Flavor>,
        leaving: &[String],
    ) -> Result<Self, String> {
        let mut set = Self {
            flavor,
            active: Default::default(),
            incoming: Default::default(),
            jars: Vec::new(),
        };
        let mut count = 0;
        for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !is_mod(name) || !is_enabled(name) || leaving.iter().any(|file| file == name) {
                continue;
            }
            count += 1;
            if count > 10_000 {
                return Err("La instancia supera 10.000 mods".into());
            }
            // Active mods rarely change between installs: remembered by size and date.
            let Some((ids, declared)) = jar_cache::read(&entry.path(), flavor) else {
                continue;
            };
            set.active.extend(ids.iter().cloned());
            if let Some(declared) = declared {
                set.jars.push(review::Jar::from_declared(
                    name.to_owned(),
                    declared.as_ref().clone(),
                    false,
                ));
            }
        }
        Ok(set)
    }
    /// Adds an incoming archive to the set, if its mod IDs are free. An unreadable
    /// one is an error only when `strict` (new files, already validated as
    /// archives): enabling an existing one declares nothing that could collide.
    fn push(&mut self, path: &Path, strict: bool) -> Result<Vec<String>, String> {
        let read = archive(path).and_then(|mut zip| ids_in(&mut zip).map(|ids| (zip, ids)));
        let (mut zip, ids) = match read {
            Ok(read) => read,
            Err(error) if strict => return Err(error),
            Err(_) => return Ok(vec![]),
        };
        for (index, id) in ids.iter().enumerate() {
            if self.active.contains(id) {
                return Err(format!(
                    "Ya existe una versión activa de {id}. Retírala desde Mods antes de instalar otra"
                ));
            }
            if self.incoming.contains(id) || ids[..index].contains(id) {
                return Err(format!("La selección incluye dos versiones del mod {id}"));
            }
        }
        self.incoming.extend(ids.iter().cloned());
        if let Some(flavor) = self.flavor {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.jars
                .push(review::Jar::read(name.into_owned(), &mut zip, flavor, true));
        }
        Ok(ids)
    }
    fn conflict(&self) -> Result<(), String> {
        if let Some(flavor) = self.flavor
            && let Some(review::Finding::Incompatible { first, second, .. }) =
                review::incoming_conflict(flavor, &self.jars)
        {
            return Err(format!("{first} declara que no funciona con {second}"));
        }
        Ok(())
    }
    /// Adds one new archive, or leaves the set as it was.
    fn admit(&mut self, path: &Path) -> Result<(), String> {
        let ids = self.push(path, true)?;
        if let Err(error) = self.conflict() {
            self.jars.pop();
            for id in &ids {
                self.incoming.remove(id);
            }
            return Err(error);
        }
        Ok(())
    }
}
/// Before adding or enabling `incoming` mods, all of them or none (see [`ModSet`]).
fn check_incoming(
    folder: &Path,
    incoming: &[PathBuf],
    strict: bool,
    flavor: Option<review::Flavor>,
) -> Result<(), String> {
    if incoming.is_empty() {
        return Ok(());
    }
    let mut mods = ModSet::active(folder, flavor)?;
    for path in incoming {
        mods.push(path, strict)?;
    }
    mods.conflict()
}

#[cfg(feature = "network")]
pub(crate) fn validate_global_folder(folder: &Path) -> Result<(), String> {
    validate_global_update(None, folder, &std::collections::HashSet::new())
}

/// The mods folder an update would leave: `local` without the lowercase names
/// in `removed` or replaced by `staged`, plus `staged`. Active IDs must stay
/// unique; disabled archives are validated only when staged (local ones were
/// already inspected by the snapshot).
#[cfg(feature = "network")]
pub(crate) fn validate_global_update(
    local: Option<&Path>,
    staged: &Path,
    removed: &std::collections::HashSet<String>,
) -> Result<(), String> {
    fn mods(folder: &Path) -> Result<Vec<(String, std::path::PathBuf)>, String> {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(error.to_string()),
        };
        let mut result = vec![];
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                return Err("Invalid Global mod filename".into());
            };
            if is_mod(&name) {
                result.push((name, entry.path()));
                if result.len() > 10000 {
                    return Err("Too many installed mods".into());
                }
            }
        }
        Ok(result)
    }
    let staged = mods(staged)?;
    let replaced: std::collections::HashSet<String> = staged
        .iter()
        .map(|(name, _)| name.to_lowercase())
        .chain(removed.iter().cloned())
        .collect();
    let mut entries: Vec<_> = match local {
        Some(local) => mods(local)?
            .into_iter()
            .filter(|(name, _)| !replaced.contains(&name.to_lowercase()))
            .map(|(name, path)| (name, path, true))
            .collect(),
        None => vec![],
    };
    entries.extend(staged.into_iter().map(|(name, path)| (name, path, false)));
    if entries.len() > 10000 {
        return Err("Too many installed mods".into());
    }
    let mut ids = std::collections::HashSet::new();
    for (name, path, local) in entries {
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("Global mods must be regular files".into());
        }
        if is_enabled(&name) {
            for id in jar_ids(&path).map_err(|error| format!("{name}: {error}"))? {
                if !ids.insert(id.clone()) {
                    return Err(format!(
                        "Global update would duplicate the active mod ID: {id}"
                    ));
                }
            }
        } else if !local {
            validate_archive(&path).map_err(|error| format!("{name}: {error}"))?;
        }
    }
    Ok(())
}

/// What the list shows of the file at `path`, which has the name `name` in the instance.
pub(crate) fn entry_at(path: &Path, name: &str, kind: ContentKind) -> Result<ModEntry, String> {
    let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
    let mut entry = ModEntry {
        name: name[..name.len() - if is_enabled(name) { 4 } else { 13 }].to_owned(),
        file_name: name.to_owned(),
        version: String::new(),
        authors: String::new(),
        description: String::new(),
        homepage: None,
        file_stamp: (metadata.len(), metadata.modified().ok()),
        modified: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_secs()),
        enabled: is_enabled(name),
        icon_path: None,
        warning: None,
        pack_formats: None,
        pack_issue: None,
    };
    if let Err(error) = if kind == ContentKind::Mod {
        metadata_from_jar(path, &mut entry)
    } else {
        metadata_from_pack(path, kind, &mut entry)
    } {
        entry.warning = Some(error);
    }
    Ok(entry)
}
pub(crate) fn icon_at(path: &Path, entry: &ModEntry) -> Result<Option<Vec<u8>>, String> {
    let Some(name) = &entry.icon_path else {
        return Ok(None);
    };
    read_entry(&mut archive(path)?, name, ICON_LIMIT).map(Some)
}
/// Local mod/pack enable state, matching the case-insensitive accepted suffixes.
pub fn is_enabled(name: &str) -> bool {
    !name.to_ascii_lowercase().ends_with(".disabled")
}
fn contains_entry(archive: &JarArchive, name: &str) -> bool {
    archive.index_for_name(name).is_some()
}
pub(crate) fn is_mod(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jar") || lower.ends_with(".jar.disabled")
}

/// An attribute of a JAR manifest's main section. Lines starting with one space continue
/// the previous one: the JAR format wraps values at 72 bytes (`Embedded-Dependencies-Mod`
/// paths often are).
pub(crate) fn manifest_attribute(text: &str, key: &str) -> Option<String> {
    let mut value: Option<String> = None;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix(' ') {
            if let Some(value) = &mut value {
                value.push_str(rest);
            }
            continue;
        }
        if value.is_some() || line.is_empty() {
            // The attribute ended, or the main section did.
            break;
        }
        if let Some((name, rest)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case(key)
        {
            value = Some(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        }
    }
    value.map(|value| value.trim().to_owned())
}

/// Where Forge finds the mod of a JAR that only wraps it (Sinytra Connector): the manifest's
/// `Embedded-Dependencies-Mod`, loaded as if it were the JAR itself.
pub(crate) fn embedded_mod(manifest: &str) -> Option<String> {
    manifest_attribute(manifest, "Embedded-Dependencies-Mod")
        .filter(|path| path.ends_with(".jar") && !path.starts_with('/') && !path.contains(".."))
}

/// The mods.toml of the embedded mod, when the JAR has none of its own.
fn embedded_toml(archive: &mut JarArchive) -> Option<Vec<u8>> {
    let manifest = read_entry(archive, "META-INF/MANIFEST.MF", TEXT_LIMIT).ok()?;
    let path = embedded_mod(&String::from_utf8_lossy(&manifest))?;
    let bytes = read_entry(archive, &path, 64 * 1024 * 1024).ok()?;
    let mut inner = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"]
        .into_iter()
        .find_map(|name| {
            let entry = inner.by_name(name).ok()?;
            if entry.size() > TEXT_LIMIT {
                return None;
            }
            let mut text = Vec::new();
            entry.take(TEXT_LIMIT).read_to_end(&mut text).ok()?;
            Some(text)
        })
}

pub(crate) type JarArchive = zip::ZipArchive<BufReader<File>>;
#[cfg(feature = "network")]
pub(crate) fn validate_archive(path: &Path) -> Result<(), String> {
    jar_archive::open(path).map(|_| ())
}
pub(crate) fn archive(path: &Path) -> Result<JarArchive, String> {
    let (file, entries) = jar_archive::open(path)?;
    let archive = zip::ZipArchive::new(file).map_err(|_| "El archivo no es un JAR/ZIP válido")?;
    // The reader keeps one entry per name, so a JAR packed with a repeated name (which the
    // game still loads) lists fewer entries than its directory declares.
    if archive.len() as u64 > entries
        || (archive.len() as u64 != entries && !archive.has_duplicate_names())
    {
        return Err("Cantidad de entradas ZIP inválida".into());
    }
    Ok(archive)
}

pub(crate) fn read_entry(
    archive: &mut JarArchive,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let file = archive
        .by_name(name)
        .map_err(|_| "Metadatos no encontrados")?;
    if file.size() > limit {
        return Err("Metadatos o icono demasiado grandes".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "No se pudieron leer los metadatos")?;
    if bytes.len() as u64 > limit {
        return Err("Metadatos demasiado grandes".into());
    }
    Ok(bytes)
}

fn short(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}
fn string(value: Option<&Value>, max: usize) -> String {
    value
        .and_then(Value::as_str)
        .map_or(String::new(), |s| short(s, max))
}
fn metadata_from_pack(path: &Path, kind: ContentKind, entry: &mut ModEntry) -> Result<(), String> {
    let mut zip = archive(path)?;
    if contains_entry(&zip, "pack.png") {
        entry.icon_path = Some("pack.png".into());
    }
    if contains_entry(&zip, "pack.mcmeta") {
        let value: Value =
            serde_json::from_slice(&read_entry(&mut zip, "pack.mcmeta", TEXT_LIMIT)?)
                .map_err(|_| "pack.mcmeta inválido")?;
        if let Some(pack) = value.get("pack") {
            let formats = packs::Formats::read(pack);
            entry.version = formats.label();
            entry.pack_formats = Some(formats);
            entry.description = pack
                .get("description")
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                        .chars()
                        .take(512)
                        .collect()
                })
                .unwrap_or_default();
        }
    } else if kind != ContentKind::Shader {
        return Err("No se encontró pack.mcmeta en la raíz".into());
    }
    if kind == ContentKind::Shader
        && !zip
            .file_names()
            .flatten()
            .any(|n| n.starts_with("shaders/"))
    {
        return Err("El ZIP no contiene la carpeta shaders".into());
    }
    Ok(())
}
fn metadata_from_jar(path: &Path, entry: &mut ModEntry) -> Result<(), String> {
    let mut archive = archive(path)?;
    let mut icon = None;
    if contains_entry(&archive, "fabric.mod.json") {
        let metadata =
            fabric_json::parse(&read_entry(&mut archive, "fabric.mod.json", TEXT_LIMIT)?)?;
        entry.name = string(metadata.get("name").or_else(|| metadata.get("id")), 160);
        entry.version = string(metadata.get("version"), 96);
        entry.description = string(metadata.get("description"), 2048);
        entry.homepage = metadata
            .pointer("/contact/homepage")
            .and_then(Value::as_str)
            .map(|url| short(url, 2048));
        entry.authors =
            metadata
                .get("authors")
                .and_then(Value::as_array)
                .map_or(String::new(), |authors| {
                    authors
                        .iter()
                        .take(8)
                        .map(|author| {
                            string(
                                if author.is_string() {
                                    Some(author)
                                } else {
                                    author.get("name")
                                },
                                80,
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                });
        icon = metadata
            .get("icon")
            .and_then(|icon| {
                icon.as_str()
                    .or_else(|| icon.as_object()?.values().find_map(Value::as_str))
            })
            .map(str::to_owned);
    } else if contains_entry(&archive, "quilt.mod.json") {
        let metadata: Value =
            serde_json::from_slice(&read_entry(&mut archive, "quilt.mod.json", TEXT_LIMIT)?)
                .map_err(|_| "quilt.mod.json inválido")?;
        let loader = &metadata["quilt_loader"];
        let meta = &loader["metadata"];
        entry.name = string(meta.get("name").or_else(|| loader.get("id")), 160);
        entry.version = string(loader.get("version"), 96);
        entry.description = string(meta.get("description"), 2048);
        entry.homepage = meta
            .pointer("/contact/homepage")
            .and_then(Value::as_str)
            .map(|url| short(url, 2048));
        entry.authors =
            meta.get("contributors")
                .and_then(Value::as_object)
                .map_or(String::new(), |authors| {
                    authors
                        .keys()
                        .take(8)
                        .map(|author| short(author, 80))
                        .collect::<Vec<_>>()
                        .join(", ")
                });
        icon = meta.get("icon").and_then(Value::as_str).map(str::to_owned);
    } else {
        let name = if contains_entry(&archive, "META-INF/neoforge.mods.toml") {
            "META-INF/neoforge.mods.toml"
        } else {
            "META-INF/mods.toml"
        };
        let toml = if contains_entry(&archive, name) {
            Some(read_entry(&mut archive, name, TEXT_LIMIT)?)
        } else {
            embedded_toml(&mut archive)
        };
        if let Some(bytes) = toml {
            let content = std::str::from_utf8(&bytes).map_err(|_| "TOML no es UTF-8")?;
            let metadata: toml::Value =
                toml::from_str(content).map_err(|_| "mods.toml inválido")?;
            if let Some(meta) = metadata
                .get("mods")
                .and_then(toml::Value::as_array)
                .and_then(|mods| mods.first())
            {
                let field = |key: &str, limit| {
                    meta.get(key)
                        .and_then(toml::Value::as_str)
                        .map_or(String::new(), |s| short(s, limit))
                };
                entry.name = field("displayName", 160);
                entry.version = field("version", 96);
                entry.description = field("description", 2048);
                entry.authors = field("authors", 640);
                entry.homepage = meta
                    .get("displayURL")
                    .and_then(toml::Value::as_str)
                    .map(|url| short(url, 2048));
                icon = meta
                    .get("logoFile")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned);
            }
        } else if contains_entry(&archive, "mcmod.info") {
            let metadata: Value =
                serde_json::from_slice(&read_entry(&mut archive, "mcmod.info", TEXT_LIMIT)?)
                    .map_err(|_| "mcmod.info inválido")?;
            let meta = mcmod_entries(&metadata)
                .first()
                .ok_or("mcmod.info sin mods")?;
            entry.name = string(meta.get("name"), 160);
            entry.version = string(meta.get("version"), 96);
            entry.description = string(meta.get("description"), 2048);
            entry.homepage = meta
                .get("url")
                .and_then(Value::as_str)
                .map(|url| short(url, 2048));
            entry.authors =
                meta.get("authorList")
                    .and_then(Value::as_array)
                    .map_or(String::new(), |authors| {
                        authors
                            .iter()
                            .take(8)
                            .map(|author| string(Some(author), 80))
                            .collect::<Vec<_>>()
                            .join(", ")
                    });
            icon = meta
                .get("logoFile")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
    }
    if entry.version == "${file.jarVersion}" && contains_entry(&archive, "META-INF/MANIFEST.MF") {
        let bytes = read_entry(&mut archive, "META-INF/MANIFEST.MF", TEXT_LIMIT)?;
        entry.version =
            manifest_attribute(&String::from_utf8_lossy(&bytes), "Implementation-Version")
                .map_or(String::new(), |s| short(&s, 96));
    }
    if entry.name.is_empty() {
        entry.name = entry.file_name.clone();
    }
    entry.icon_path = icon.filter(|path| path.len() <= 512 && contains_entry(&archive, path));
    if entry.icon_path.is_none() {
        // Some authors ship a pack/logo image without declaring logoFile.
        // Never guess from item textures or an arbitrary image in assets/.
        entry.icon_path = ["pack.png", "icon.png", "logo.png"]
            .into_iter()
            .find(|path| contains_entry(&archive, path))
            .map(str::to_owned);
    }
    Ok(())
}

/// What a review shows for a JAR: its display name, version and icon entry. Never fails;
/// a JAR without readable metadata shows its file name.
#[derive(Clone, Debug, Default)]
pub struct JarDisplay {
    pub name: String,
    pub version: String,
    pub icon_path: Option<String>,
    pub server_only: bool,
}
pub(crate) fn jar_display(path: &Path) -> JarDisplay {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut entry = ModEntry {
        name: String::new(),
        file_name: file_name.to_owned(),
        version: String::new(),
        authors: String::new(),
        description: String::new(),
        homepage: None,
        file_stamp: (0, None),
        modified: 0,
        enabled: true,
        icon_path: None,
        warning: None,
        pack_formats: None,
        pack_issue: None,
    };
    let _ = metadata_from_jar(path, &mut entry);
    let server_only = archive(path)
        .ok()
        .and_then(|mut archive| read_entry(&mut archive, "fabric.mod.json", TEXT_LIMIT).ok())
        .and_then(|raw| fabric_json::parse(&raw).ok())
        .is_some_and(|value| value["environment"] == "server");
    JarDisplay {
        name: if entry.name.is_empty() {
            file_name.to_owned()
        } else {
            entry.name
        },
        version: entry.version,
        icon_path: entry.icon_path,
        server_only,
    }
}
/// Reads a JAR's icon entry for a review row, bounded like the editor's icons.
pub fn jar_icon(path: &Path, entry: &str) -> Option<Vec<u8>> {
    let mut archive = archive(path).ok()?;
    read_entry(&mut archive, entry, ICON_LIMIT).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, LauncherPaths};
    fn setup() -> (tempfile::TempDir, ModStore) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        instances
            .create(&Instance::new("test".into(), "1.21.1".into()))
            .unwrap();
        (root, ModStore::new(instances, "test".into()))
    }
    fn jar(path: &Path, entries: &[(&str, &[u8])]) {
        let mut archive = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in entries {
            archive
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(bytes).unwrap();
        }
        archive.finish().unwrap();
    }
    #[test]
    fn sorted_list_orders_by_display_name_filters_and_reuses_unchanged_entries() {
        use crate::launcher_settings::{ContentColumn, ContentOrder};
        use std::{collections::HashMap, sync::atomic::AtomicBool};
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for (file, name, version) in [
            ("a-file.jar", "Zebra", "1.10"),
            ("z-file.jar", "Apple", "1.9"),
            ("m-file.jar.disabled", "Mango", "2"),
        ] {
            let json = format!(r#"{{"id":"{file}","name":"{name}","version":"{version}"}}"#);
            jar(&folder.join(file), &[("fabric.mod.json", json.as_bytes())]);
        }
        let cancel = AtomicBool::new(false);
        let by = |column, descending| ContentOrder { column, descending };
        let names = |entries: &[ModEntry]| {
            entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        };
        let first = store
            .list_sorted("", ContentOrder::default(), &HashMap::new(), &cancel)
            .unwrap();
        // The title the user sees, not the file name.
        assert_eq!(names(&first), ["Apple", "Mango", "Zebra"]);
        let reversed = store
            .list_sorted(
                "",
                by(ContentColumn::Version, true),
                &HashMap::new(),
                &cancel,
            )
            .unwrap();
        assert_eq!(names(&reversed), ["Mango", "Zebra", "Apple"]);
        let status = store
            .list_sorted(
                "",
                by(ContentColumn::Status, false),
                &HashMap::new(),
                &cancel,
            )
            .unwrap();
        assert_eq!(names(&status), ["Apple", "Zebra", "Mango"]);
        assert_eq!(
            names(
                &store
                    .list_sorted("zeb", ContentOrder::default(), &HashMap::new(), &cancel)
                    .unwrap()
            ),
            ["Zebra"]
        );
        // Unchanged files are not opened again; a changed one is.
        let mut known: HashMap<_, _> = first
            .into_iter()
            .map(|entry| (entry.file_name.clone(), entry))
            .collect();
        known.get_mut("a-file.jar").unwrap().name = "Cached".into();
        known.get_mut("z-file.jar").unwrap().name = "Stale".into();
        known.get_mut("z-file.jar").unwrap().file_stamp.0 += 1;
        let reused = store
            .list_sorted("", ContentOrder::default(), &known, &cancel)
            .unwrap();
        assert_eq!(names(&reused), ["Apple", "Cached", "Mango"]);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(
            store
                .list_sorted("", ContentOrder::default(), &known, &cancel)
                .is_err()
        );
    }
    #[cfg(feature = "network")]
    #[test]
    fn optimization_plan_rejects_a_changed_mod_inventory_before_writing() {
        let (root, store) = setup();
        let folder = store.folder(false).unwrap();
        let original = "original.jar.disabled";
        jar(
            &folder.join(original),
            &[(
                "fabric.mod.json",
                br#"{"id":"example","name":"Example","version":"1"}"#,
            )],
        );
        let snapshot = store.installed_mod_ids().unwrap();
        assert_eq!(snapshot, vec![(original.into(), vec!["example".into()])]);
        store.set_enabled(&[original.into()], true).unwrap();

        let incoming = root.path().join("optimization.jar");
        jar(
            &incoming,
            &[(
                "fabric.mod.json",
                br#"{"id":"optimization","name":"Optimization","version":"2"}"#,
            )],
        );
        let doc = store.instances.load(&store.name).unwrap();
        let rejected = store.apply_change(Incoming {
            sources: &[incoming],
            revision: doc.revision(),
            existing: &[],
            snapshot: Some(&snapshot),
            leaving: &Leaving::default(),
            needs: true,
            brought: &[],
            known: false,
        });
        assert!(
            rejected
                .unwrap_err()
                .contains("mods de la instancia cambiaron")
        );
        assert!(folder.join("original.jar").is_file());
        assert!(!folder.join("optimization.jar").exists());
    }
    #[test]
    fn exporting_mod_list_includes_every_page_disabled_and_unreadable_files() {
        let (root, store) = setup();
        let folder = store.folder(false).unwrap();
        for index in 0..105 {
            jar(&folder.join(format!("mod-{index:03}.jar")), &[("fabric.mod.json", br#"{"id":"example","name":"Example","version":"1.2","authors":["Author"],"contact":{"homepage":"https://example.org/mod"}}"#)]);
        }
        fs::rename(
            folder.join("mod-104.jar"),
            folder.join("mod-104.jar.disabled"),
        )
        .unwrap();
        fs::write(folder.join("unreadable.jar"), b"not a jar").unwrap();
        assert_eq!(store.list_page(0).unwrap().entries.len(), PAGE_SIZE);
        let output = root.path().join("mods.txt");
        assert_eq!(store.export_list(&output).unwrap(), 106);
        let list = fs::read_to_string(&output).unwrap();
        assert_eq!(list.lines().skip(4).count(), 106);
        assert!(list.contains(
            "Example\t1.2\tAuthor\tmod-104.jar.disabled\tDisabled\thttps://example.org/mod"
        ));
        assert!(list.contains("unreadable.jar\tEnabled"));
        assert!(store.export_list(&output).is_err());
        assert_eq!(fs::read_to_string(&output).unwrap(), list);
    }

    #[test]
    fn homepage_metadata_covers_mod_loaders_without_network_lookups() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for (file, metadata, bytes) in [
            (
                "fabric.jar",
                "fabric.mod.json",
                r#"{"id":"a","contact":{"homepage":"https://example.org/fabric"}}"#,
            ),
            (
                "quilt.jar",
                "quilt.mod.json",
                r#"{"quilt_loader":{"id":"a","metadata":{"contact":{"homepage":"https://example.org/quilt"}}}}"#,
            ),
            (
                "forge.jar",
                "META-INF/mods.toml",
                "[[mods]]\nmodId='a'\ndisplayURL='https://example.org/forge'",
            ),
            (
                "neoforge.jar",
                "META-INF/neoforge.mods.toml",
                "[[mods]]\nmodId='a'\ndisplayURL='https://example.org/neoforge'",
            ),
            (
                "legacy.jar",
                "mcmod.info",
                r#"[{"modid":"a","url":"https://example.org/legacy"}]"#,
            ),
        ] {
            jar(&folder.join(file), &[(metadata, bytes.as_bytes())]);
            let entry = store.entry(file).unwrap();
            assert!(entry.warning.is_none(), "{file}: {:?}", entry.warning);
            assert_eq!(
                entry.homepage,
                Some(format!(
                    "https://example.org/{}",
                    file.trim_end_matches(".jar")
                ))
            );
        }
    }

    #[test]
    fn packs_are_isolated_read_metadata_and_toggle_export_without_overwrite() {
        let (root, mods) = setup();
        let packs = ModStore::for_content(
            mods.instances.clone(),
            "test".into(),
            ContentKind::ResourcePack,
        );
        let shaders =
            ModStore::for_content(mods.instances.clone(), "test".into(), ContentKind::Shader);
        let input = root.path().join("pack.zip");
        jar(
            &input,
            &[
                (
                    "pack.mcmeta",
                    br#"{"pack":{"pack_format":34,"description":"Pack description"}}"#,
                ),
                ("pack.png", b"icon"),
            ],
        );
        packs.add(std::slice::from_ref(&input)).unwrap();
        assert!(mods.list_page(0).unwrap().entries.is_empty());
        assert!(shaders.list_page(0).unwrap().entries.is_empty());
        let page = packs.list_page(0).unwrap();
        assert_eq!(page.entries[0].version, "34");
        assert_eq!(page.entries[0].description, "Pack description");
        assert_eq!(packs.icon(&page.entries[0]).unwrap().unwrap(), b"icon");
        packs.set_enabled(&["pack.zip".into()], false).unwrap();
        assert!(!packs.list_page(0).unwrap().entries[0].enabled);
        let output = root.path().join("export.zip");
        packs.export("pack.zip.disabled", &output).unwrap();
        assert_eq!(fs::read(&input).unwrap(), fs::read(&output).unwrap());
        assert!(packs.export("pack.zip.disabled", &output).is_err());
        packs
            .set_enabled(&["pack.zip.disabled".into()], true)
            .unwrap();
        assert_eq!(
            packs.add(std::slice::from_ref(&input)).unwrap().existing,
            ["pack.zip"]
        );
        assert_eq!(mods.add(&[input]).unwrap().refused.len(), 1);
        // A download with the pack in a folder is added ready to use.
        let wrapped = root.path().join("wrapped.zip");
        jar(
            &wrapped,
            &[("Pack/pack.mcmeta", br#"{"pack":{"pack_format":34}}"#)],
        );
        let result = packs.add(&[wrapped]).unwrap();
        assert_eq!(
            (result.added, &*result.unpacked),
            (1, &["wrapped.zip".into()][..])
        );
        let page = packs.list_page(0).unwrap();
        assert!(page.entries.iter().all(|entry| entry.warning.is_none()));
        packs.remove(&["wrapped.zip".into()]).unwrap();
        packs.remove(&["pack.zip".into()]).unwrap();
        assert!(packs.list_page(0).unwrap().entries.is_empty());
    }
    #[test]
    fn packs_for_another_minecraft_are_marked_also_when_the_instance_changes() {
        let (_root, mods) = setup();
        let packs = ModStore::for_content(
            mods.instances.clone(),
            "test".into(),
            ContentKind::ResourcePack,
        );
        let folder = packs.folder(false).unwrap();
        let mut instance = mods.instances.load("test").unwrap().instance;
        let format = match &*instance.version {
            "26.3" => 34,
            _ => 97,
        };
        for (name, format) in [("other.zip", format), ("bare.zip", 0)] {
            let text = match format {
                0 => r#"{"pack":{"description":""}}"#.to_owned(),
                _ => format!(r#"{{"pack":{{"pack_format":{format},"description":""}}}}"#),
            };
            jar(&folder.join(name), &[("pack.mcmeta", text.as_bytes())]);
        }
        let list = |known: &std::collections::HashMap<String, ModEntry>| {
            packs
                .list_sorted("", Default::default(), known, &Default::default())
                .unwrap()
        };
        let entries = list(&Default::default());
        assert!(entries[0].pack_issue.as_ref().unwrap().hidden);
        assert!(!entries[1].pack_issue.as_ref().unwrap().hidden);
        // The same entries, reused without opening the files, in another version.
        let known = entries
            .into_iter()
            .map(|entry| (entry.file_name.clone(), entry))
            .collect();
        instance.version = "25w31a".into();
        let path = mods
            .instances
            .directory("test")
            .unwrap()
            .join("instance.json");
        fs::write(path, serde_json::to_vec(&instance).unwrap()).unwrap();
        assert!(list(&known).iter().all(|entry| entry.pack_issue.is_none()));
    }
    #[test]
    fn fabric_metadata_icons_and_disabled_status_are_read_without_execution() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        jar(&folder.join("example.JAR.DISABLED"),&[("fabric.mod.json",br#"{"id":"sample","name":"Mi mod","version":"1.2","authors":["Uno",{"name":"Dos"}],"icon":"assets/icon.png"}"#),("assets/icon.png",b"icon")]);
        let page = store.list_page(0).unwrap();
        let entry = &page.entries[0];
        assert_eq!(
            (&*entry.name, &*entry.version, &*entry.authors),
            ("Mi mod", "1.2", "Uno, Dos")
        );
        assert!(!entry.enabled);
        assert!(entry.warning.is_none());
        assert_eq!(store.icon(entry).unwrap().unwrap(), b"icon");
        store
            .set_enabled(std::slice::from_ref(&entry.file_name), true)
            .unwrap();
        assert!(folder.join("example.JAR").is_file());
        assert!(store.list_page(0).unwrap().entries[0].enabled);
    }
    #[test]
    fn quilt_neoforge_and_legacy_metadata_use_their_actual_schemas() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        jar(&folder.join("a.jar"),&[("quilt.mod.json",br#"{"quilt_loader":{"id":"quiltmod","version":"2","metadata":{"name":"Quilt mod","contributors":{"Alice":"Author"}}}}"#)]);
        jar(&folder.join("b.jar"),&[("META-INF/neoforge.mods.toml",b"[[mods]]\nmodId = 'sample'\ndisplayName = 'Neo mod'\nversion = '${file.jarVersion}'\nauthors = 'Bob'\n"),("META-INF/MANIFEST.MF",b"Manifest-Version: 1.0\r\nImplementation-Version: 3.4\r\n")]);
        jar(
            &folder.join("c.jar"),
            &[(
                "mcmod.info",
                br#"[{"name":"Legacy","version":"1","authorList":["Charlie"]}]"#,
            )],
        );
        jar(
            &folder.join("d.jar"),
            &[(
                "META-INF/mods.toml",
                b"[[mods]]\ndisplayName = 'Forge mod'\nversion = '4.5'\nauthors = 'Donna'\n",
            )],
        );
        let page = store.list_page(0).unwrap();
        assert_eq!(
            (&*page.entries[0].name, &*page.entries[0].authors),
            ("Quilt mod", "Alice")
        );
        assert_eq!(
            (&*page.entries[1].name, &*page.entries[1].version),
            ("Neo mod", "3.4")
        );
        assert_eq!(&*page.entries[2].authors, "Charlie");
        assert_eq!(
            (&*page.entries[3].name, &*page.entries[3].version),
            ("Forge mod", "4.5")
        );
    }
    #[test]
    fn manifest_attributes_join_wrapped_lines_and_stop_at_the_main_section() {
        let text = "Manifest-Version: 1.0\r\nEmbedded-Dependencies-Mod: META-INF/jarjar/Connector-1.0.0-beta.49+1.20.\r\n 1-mod.jar\r\nimplementation-version: 2.0\r\n\r\nName: other\r\nImplementation-Version: 9\r\n";
        assert_eq!(
            manifest_attribute(text, "Embedded-Dependencies-Mod").as_deref(),
            Some("META-INF/jarjar/Connector-1.0.0-beta.49+1.20.1-mod.jar")
        );
        assert_eq!(
            manifest_attribute(text, "Implementation-Version").as_deref(),
            Some("2.0")
        );
        assert_eq!(manifest_attribute(text, "Name"), None);
        assert_eq!(
            embedded_mod("Embedded-Dependencies-Mod: ../escape.jar\n"),
            None
        );
    }
    #[test]
    fn a_jar_that_only_wraps_its_mod_shows_the_embedded_metadata() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        let inner = folder.join("inner.jar");
        jar(
            &inner,
            &[(
                "META-INF/mods.toml",
                b"[[mods]]\nmodId='connectormod'\ndisplayName='Connector'\nversion='${file.jarVersion}'\nauthors='Su5eD'\n",
            )],
        );
        let inner_bytes = std::fs::read(&inner).unwrap();
        std::fs::remove_file(&inner).unwrap();
        jar(
            &folder.join("Connector-1.0.0-beta.49+1.20.1.jar"),
            &[
                (
                    "META-INF/MANIFEST.MF",
                    b"Manifest-Version: 1.0\r\nEmbedded-Dependencies-Mod: META-INF/jarjar/Connector-1.0.0-beta.49+1.20.\r\n 1-mod.jar\r\nImplementation-Version: 1.0.0-beta.49+1.20.1\r\n",
                ),
                (
                    "META-INF/jarjar/Connector-1.0.0-beta.49+1.20.1-mod.jar",
                    &inner_bytes,
                ),
            ],
        );
        let page = store.list_page(0).unwrap();
        let entry = &page.entries[0];
        assert_eq!(
            (&*entry.name, &*entry.version, &*entry.authors),
            ("Connector", "1.0.0-beta.49+1.20.1", "Su5eD")
        );
    }
    #[test]
    fn a_jar_with_a_repeated_entry_name_still_opens() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("repeated.jar");
        jar(
            &path,
            &[
                ("fabric.mod.json", br#"{"id":"repeated","version":"1"}"#),
                ("assets/a.txt", b"one"),
                ("assets/b.txt", b"two"),
            ],
        );
        // Writers refuse repeated names; rename the second entry in place.
        let mut bytes = std::fs::read(&path).unwrap();
        let mut index = 0;
        while let Some(found) = bytes[index..]
            .windows(12)
            .position(|w| w == b"assets/b.txt")
        {
            bytes[index + found + 7] = b'a';
            index += found + 12;
        }
        std::fs::write(&path, bytes).unwrap();
        let archive = archive(&path).unwrap();
        assert!(archive.has_duplicate_names());
    }
    #[test]
    fn corrupt_and_oversized_metadata_remain_visible_with_a_warning() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        fs::write(folder.join("broken.jar"), b"not a jar").unwrap();
        jar(
            &folder.join("huge.jar"),
            &[("fabric.mod.json", &vec![b' '; TEXT_LIMIT as usize + 1])],
        );
        let page = store.list_page(0).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(&*page.entries[0].name, "broken");
        assert!(page.entries.iter().all(|entry| entry.warning.is_some()));
    }
    #[test]
    fn toggling_preflights_all_collisions_without_moving_other_mods() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for name in ["a.jar", "b.jar", "b.jar.disabled"] {
            jar(&folder.join(name), &[]);
        }
        assert!(
            store
                .set_enabled(&["a.jar".into(), "b.jar".into()], false)
                .is_err()
        );
        assert!(folder.join("a.jar").is_file());
        assert!(!folder.join("a.jar.disabled").exists());
        store
            .set_enabled(&["a.jar".into(), "a.jar".into()], false)
            .unwrap();
        store.set_enabled(&["a.jar.disabled".into()], true).unwrap();
        assert!(folder.join("a.jar").is_file());
    }
    #[test]
    fn importing_and_exporting_preserve_bytes_and_never_overwrite() {
        let (root, store) = setup();
        let source = root.path().join("input.jar");
        jar(&source, &[("anything", b"jar bytes")]);
        store.add(std::slice::from_ref(&source)).unwrap();
        let destination = root.path().join("export.jar");
        store.export("input.jar", &destination).unwrap();
        assert_eq!(fs::read(&source).unwrap(), fs::read(&destination).unwrap());
        let again = store.add(std::slice::from_ref(&source)).unwrap();
        assert_eq!((again.added, again.existing), (0, vec!["input.jar".into()]));
        assert!(store.export("input.jar", &destination).is_err());
        let another = root.path().join("another.jar");
        jar(&another, &[]);
        let broken = root.path().join("bad.jar");
        fs::write(&broken, b"bad").unwrap();
        let text = root.path().join("notes.txt");
        fs::write(&text, b"text").unwrap();
        // What is already there (or cannot be added) does not keep the rest out.
        fs::write(&source, fs::read(&another).unwrap()).unwrap();
        let mixed = store
            .add(&[source, broken, another.clone(), another, text])
            .unwrap();
        assert_eq!(mixed.added, 1);
        assert_eq!(mixed.existing, ["input.jar", "another.jar"]);
        let refused: Vec<_> = mixed.refused.iter().map(|(name, _)| &**name).collect();
        assert_eq!(refused, ["bad.jar", "notes.txt"]);
        let folder = store.folder(false).unwrap();
        assert!(folder.join("another.jar").is_file());
        assert_eq!(
            fs::read(folder.join("input.jar")).unwrap(),
            fs::read(&destination).unwrap()
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        // A disabled copy of the same file counts as already there.
        store.set_enabled(&["another.jar".into()], false).unwrap();
        let again = store.add(&[root.path().join("another.jar")]).unwrap();
        assert_eq!(again.existing, ["another.jar"]);
        assert!(!folder.join("another.jar").exists());
    }
    #[test]
    fn deletion_preflights_paths_and_removes_only_the_selected_regular_files() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for name in ["a.jar", "b.jar", "c.jar.disabled"] {
            jar(&folder.join(name), &[]);
        }
        assert!(store.remove(&["a.jar".into(), "../b.jar".into()]).is_err());
        assert!(folder.join("a.jar").exists());
        store
            .remove(&["a.jar".into(), "a.jar".into(), "c.jar.disabled".into()])
            .unwrap();
        assert!(folder.join("b.jar").is_file());
        assert_eq!(store.list_page(0).unwrap().total, 1);
    }
    #[test]
    fn search_finds_metadata_beyond_the_first_page_and_keeps_paging_bounded() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for i in 0..205 {
            jar(&folder.join(format!("item-{i:03}.jar")), &[]);
        }
        jar(
            &folder.join("z-last.jar.disabled"),
            &[(
                "fabric.mod.json",
                r#"{"id":"last","name":"Café Recipes","version":"42","authors":["Alice"]}"#
                    .as_bytes(),
            )],
        );
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let all = store.search_names("", &cancel).unwrap();
        assert_eq!(all.len(), 206);
        assert_eq!(
            store.list_named_page(&all, 100).unwrap().entries.len(),
            PAGE_SIZE
        );
        assert_eq!(store.list_named_page(&all, 200).unwrap().entries.len(), 6);
        let matches = store.search_names("CAFÉ alice 42", &cancel).unwrap();
        assert_eq!(matches, ["z-last.jar.disabled"]);
        assert!(!store.list_named_page(&matches, 0).unwrap().entries[0].enabled);
        assert!(store.search_names("cafe", &cancel).unwrap().is_empty());
        assert!(
            store
                .list_named_page(&["../outside.jar".into()], 0)
                .is_err()
        );
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(store.search_names("item", &cancel).is_err());
    }
    #[test]
    fn pagination_is_bounded_and_clamps_after_files_are_removed() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for index in 0..101 {
            jar(&folder.join(format!("mod{index:03}.jar")), &[]);
        }
        let page = store.list_page(0).unwrap();
        assert_eq!(page.total, 101);
        assert_eq!(page.entries.len(), 100);
        let page = store.list_page(100).unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.offset, 100);
        store.remove(&[page.entries[0].file_name.clone()]).unwrap();
        assert_eq!(store.list_page(100).unwrap().offset, 0);
    }
    #[test]
    #[cfg(feature = "network")]
    #[ignore = "Requires NOXMERA_CONQUEST_JAR pointing to the verified official Conquest 1.1.1 JAR"]
    fn real_conquest_large_jar_installs_and_can_be_snapshotted_for_global() {
        let path = std::env::var_os("NOXMERA_CONQUEST_JAR")
            .map(PathBuf::from)
            .expect("Set NOXMERA_CONQUEST_JAR");
        let (_root, store) = setup();
        assert_eq!(archive(&path).unwrap().len(), 22_697);
        store.add(std::slice::from_ref(&path)).unwrap();
        let page = store.list_page(0).unwrap();
        assert!(
            page.entries[0].warning.is_none(),
            "{:?}",
            page.entries[0].warning
        );
        let snapshot =
            crate::global::snapshot(&store.instances, "test", &Default::default()).unwrap();
        assert_eq!(snapshot.manifest.mods.len(), 1);
        println!(
            "Conquest 1.1.1: 22,697 entries, metadata readable, local install and Global snapshot correct; Java not launched."
        );
    }
    #[test]
    fn asset_heavy_jars_keep_metadata_readable_without_loading_assets() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        let path = folder.join("large-assets.jar");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"id":"assetheavy","name":"Asset heavy","version":"1"}"#)
            .unwrap();
        for index in 0..52_099 {
            zip.start_file(
                format!("assets/example/{index}.json"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        }
        zip.finish().unwrap();
        assert_eq!(archive(&path).unwrap().len(), 52_100);
        let page = store.list_page(0).unwrap();
        assert_eq!(page.entries[0].name, "Asset heavy");
        assert!(page.entries[0].warning.is_none());
        #[cfg(feature = "network")]
        assert_eq!(
            crate::global::snapshot(&store.instances, "test", &Default::default())
                .unwrap()
                .manifest
                .mods
                .len(),
            1
        );
    }
    #[test]
    fn jar_index_limits_still_reject_excessive_entries_and_directory_bytes() {
        let (root, _) = setup();
        let path = root.path().join("bounds.jar");
        jar(&path, &[("fabric.mod.json", b"{}")]);
        let original = fs::read(&path).unwrap();
        for central in [JAR_CENTRAL_LIMIT + 1, u32::MAX as u64 - 1] {
            let mut bytes = original.clone();
            let end = bytes.len() - 22;
            bytes[end + 12..end + 16].copy_from_slice(&(central as u32).to_le_bytes());
            fs::write(&path, bytes).unwrap();
            assert!(archive(&path).err().unwrap().contains("límites de lectura"));
        }
    }
    #[test]
    #[cfg(feature = "network")]
    fn fabric_multiline_metadata_can_be_shared_and_duplicate_ids_still_block_global() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        jar(
            &folder.join("a.jar"),
            &[(
                "fabric.mod.json",
                b"{\"id\":\"example\",\"version\":\"1\",\"description\":\"first\nsecond\"}",
            )],
        );
        assert!(store.list_page(0).unwrap().entries[0].warning.is_none());
        validate_global_folder(&folder).unwrap();
        jar(
            &folder.join("b.jar"),
            &[("fabric.mod.json", br#"{"id":"example","version":"2"}"#)],
        );
        assert!(
            validate_global_folder(&folder)
                .unwrap_err()
                .contains("duplicate")
        );
    }
    #[test]
    fn embedded_icons_larger_than_128_kib_are_read_but_still_bounded() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        let icon = vec![42; 350408]; // Size of the 3D Skin Layers icon.
        jar(
            &folder.join("skinlayers.jar"),
            &[
                (
                    "fabric.mod.json",
                    br#"{"id":"skinlayers3d","name":"3D Skin Layers","icon":"icon.png"}"#,
                ),
                ("icon.png", &icon),
            ],
        );
        let page = store.list_page(0).unwrap();
        assert_eq!(store.icon(&page.entries[0]).unwrap().unwrap(), icon);
    }
    #[test]
    fn undeclared_root_logos_are_used_without_guessing_from_item_textures() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        for (file, image) in [
            ("a.jar", "pack.png"),
            ("b.jar", "assets/sample/textures/item/stone.png"),
        ] {
            jar(
                &folder.join(file),
                &[
                    (
                        "META-INF/neoforge.mods.toml",
                        b"[[mods]]\nmodId='sample'\ndisplayName='Sample'\nversion='1'\n",
                    ),
                    (image, b"icon"),
                ],
            );
        }
        let page = store.list_page(0).unwrap();
        assert_eq!(page.entries[0].icon_path.as_deref(), Some("pack.png"));
        assert_eq!(store.icon(&page.entries[0]).unwrap().unwrap(), b"icon");
        assert!(page.entries[1].icon_path.is_none());
    }
    #[test]
    fn oversized_icons_are_not_loaded_and_ambiguous_zip_end_is_rejected() {
        let (_root, store) = setup();
        let folder = store.folder(false).unwrap();
        jar(
            &folder.join("icon.jar"),
            &[
                (
                    "fabric.mod.json",
                    br#"{"id":"test","version":"1","icon":"icon.png"}"#,
                ),
                ("icon.png", &vec![0; ICON_LIMIT as usize + 1]),
            ],
        );
        let page = store.list_page(0).unwrap();
        assert!(page.entries[0].warning.is_none());
        assert!(store.icon(&page.entries[0]).is_err());
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(folder.join("icon.jar"))
            .unwrap();
        file.write_all(b"garbage").unwrap();
        assert!(store.list_page(0).unwrap().entries[0].warning.is_some());
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_redirect_mod_operations() {
        use std::os::unix::fs::symlink;
        let (root, store) = setup();
        let folder = store.folder(false).unwrap();
        let external = root.path().join("outside.jar");
        jar(&external, &[]);
        symlink(&external, folder.join("link.jar")).unwrap();
        assert_eq!(store.list_page(0).unwrap().total, 0);
        assert!(store.remove(&["link.jar".into()]).is_err());
        assert_eq!(store.add(&[folder.join("link.jar")]).unwrap().added, 0);
        assert!(external.is_file());
        fs::remove_file(folder.join("link.jar")).unwrap();
        fs::remove_dir(&folder).unwrap();
        symlink(root.path(), &folder).unwrap();
        assert!(store.list_page(0).is_err());
        assert!(store.folder(false).is_err());
    }
    #[test]
    fn downloads_skip_identical_files_and_reject_active_duplicate_ids_atomically() {
        let (root, store) = setup();
        let revision = store.instances.load("test").unwrap().revision().to_vec();
        let first = root.path().join("old.jar");
        jar(
            &first,
            &[("fabric.mod.json", br#"{"id":"example","version":"1"}"#)],
        );
        assert_eq!(
            store
                .add_checked(std::slice::from_ref(&first), &revision, |_| Ok(()))
                .unwrap(),
            1
        );
        assert_eq!(
            store.add_checked(&[first], &revision, |_| Ok(())).unwrap(),
            0
        );
        let new = root.path().join("new.jar");
        jar(
            &new,
            &[("fabric.mod.json", br#"{"id":"example","version":"2"}"#)],
        );
        let other = root.path().join("other.jar");
        jar(
            &other,
            &[("fabric.mod.json", br#"{"id":"other","version":"1"}"#)],
        );
        assert!(
            store
                .add_checked(&[other.clone(), new.clone()], &revision, |_| Ok(()))
                .is_err()
        );
        assert!(!store.folder(false).unwrap().join("other.jar").exists());
        store.set_enabled(&["old.jar".into()], false).unwrap();
        assert_eq!(store.add_checked(&[new], &revision, |_| Ok(())).unwrap(), 1);
        assert!(
            store
                .folder(false)
                .unwrap()
                .join("old.jar.disabled")
                .exists()
        );
    }
    #[test]
    fn downloads_reject_duplicate_incoming_ids_and_changed_instance_revision() {
        let (root, store) = setup();
        let doc = store.instances.load("test").unwrap();
        let revision = doc.revision().to_vec();
        let a = root.path().join("a.jar");
        let b = root.path().join("b.jar");
        for source in [&a, &b] {
            jar(
                source,
                &[("fabric.mod.json", br#"{"id":"same","version":"1"}"#)],
            );
        }
        assert!(
            store
                .add_checked(&[a.clone(), b], &revision, |_| Ok(()))
                .is_err()
        );
        assert_eq!(store.list_page(0).unwrap().total, 0);
        let mut settings = crate::InstanceSettings::from(&doc.instance);
        settings.max_memory = Some(4096);
        store
            .instances
            .save_settings("test", &settings, Some(&revision))
            .unwrap();
        assert!(store.add_checked(&[a], &revision, |_| Ok(())).is_err());
        assert_eq!(store.list_page(0).unwrap().total, 0);
    }

    /// Review A3: manual Add and Enable keep one active JAR per mod ID, like downloads.
    #[test]
    fn manual_add_and_enable_reject_active_duplicate_mod_ids() {
        let (root, store) = setup();
        let first = root.path().join("same-1.jar");
        let second = root.path().join("same-2.jar");
        let other = root.path().join("other.jar");
        jar(
            &first,
            &[("fabric.mod.json", br#"{"id":"same_mod","version":"1"}"#)],
        );
        jar(
            &second,
            &[("fabric.mod.json", br#"{"id":"same_mod","version":"2"}"#)],
        );
        jar(
            &other,
            &[("fabric.mod.json", br#"{"id":"other","version":"1"}"#)],
        );
        store.add(std::slice::from_ref(&first)).unwrap();
        // The other mod of the selection is added all the same.
        let result = store.add(&[second.clone(), other.clone()]).unwrap();
        assert_eq!((result.added, result.refused.len()), (1, 1));
        assert!(result.refused[0].1.contains("same_mod"), "{result:?}");
        assert_eq!(store.list_page(0).unwrap().total, 2);
        // A disabled copy may coexist, but cannot be enabled while the other is active.
        let disabled = root.path().join("same-2.jar.disabled");
        fs::copy(&second, &disabled).unwrap();
        assert_eq!(store.add(&[disabled, other]).unwrap().added, 1);
        assert!(
            store
                .set_enabled(&["same-2.jar.disabled".into()], true)
                .is_err()
        );
        let folder = store.folder(false).unwrap();
        assert!(folder.join("same-2.jar.disabled").is_file());
        assert!(!folder.join("same-2.jar").exists());
        store.set_enabled(&["same-1.jar".into()], false).unwrap();
        store
            .set_enabled(&["same-2.jar.disabled".into()], true)
            .unwrap();
        assert!(
            store
                .set_enabled(&["same-1.jar.disabled".into()], true)
                .is_err()
        );
    }

    fn store_with_loader(loader: &str) -> (tempfile::TempDir, ModStore) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("test".into(), "1.21.1".into());
        instance.loader = Some(loader.into());
        instances.create(&instance).unwrap();
        (root, ModStore::new(instances, "test".into()))
    }

    /// Review A2 in reverse: an active mod that declares the new one incompatible
    /// blocks Add and Enable, as does the new one declaring an active mod incompatible.
    #[test]
    fn add_and_enable_reject_declared_incompatibilities_in_both_directions() {
        let (root, store) = store_with_loader("fabric");
        let fabric = |file: &str, body: &str| {
            let path = root.path().join(file);
            jar(&path, &[("fabric.mod.json", body.as_bytes())]);
            path
        };
        let guard = fabric(
            "guard.jar",
            r#"{"schemaVersion":1,"id":"guard","name":"Guard","version":"1.0","breaks":{"rival":"*","oldlib":"<2"}}"#,
        );
        let rival = fabric(
            "rival.jar",
            r#"{"schemaVersion":1,"id":"rival","name":"Rival","version":"3.0"}"#,
        );
        let old_lib = fabric(
            "oldlib-1.5.jar",
            r#"{"schemaVersion":1,"id":"oldlib","version":"1.5"}"#,
        );
        let new_lib = fabric(
            "oldlib-2.1.jar",
            r#"{"schemaVersion":1,"id":"oldlib","version":"2.1"}"#,
        );
        let picky = fabric(
            "picky.jar",
            r#"{"schemaVersion":1,"id":"picky","name":"Picky","version":"1.0","breaks":{"guard":"*"}}"#,
        );
        store.add(std::slice::from_ref(&guard)).unwrap();
        // Installed → new: Guard refuses Rival.
        let refused = store.add(std::slice::from_ref(&rival)).unwrap().refused;
        assert_eq!(refused[0].1, "Guard declara que no funciona con Rival");
        // Only the versions the installed mod names are refused; new → installed
        // is refused too, and none of them keeps the good one out.
        let result = store
            .add(&[picky, rival.clone(), old_lib, new_lib])
            .unwrap();
        assert_eq!(result.added, 1);
        let names: Vec<_> = result.refused.iter().map(|(name, _)| &**name).collect();
        assert_eq!(names, ["picky.jar", "rival.jar", "oldlib-1.5.jar"]);
        assert_eq!(store.list_page(0).unwrap().total, 2);
        // A disabled copy may be kept, but not enabled while Guard is active.
        let disabled = root.path().join("rival.jar.disabled");
        fs::copy(&rival, &disabled).unwrap();
        store.add(&[disabled]).unwrap();
        assert!(
            store
                .set_enabled(&["rival.jar.disabled".into()], true)
                .is_err()
        );
        let folder = store.folder(false).unwrap();
        assert!(folder.join("rival.jar.disabled").is_file());
        store.set_enabled(&["guard.jar".into()], false).unwrap();
        store
            .set_enabled(&["rival.jar.disabled".into()], true)
            .unwrap();
        // Disabled mods do not count: re-enabling Guard is now what conflicts.
        assert!(
            store
                .set_enabled(&["guard.jar.disabled".into()], true)
                .is_err()
        );
    }

    /// NeoForge `type="incompatible"` with a version range, read from the active mod.
    #[test]
    fn neoforge_incompatibility_declared_by_an_active_mod_blocks_the_new_one() {
        let (root, store) = store_with_loader("neoforge");
        let toml = |id: &str, version: &str, extra: &str| {
            format!(
                "modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\nmodId=\"{id}\"\nversion=\"{version}\"\ndisplayName=\"{id} mod\"\n{extra}"
            )
        };
        let jar_with = |file: &str, text: String| {
            let path = root.path().join(file);
            jar(&path, &[("META-INF/neoforge.mods.toml", text.as_bytes())]);
            path
        };
        let guard = jar_with(
            "guard.jar",
            toml(
                "guard",
                "1.0",
                "[[dependencies.guard]]\nmodId=\"rival\"\ntype=\"incompatible\"\nversionRange=\"(,2.0)\"\n",
            ),
        );
        store.add(&[guard]).unwrap();
        let old = jar_with("rival-1.jar", toml("rival", "1.4", ""));
        // A refused version leaves its mod ID free for the one that works.
        let result = store
            .add(&[old, jar_with("rival-2.jar", toml("rival", "2.0", ""))])
            .unwrap();
        assert_eq!(result.added, 1);
        assert_eq!(
            result.refused[0].1,
            "guard mod declara que no funciona con rival mod"
        );
    }

    /// Without a mod loader (or for packs) nothing is judged from metadata.
    #[test]
    fn instances_without_a_loader_do_not_judge_incompatibilities() {
        let (root, store) = setup();
        let guard = root.path().join("guard.jar");
        let rival = root.path().join("rival.jar");
        jar(
            &guard,
            &[(
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"guard","version":"1","breaks":{"rival":"*"}}"#,
            )],
        );
        jar(
            &rival,
            &[(
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"rival","version":"1"}"#,
            )],
        );
        assert_eq!(store.add(&[guard, rival]).unwrap().added, 2);
    }
}
