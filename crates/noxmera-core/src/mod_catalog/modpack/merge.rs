//! Review a combination in an isolated library, then commit with a recoverable file journal.
mod conflicts;
mod metadata;
mod ranges;
mod solver;
#[cfg(test)]
mod tests;
mod transaction;
pub mod update;
pub use conflicts::{Conflict, Fix, Found, Party, Replacement, VersionSearch};
pub use solver::Issue;
pub(crate) use update::INVENTORY;

use super::super::DownloadControl;
use crate::{Instance, InstanceStore, mods, storage::safe_relative};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Never publishes an intermediate pack or applies personal Sync in the real library.
pub struct Workspace {
    directory: tempfile::TempDir,
    pub store: InstanceStore,
    target: String,
}
impl Workspace {
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn new(store: &InstanceStore, target: String) -> Result<Self, String> {
        let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
        store.load(&target).map_err(|e| e.to_string())?;
        let root = store.paths().instances();
        fs::create_dir_all(&root).map_err(err)?;
        let directory = tempfile::Builder::new()
            .prefix(".noxmera-pack-review-")
            .tempdir_in(root.parent().ok_or("Directorio de instancias inválido")?)
            .map_err(err)?;
        let mut folders = store.paths().folders().clone();
        folders.instances = directory.path().join("instances");
        folders.mods =
            crate::launcher_settings::Folders::resolve(store.paths().root(), &folders.mods);
        folders.downloads = store.paths().downloads();
        folders.icons = store.paths().icons();
        folders.java = store.paths().java();
        folders.skins = store.paths().skins();
        Ok(Self {
            store: InstanceStore::new(
                crate::LauncherPaths::new(directory.path()).with_folders(folders),
            ),
            directory,
            target,
        })
    }

    pub fn review(
        self,
        store: &InstanceStore,
        incoming: &Instance,
        java_major: u32,
        control: &DownloadControl,
    ) -> Result<Plan, String> {
        control.check()?;
        let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
        let base = store.load(&self.target).map_err(|e| e.to_string())?;
        if base.instance.version != incoming.version || base.instance.loader != incoming.loader {
            return Err(format!(
                "El modpack requiere Minecraft {} / {}; el destino usa {} / {}",
                incoming.version,
                incoming.loader.as_deref().unwrap_or("vanilla"),
                base.instance.version,
                base.instance.loader.as_deref().unwrap_or("vanilla")
            ));
        }
        let root = store.directory(&self.target).map_err(|e| e.to_string())?;
        let source = self
            .store
            .directory(&incoming.name)
            .map_err(|e| e.to_string())?;
        let existing = scan(&root, control)?;
        let imported = scan(&source, control)?;
        let loader = incoming.loader.as_deref().unwrap_or("");
        const OVERRIDES: &str = "config/fabric_loader_dependencies.json";
        let override_root = if existing.contains_key(OVERRIDES) {
            Some(&root)
        } else if imported.contains_key(OVERRIDES) {
            Some(&source)
        } else {
            None
        };
        let overrides = override_root
            .map(|root| metadata::overrides(&root.join(OVERRIDES)))
            .transpose()?;
        let mut budget = metadata::Budget::default();
        let mut metadata_bytes = 0usize;
        let mut candidates: Vec<solver::Candidate> = vec![];
        // A JAR whose metadata cannot be validated still takes part: it is kept or added
        // as it is, and only the dependency check skips it.
        let mut read = |directory: &Path,
                        name: &str,
                        pack: bool,
                        candidates: &mut Vec<solver::Candidate>|
         -> Result<Option<usize>, String> {
            let Ok(mut declared) =
                metadata::read_bounded(&directory.join(name), loader, &mut budget, control)
            else {
                control.check()?;
                return Ok(None);
            };
            if let Some(overrides) = &overrides {
                metadata::apply_overrides(&mut declared, overrides)?;
            }
            metadata_bytes += declared.iter().map(metadata::Mod::weight).sum::<usize>();
            if metadata_bytes > 8 * 1024 * 1024 {
                return Err("La resolución supera el límite de metadatos de 8 MiB".into());
            }
            candidates.push(solver::Candidate {
                path: name.to_owned(),
                pack,
                mods: declared,
            });
            Ok(Some(candidates.len() - 1))
        };
        let mut mine = vec![];
        for (name, fingerprint) in existing.iter().filter(|(name, _)| is_jar(name)) {
            let disabled = name.ends_with(".disabled");
            // Disabled JARs never load: they are read only to recognize the same mod.
            let candidate = read(&root, name, false, &mut candidates)?;
            let ids = candidate.map_or_else(Vec::new, |i| candidates[i].ids());
            if disabled && let Some(index) = candidate {
                candidates[index].mods.clear();
            }
            mine.push(Local {
                path: name.clone(),
                hash: fingerprint.clone(),
                disabled,
                candidate: candidate.filter(|_| !disabled),
                ids,
            });
        }
        let mut items = vec![];
        let mut incoming_jars = vec![];
        for (name, fingerprint) in imported.iter().filter(|(name, _)| is_jar(name)) {
            if name.ends_with(".disabled") {
                continue;
            }
            let display = mods::jar_display(&source.join(name));
            let disabled_copy = format!("{name}.disabled");
            if let Some(local) = mine
                .iter()
                .find(|local| &local.hash == fingerprint || local.path == disabled_copy)
            {
                items.push(ModItem::new(
                    display,
                    jar_side(&source, name, ""),
                    ModStatus::Installed {
                        disabled: local.disabled,
                    },
                ));
                continue;
            }
            let candidate = read(&source, name, true, &mut candidates)?;
            incoming_jars.push((name.clone(), display, candidate));
        }
        let solution = solver::solve_with_overrides(
            &candidates,
            &base.instance,
            incoming,
            java_major,
            overrides.as_ref(),
        )
        .ok();
        for (name, display, candidate) in incoming_jars {
            let ids = candidate.map_or_else(Vec::new, |i| candidates[i].ids());
            let version = candidate
                .and_then(|i| candidates[i].version())
                .unwrap_or_else(|| display.version.clone());
            let same: Vec<&Local> = mine
                .iter()
                .filter(|local| local.path == name || local.ids.iter().any(|id| ids.contains(id)))
                .collect();
            let enabled: Vec<&Local> = same.iter().copied().filter(|l| !l.disabled).collect();
            let mut pack = jar_side(&source, &name, &version);
            pack.candidate = candidate;
            let status = if same.is_empty() {
                // Not chosen by a solution that exists: another pack file provides it.
                if solution
                    .as_ref()
                    .is_some_and(|s| candidate.is_some_and(|i| !s.selected.contains(&i)))
                {
                    continue;
                }
                ModStatus::New
            } else if enabled.is_empty() {
                ModStatus::Installed { disabled: true }
            } else {
                let sides: Vec<JarSide> = enabled
                    .iter()
                    .map(|local| {
                        let mut side = jar_side(
                            &root,
                            &local.path,
                            &local
                                .candidate
                                .and_then(|i| candidates[i].version())
                                .unwrap_or_else(|| {
                                    mods::jar_display(&root.join(&local.path)).version
                                }),
                        );
                        side.candidate = local.candidate;
                        side
                    })
                    .collect();
                if !version.is_empty() && sides.iter().all(|side| side.version == version) {
                    ModStatus::Installed { disabled: false }
                } else {
                    let use_pack = solution
                        .as_ref()
                        .is_some_and(|s| candidate.is_some_and(|i| s.selected.contains(&i)));
                    ModStatus::Choice {
                        mine: sides,
                        use_pack,
                    }
                }
            };
            let mut item = ModItem::new(display, pack, status);
            item.unchecked = candidate.is_none();
            if item.icon.is_none()
                && let ModStatus::Choice { mine, .. } = &item.status
                && let Some(first) = mine.first()
            {
                let display = mods::jar_display(&first.jar);
                item.icon = display.icon_path.map(|icon| (first.jar.clone(), icon));
            }
            items.push(item);
        }
        items.sort_by(|a, b| {
            a.status
                .order()
                .cmp(&b.status.order())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let mut errors = vec![];
        let mut file_changes = BTreeMap::new();
        let mut added_files = vec![];
        let mut kept_files = vec![];
        // Configuration: a file the instance already has stays as it is (its mod writes and
        // migrates it); a file only the pack has is added. Personal data never comes.
        for (name, hash) in &imported {
            if name.starts_with("mods/")
                || !shareable(name)
                || name.split('/').any(|part| part.starts_with('.'))
            {
                continue;
            }
            match existing.get(name) {
                Some(old) if old == hash => {}
                Some(_) => kept_files.push(name.clone()),
                None => {
                    if existing
                        .keys()
                        .any(|old| old.to_lowercase() == name.to_lowercase())
                    {
                        errors.push(format!("Ruta equivalente con distintas mayúsculas: {name}"));
                    } else {
                        file_changes.insert(name.clone(), Some(name.clone()));
                        added_files.push(name.clone());
                    }
                }
            }
        }
        for item in &items {
            if existing
                .keys()
                .any(|old| old != &item.pack.path && old.eq_ignore_ascii_case(&item.pack.path))
            {
                errors.push(format!(
                    "Rutas de mods equivalentes con distintas mayúsculas: {}",
                    item.pack.path
                ));
            }
        }
        let mut updated = base.instance.clone();
        // Never overwrite the primary pack identity or the user's instance settings.
        let receipt = serde_json::json!({"schema":1,"provider":incoming.modpack_provider,
            "project":incoming.modpack_id,"release":incoming.modpack_version});
        let receipts = updated
            .extra
            .entry("noxmeraMergedPacks".into())
            .or_insert_with(|| serde_json::json!([]));
        let receipts = receipts
            .as_array_mut()
            .ok_or("Registro de packs combinados inválido")?;
        if receipts.len() >= 256 {
            return Err("Demasiados modpacks combinados en esta instancia".into());
        }
        if !receipts.contains(&receipt) {
            receipts.push(receipt);
        }
        let source_dir = source.clone();
        let mut plan = Plan {
            workspace: self,
            target: base.instance.name.clone(),
            source,
            existing,
            imported,
            revision: base.revision().to_vec(),
            instance: updated,
            changes: BTreeMap::new(),
            details: vec![],
            errors,
            review: Some(Review {
                mods: items,
                added_files,
                kept_files,
                loader: None,
                issue: None,
                candidates,
                locals: mine.into_iter().filter_map(|l| l.candidate).collect(),
                base: base.instance,
                incoming: incoming.clone(),
                java: java_major,
                overrides,
                file_changes,
                conflicts: vec![],
                fixes: vec![],
                replacements: vec![],
                names: BTreeMap::new(),
                disabled: BTreeSet::new(),
                loader_override: None,
                root: root.clone(),
                source: source_dir,
            }),
        };
        plan.refresh();
        let (final_count, final_bytes) = {
            let files = plan.final_files();
            let mut bytes = 0u64;
            for (path, from_pack) in &files {
                let directory = if *from_pack { &plan.source } else { &root };
                bytes = bytes
                    .checked_add(fs::metadata(directory.join(path)).map_err(err)?.len())
                    .ok_or("Tamaño final inválido")?;
            }
            (files.len(), bytes)
        };
        if final_count > MAX_FILES {
            plan.errors
                .push("Demasiados archivos en el resultado combinado".into());
        }
        if final_bytes > MAX_BYTES {
            plan.errors
                .push("El resultado combinado supera 16 GiB".into());
        }
        Ok(plan)
    }
}

struct Local {
    path: String,
    hash: String,
    disabled: bool,
    candidate: Option<usize>,
    ids: Vec<String>,
}
fn jar_side(root: &Path, path: &str, version: &str) -> JarSide {
    JarSide {
        path: path.to_owned(),
        version: version.to_owned(),
        jar: root.join(path),
        candidate: None,
    }
}

/// One JAR of a mod in the review: where it is and which version it declares.
#[derive(Clone, Debug)]
pub struct JarSide {
    pub path: String,
    pub version: String,
    /// The file on disk, to read its icon.
    pub jar: PathBuf,
    candidate: Option<usize>,
}
impl JarSide {
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}
#[derive(Clone, Debug)]
pub enum ModStatus {
    /// Only the pack has it: it is added.
    New,
    /// The instance has the same mod and version (or keeps it disabled): nothing changes.
    Installed { disabled: bool },
    /// The same mod in another version: the user keeps theirs or takes the pack's.
    Choice { mine: Vec<JarSide>, use_pack: bool },
}
impl ModStatus {
    fn order(&self) -> u8 {
        match self {
            Self::Choice { .. } => 0,
            Self::New => 1,
            Self::Installed { .. } => 2,
        }
    }
}
#[derive(Clone, Debug)]
pub struct ModItem {
    pub name: String,
    /// The pack's JAR.
    pub pack: JarSide,
    /// The JAR and entry that hold the mod's icon.
    pub icon: Option<(PathBuf, String)>,
    pub server_only: bool,
    /// Its metadata could not be read, so the dependency check skips it.
    pub unchecked: bool,
    /// A new mod the user chose not to add.
    pub skip: bool,
    /// A version downloaded from Modrinth stands in for it.
    pub replaced: bool,
    pub status: ModStatus,
}
impl ModItem {
    fn new(display: mods::JarDisplay, mut pack: JarSide, status: ModStatus) -> Self {
        if pack.version.is_empty() {
            pack.version = display.version;
        }
        Self {
            name: display.name,
            icon: display.icon_path.map(|icon| (pack.jar.clone(), icon)),
            pack,
            server_only: display.server_only,
            unchecked: false,
            skip: false,
            replaced: false,
            status,
        }
    }
}

/// The reviewed combination: what the user sees and the choices they make.
pub struct Review {
    pub mods: Vec<ModItem>,
    /// Pack files the instance did not have.
    pub added_files: Vec<String>,
    /// Files both have with other content: the instance keeps its own.
    pub kept_files: Vec<String>,
    /// Loader version before and after, when it changes.
    pub loader: Option<(String, String)>,
    /// Why the result may not load, if the dependency check finds a problem. It does not
    /// stop the combination.
    pub issue: Option<solver::Issue>,
    candidates: Vec<solver::Candidate>,
    /// Enabled local JARs with readable metadata.
    locals: Vec<usize>,
    base: Instance,
    incoming: Instance,
    java: u32,
    overrides: Option<serde_json::Value>,
    file_changes: BTreeMap<String, Option<String>>,
    /// Every reason the result may not load (empty when it loads), with its fixes.
    pub conflicts: Vec<Conflict>,
    pub fixes: Vec<Vec<Fix>>,
    /// Versions downloaded from Modrinth to remove a conflict.
    pub replacements: Vec<Replacement>,
    /// Display names of JARs involved in conflicts or downloaded.
    names: BTreeMap<usize, String>,
    /// Instance mods (candidates) this combination turns off.
    disabled: BTreeSet<usize>,
    /// A loader version a search found, used instead of the instance's.
    pub loader_override: Option<String>,
    root: PathBuf,
    source: PathBuf,
}
impl Review {
    pub fn count(&self, matches: impl Fn(&ModStatus) -> bool) -> usize {
        self.mods
            .iter()
            .filter(|item| matches(&item.status))
            .count()
    }
}

pub struct Plan {
    workspace: Workspace,
    pub target: String,
    source: PathBuf,
    existing: BTreeMap<String, String>,
    imported: BTreeMap<String, String>,
    revision: Vec<u8>,
    instance: Instance,
    changes: BTreeMap<String, Option<String>>,
    pub details: Vec<String>,
    pub errors: Vec<String>,
    /// Only for combining a pack with an instance.
    pub review: Option<Review>,
}
impl Plan {
    pub fn change_count(&self) -> usize {
        self.changes.len()
    }
    /// Keep the instance's JAR (`false`) or take the pack's (`true`) for a mod in both.
    pub fn choose(&mut self, index: usize, pack: bool) {
        if let Some(ModStatus::Choice { use_pack, .. }) = self
            .review
            .as_mut()
            .and_then(|review| review.mods.get_mut(index))
            .map(|item| &mut item.status)
        {
            *use_pack = pack;
            self.refresh();
        }
    }
    /// Leave a new mod of the pack out (`true`) or add it again.
    pub fn skip(&mut self, index: usize, skip: bool) {
        if let Some(item) = self
            .review
            .as_mut()
            .and_then(|review| review.mods.get_mut(index))
            .filter(|item| matches!(item.status, ModStatus::New))
        {
            item.skip = skip;
            self.refresh();
        }
    }
    pub fn choose_all(&mut self, pack: bool) {
        let Some(review) = &mut self.review else {
            return;
        };
        for item in &mut review.mods {
            if let ModStatus::Choice { use_pack, .. } = &mut item.status {
                *use_pack = pack;
            }
        }
        self.refresh();
    }
    /// Rebuilds the file changes from the choices and checks the dependencies of the
    /// result. Cheap: every file is fixed, so the check does not search. When the result
    /// does not load, every conflict gets the fixes that were checked to remove it.
    fn refresh(&mut self) {
        let Some(review) = &mut self.review else {
            return;
        };
        let (selected, changes) = review.assemble();
        let (issue, loader_version, conflicts) = review.check(&selected);
        review.issue = issue;
        review.conflicts = conflicts;
        review.fixes = review.checked_fixes();
        review.name_parties();
        for index in 0..review.mods.len() {
            let replaced = review.mods[index]
                .pack
                .candidate
                .is_some_and(|candidate| review.replaced(candidate));
            review.mods[index].replaced = replaced;
        }
        review.loader = (loader_version != review.base.loader_version).then(|| {
            (
                review.base.loader_version.clone().unwrap_or_default(),
                loader_version.clone().unwrap_or_default(),
            )
        });
        self.instance.loader_version = loader_version;
        self.changes = changes;
    }
    /// Every file of the result and whether it comes from the pack.
    fn final_files(&self) -> BTreeMap<&String, bool> {
        let mut files: BTreeMap<&String, bool> =
            self.existing.keys().map(|path| (path, false)).collect();
        for (path, source) in &self.changes {
            if source.is_some() {
                files.insert(path, true);
            } else {
                files.remove(path);
            }
        }
        files
    }
    /// Caller must hold a GameLauncher modification reservation until this returns.
    pub fn apply(
        mut self,
        store: &InstanceStore,
        control: &DownloadControl,
    ) -> Result<Instance, String> {
        if !self.errors.is_empty() {
            return Err(self.errors.join("\n"));
        }
        let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
        let root = store.directory(&self.target).map_err(|e| e.to_string())?;
        if store
            .load(&self.target)
            .map_err(|e| e.to_string())?
            .revision()
            != self.revision
            || self.snapshot(&root, control)? != self.existing
            || self.snapshot(&self.source, control)? != self.imported
        {
            return Err("La instancia o los archivos cambiaron durante la revisión. Prepara la combinación de nuevo".into());
        }
        // Instance mods turned off go in as `.jar.disabled` copies, staged like pack files.
        let staged: Vec<String> = self
            .changes
            .iter()
            .filter(|(path, source)| {
                source.is_some()
                    && path.ends_with(".jar.disabled")
                    && !self.imported.contains_key(*path)
            })
            .map(|(path, _)| path.clone())
            .collect();
        for path in staged {
            let from = safe_relative(&root, path.trim_end_matches(".disabled"))?;
            let to = safe_relative(&self.source, &path)?;
            fs::create_dir_all(to.parent().ok_or("Destino inválido")?).map_err(err)?;
            fs::copy(&from, &to).map_err(err)?;
            let fingerprint = hash(&to, control)?;
            self.imported.insert(path, fingerprint);
        }
        transaction::apply(&self, store, &root, control)?;
        // Owns the staging directory until all source files have been committed.
        drop(self.workspace.directory);
        Ok(self.instance)
    }

    fn snapshot(
        &self,
        root: &Path,
        control: &DownloadControl,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut snapshot = scan(root, control)?;
        if self.changes.contains_key(update::INVENTORY) {
            update::fingerprint_inventory(root, &mut snapshot, control)?;
        }
        Ok(snapshot)
    }
}

pub(crate) fn recover_locked(store: &InstanceStore) -> Result<(), String> {
    transaction::recover(store)
}

fn is_jar(path: &str) -> bool {
    path.starts_with("mods/")
        && !path[5..].contains('/')
        && (path.ends_with(".jar") || path.ends_with(".jar.disabled"))
}
fn shareable(path: &str) -> bool {
    // Pack configuration/scripts and assets only; no worlds, accounts, caches or executables.
    matches!(
        path.split('/').next().unwrap_or(""),
        "config"
            | "defaultconfigs"
            | "kubejs"
            | "scripts"
            | "resourcepacks"
            | "shaderpacks"
            | "datapacks"
            | "patchouli_books"
            | "fancymenu"
            | "custompanoramas"
            | "paxi"
            | "openloader"
    ) && !path
        .split('/')
        .any(|p| p.starts_with(".noxmera") || p.ends_with(".lock"))
        && !matches!(
            path.rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "exe" | "dll" | "bat" | "cmd" | "ps1" | "lnk"
        )
}
fn scan(root: &Path, control: &DownloadControl) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    let mut aliases = BTreeSet::new();
    let mut total = 0;
    fn walk(
        root: &Path,
        relative: &str,
        files: &mut BTreeMap<String, String>,
        aliases: &mut BTreeSet<String>,
        total: &mut u64,
        control: &DownloadControl,
    ) -> Result<(), String> {
        for entry in fs::read_dir(root.join(relative)).map_err(err)? {
            control.check()?;
            let entry = entry.map_err(err)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "Ruta no UTF-8 en el modpack")?;
            crate::storage::validate_portable_name(&name)?;
            let name = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            // Only visit directories whose contents participate in the combination.
            let first = name.split('/').next().unwrap_or("");
            if first != "mods" && !shareable(&name) {
                continue;
            }
            if aliases.len() >= MAX_FILES || name.len() > 1024 || name.split('/').count() > 32 {
                return Err("Demasiados archivos o profundidad en el modpack".into());
            }
            if !aliases.insert(name.to_lowercase()) {
                return Err(format!("Rutas equivalentes: {name}"));
            }
            let path = safe_relative(root, &name)?;
            let meta = fs::symlink_metadata(&path).map_err(err)?;
            if meta.is_dir() {
                walk(root, &name, files, aliases, total, control)?;
            } else if meta.is_file() {
                *total = total
                    .checked_add(meta.len())
                    .ok_or("Tamaño de modpack inválido")?;
                if *total > MAX_BYTES {
                    return Err("La combinación supera 16 GiB".into());
                }
                files.insert(name, hash(&path, control)?);
            } else {
                return Err("Archivo especial en el modpack".into());
            }
        }
        Ok(())
    }
    walk(root, "", &mut files, &mut aliases, &mut total, control)?;
    Ok(files)
}
fn hash(path: &Path, control: &DownloadControl) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(err)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 32 * 1024];
    let mut total = 0;
    loop {
        control.check()?;
        let n = file.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_BYTES {
            return Err("Archivo demasiado grande".into());
        }
        digest.update(&buffer[..n]);
    }
    Ok(hex::encode(digest.finalize()))
}
fn err(e: std::io::Error) -> String {
    e.to_string()
}
