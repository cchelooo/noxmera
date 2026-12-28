//! Changes to the mods of an instance that can be undone, from Optimize instance and
//! from the catalog: mods added, replaced by another version or disabled. Replaced
//! JARs wait in a private folder of the instance, with a record written before
//! anything moves, so an interrupted change is undone the same way. Nothing is
//! deleted: what leaves goes to the trash.
use super::{
    ExistingFile, InstalledModIds, ModSet, ModStore, file_in_use, file_sha1, ids_in, is_enabled,
    mod_ids_in_folder, publish,
    removal::Origin,
    review::{self, JarReader, Problem},
    same_bytes, stage,
};
use crate::storage::safe_relative;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Named after its first use; renaming it would lose the changes already saved there.
pub(crate) const FOLDER: &str = ".noxmera-optimization";
const RECORD: &str = "change.json";
const SCHEMA: u32 = 1;
const LIMIT: u64 = 256 * 1024;
/// Older changes can no longer be undone; their JARs go to the trash.
const KEEP: usize = 10;
const CHANGED: &str = "Los mods de la instancia cambiaron. Revisa los cambios de nuevo.";

/// Active files a plan takes out of the way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaving {
    /// Replaced by another version of the same mod. It can be a disabled file.
    pub replaced: Vec<String>,
    /// Alternatives that cannot run beside a new mod: kept, disabled.
    pub disabled: Vec<String>,
}
impl Leaving {
    pub fn is_empty(&self) -> bool {
        self.replaced.is_empty() && self.disabled.is_empty()
    }
    pub(crate) fn files(&self) -> Vec<String> {
        self.replaced
            .iter()
            .chain(&self.disabled)
            .cloned()
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AddedFile {
    pub name: String,
    pub sha1: String,
}
#[derive(Serialize, Deserialize)]
struct Record {
    schema: u32,
    added: Vec<AddedFile>,
    replaced: Vec<String>,
    disabled: Vec<String>,
    /// Conflicts there were before it: undoing brings them back.
    #[serde(default)]
    conflicts: Vec<String>,
    /// Some mod was there twice before it: undoing brings that back too.
    #[serde(default)]
    repeated: bool,
}
fn conflict_key(problem: &Problem) -> String {
    format!("{} | {problem}", problem.file)
}
impl Record {
    /// The conflict was there before the change. Taking away what the change brought
    /// leaves a mod without it, as it was.
    fn had(&self, problem: &Problem) -> bool {
        let mut before = problem.clone();
        if let review::Trouble::Without { id, .. } = &problem.trouble {
            before.trouble = review::Trouble::Missing { id: id.clone() };
        }
        [problem, &before]
            .iter()
            .any(|problem| self.conflicts.contains(&conflict_key(problem)))
    }
}

/// The newest change that can be undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModChange {
    pub id: u32,
    pub added: Vec<String>,
    pub replaced: Vec<String>,
    pub disabled: Vec<String>,
}

pub(crate) struct Incoming<'a> {
    pub sources: &'a [PathBuf],
    pub revision: &'a [u8],
    pub existing: &'a [ExistingFile],
    pub snapshot: Option<&'a InstalledModIds>,
    pub leaving: &'a Leaving,
    /// Whether what the new mods require is checked: not when the player chose to
    /// install them without their dependencies.
    pub needs: bool,
    /// New files that nobody picked: another mod needs them.
    pub brought: &'a [String],
    /// The mods there will be already loaded together: nothing to judge.
    pub known: bool,
}

/// Another copy of a downloaded mod that is already in the instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SameMod {
    pub file_name: String,
    pub version: String,
    pub enabled: bool,
    /// How the downloaded version compares with it, when both can be read.
    pub order: Option<std::cmp::Ordering>,
}
/// What a downloaded change would really do, read from the JARs themselves.
#[derive(Debug, Default)]
pub(crate) struct Reviewed {
    /// Copies the plan did not announce, with the position of their new version.
    pub same: Vec<(usize, SameMod)>,
    pub problems: Vec<Problem>,
    /// Problems of the instance that the change neither causes nor solves.
    pub already: Vec<Problem>,
}

/// Change folders of the instance, oldest first.
fn history(root: &Path) -> Result<Vec<(u32, PathBuf)>, String> {
    let base = safe_relative(root, FOLDER)?;
    let entries = match fs::read_dir(&base) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.to_string()),
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
        {
            found.push((id, entry.path()));
        }
    }
    found.sort();
    Ok(found)
}

fn read_record(folder: &Path) -> Result<Record, String> {
    let invalid = || "No se puede leer el cambio anterior de los mods".to_owned();
    let bytes =
        crate::instance_files::read(&safe_relative(folder, RECORD)?, LIMIT)?.ok_or_else(invalid)?;
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let names = record
        .added
        .iter()
        .map(|file| &file.name)
        .chain(&record.replaced)
        .chain(&record.disabled);
    for name in names {
        crate::storage::validate_name(name)?;
        if !crate::content::ContentKind::Mod.accepts(name) {
            return Err(invalid());
        }
    }
    (record.schema == SCHEMA && record.disabled.iter().all(|name| is_enabled(name)))
        .then_some(record)
        .ok_or_else(invalid)
}

fn disabled_name(name: &str) -> String {
    format!("{name}.disabled")
}
/// The name the same file has once the player turns it on or off.
fn switched_name(name: &str) -> String {
    match name.len().checked_sub(".disabled".len()) {
        Some(end) if !is_enabled(name) => name[..end].to_owned(),
        _ => disabled_name(name),
    }
}

impl ModStore {
    pub(super) fn instance_root(&self) -> Result<PathBuf, String> {
        self.instances
            .directory(&self.name)
            .map_err(|e| e.to_string())
    }

    /// The newest change that can be undone, if any.
    pub fn last_change(&self) -> Result<Option<ModChange>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let Some((id, folder)) = history(&self.instance_root()?)?.pop() else {
            return Ok(None);
        };
        let record = read_record(&folder)?;
        Ok(Some(ModChange {
            id,
            added: record.added.into_iter().map(|file| file.name).collect(),
            replaced: record.replaced,
            disabled: record.disabled,
        }))
    }

    /// A reader for a series of [`ModStore::review_change`]; `None` without a mod loader.
    pub(crate) fn jar_reader(&self) -> Result<Option<JarReader>, String> {
        Ok(self.review_flavor()?.map(JarReader::new))
    }

    /// What adding `sources` (downloaded files with their final names) in place of
    /// `leaving` would do. Read-only.
    pub(crate) fn review_change(
        &self,
        sources: &[PathBuf],
        leaving: &[String],
        needs: bool,
        reader: Option<&mut JarReader>,
    ) -> Result<Reviewed, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let folder = self.directory()?;
        let flavor = self.review_flavor()?;
        let installed = mod_ids_in_folder(&folder, false)?;
        let mut result = Reviewed::default();
        let mut leaving = leaving.to_vec();
        let mut incoming = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let (name, target) = self.check_source(&folder, source)?;
            // The same name with other contents is another version when the IDs say so.
            if target.exists()
                && !leaving.iter().any(|file| file == name)
                && same_bytes(source, &target)?
            {
                continue;
            }
            let ids = ids_in(&mut super::archive(source)?)?;
            let shares = |others: &[String]| others.iter().any(|id| ids.contains(id));
            // Disabled copies stay as they are when there is an active one, or when
            // the plan already says which one this file replaces.
            let announced = installed
                .iter()
                .any(|(file, others)| leaving.contains(file) && shares(others));
            let copies: Vec<_> = installed
                .iter()
                .filter(|(file, others)| !leaving.contains(file) && shares(others))
                .map(|(file, _)| file)
                .collect();
            let active = copies.iter().any(|file| is_enabled(file));
            for file in copies {
                if is_enabled(file) != active || (!active && announced) {
                    continue;
                }
                let version = |path: &Path| {
                    flavor.and_then(|flavor| review::declared_version(path, flavor, &ids))
                };
                let (new, old) = (version(source), version(&folder.join(file)));
                result.same.push((
                    index,
                    SameMod {
                        file_name: file.clone(),
                        enabled: active,
                        order: new
                            .zip(old.clone())
                            .and_then(|(new, old)| review::compare_versions(&new, &old)),
                        version: old.unwrap_or_default(),
                    },
                ));
                leaving.push(file.clone());
            }
            if is_enabled(name) {
                incoming.push((name.to_owned(), source.clone()));
            }
        }
        if let Some(reader) = reader {
            let judged = review::problems(&folder, &leaving, &incoming, needs, reader);
            (result.problems, result.already) = (judged.new, judged.already);
        }
        Ok(result)
    }

    /// The mods to turn off so that `files` are off, and with them every mod that would
    /// not load without them. With `all`, also those that do not load today.
    pub fn to_disable(&self, files: &[String], all: bool) -> Result<Vec<String>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let folder = self.directory()?;
        let mut off = files.to_vec();
        if let Some(mut reader) = self.review_flavor()?.map(JarReader::new) {
            for problem in falling(&folder, files, all, &mut reader) {
                if !off.contains(&problem.file) {
                    off.push(problem.file);
                }
            }
        }
        Ok(off)
    }
    /// The mods of the instance that the player has turned off.
    pub(crate) fn turned_off(&self) -> Result<Vec<review::TurnedOff>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let reader = self.review_flavor()?.map(JarReader::new);
        let folder = self.directory()?;
        Ok(reader.map_or_else(Vec::new, |mut reader| {
            review::turned_off(&folder, &mut reader)
        }))
    }
    /// Turns mods off, all or none, in a way that can be undone.
    pub fn disable_change(&self, files: Vec<String>) -> Result<usize, String> {
        let document = self.instances.load(&self.name).map_err(|e| e.to_string())?;
        let count = files.len();
        self.apply_change(Incoming {
            sources: &[],
            revision: document.revision(),
            existing: &[],
            snapshot: None,
            leaving: &Leaving {
                replaced: vec![],
                disabled: files,
            },
            needs: false,
            brought: &[],
            known: false,
        })?;
        Ok(count)
    }

    /// Turns mods on, all or none, in a way that can be undone: each one is saved again
    /// with its other name.
    pub fn enable_change(&self, files: Vec<String>) -> Result<usize, String> {
        let document = self.instances.load(&self.name).map_err(|e| e.to_string())?;
        let copies = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut sources = vec![];
        for file in &files {
            let target = safe_relative(copies.path(), &switched_name(file))?;
            self.export(file, &target)?;
            sources.push(target);
        }
        let count = files.len();
        self.apply_change(Incoming {
            sources: &sources,
            revision: document.revision(),
            existing: &[],
            snapshot: None,
            leaving: &Leaving {
                replaced: files,
                disabled: vec![],
            },
            needs: false,
            brought: &[],
            known: false,
        })?;
        Ok(count)
    }

    /// Publishes a reviewed plan, all of it or nothing, and remembers how to undo it.
    pub(crate) fn apply_change(&self, change: Incoming<'_>) -> Result<usize, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let document = self.instances.load(&self.name).map_err(|e| e.to_string())?;
        if document.revision() != change.revision {
            return Err("La instancia cambió durante la descarga. Vuelve a abrir Descargar".into());
        }
        self.check_reviewed(change.snapshot, change.existing)?;
        let folder = self.directory()?;
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let leaving = change.leaving.files();
        for (index, name) in leaving.iter().enumerate() {
            self.file(name).map_err(|_| CHANGED)?;
            if leaving[..index].contains(name) {
                return Err(CHANGED.into());
            }
        }
        if change.leaving.disabled.iter().any(|name| !is_enabled(name)) {
            return Err(CHANGED.into());
        }
        for name in &change.leaving.disabled {
            let target = disabled_name(name);
            if safe_relative(&folder, &target)?.exists() {
                return Err(format!("Ya existe {target}; no se sobrescribirá"));
            }
        }
        let mut staged = Vec::new();
        let mut added = Vec::new();
        let mut incoming = Vec::new();
        for source in change.sources {
            let (name, target) = self.check_source(&folder, source)?;
            if target.exists() && !leaving.iter().any(|file| file == name) {
                if same_bytes(source, &target)? {
                    continue;
                }
                return Err(format!("Ya existe {name}; no se sobrescribirá"));
            }
            added.push(AddedFile {
                name: name.to_owned(),
                sha1: file_sha1(source)?,
            });
            // A new version of a disabled mod stays disabled: it does not load.
            if is_enabled(name) {
                incoming.push((name.to_owned(), source.clone()));
            }
            staged.push((stage(&folder, source)?, target));
        }
        if staged.is_empty() && leaving.is_empty() {
            return Ok(0);
        }
        let flavor = self.review_flavor()?;
        let mut mods = ModSet::active_except(&folder, flavor, &leaving)?;
        if !change.known {
            for (_, source) in &incoming {
                mods.push(source, true)?;
            }
            mods.conflict()?;
        }
        let mut conflicts = vec![];
        let repeated = !leaving.is_empty() && has_repeated(&folder)?;
        let mut reader = flavor.map(JarReader::new);
        // Also when nothing leaves: taking back a mod that was missing leaves it missing.
        if let Some(reader) = reader.as_mut() {
            let today = review::problems(&folder, &[], &[], true, reader).already;
            conflicts = today.iter().map(conflict_key).collect();
        }
        if let Some(reader) = reader.as_mut()
            && !leaving.is_empty()
            && !change.known
            && let Some(problem) =
                review::problems(&folder, &leaving, &incoming, change.needs, reader)
                    .new
                    .iter()
                    // The player can leave out a requirement that was not there either.
                    .find(|problem| !matches!(problem.trouble, review::Trouble::Missing { .. }))
        {
            return Err(problem.to_string());
        }
        let root = self.instance_root()?;
        let origin = Origin::of(&root, &folder, &change, &added)?;
        let mut past = history(&root)?;
        let id = past.last().map_or(1, |(id, _)| id.saturating_add(1));
        let kept = safe_relative(&root, &format!("{FOLDER}/{id}"))?;
        fs::create_dir_all(safe_relative(&kept, "files")?).map_err(|e| e.to_string())?;
        let record = Record {
            schema: SCHEMA,
            added,
            replaced: change.leaving.replaced.clone(),
            disabled: change.leaving.disabled.clone(),
            conflicts,
            repeated,
        };
        let written = serde_json::to_vec(&record)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                crate::instance_files::replace(&kept.join(RECORD), &bytes, None, LIMIT)
            });
        if let Err(error) = written {
            let _ = fs::remove_dir_all(&kept);
            return Err(error);
        }
        let moved = (|| {
            for name in &record.replaced {
                let backup = safe_relative(&kept, &format!("files/{name}"))?;
                fs::rename(folder.join(name), backup).map_err(file_in_use)?;
            }
            for name in &record.disabled {
                fs::rename(folder.join(name), folder.join(disabled_name(name)))
                    .map_err(file_in_use)?;
            }
            publish(staged)
        })();
        match moved {
            Ok(count) => {
                origin.remember(&root);
                past.push((id, kept));
                forget_oldest(past);
                Ok(count)
            }
            Err(error) => {
                // `publish` already took its own files back.
                restore(&folder, &kept, &record)
                    .map_err(|rollback| format!("No se pudo revertir el cambio: {rollback}"))?;
                let _ = fs::remove_dir_all(&kept);
                Err(error)
            }
        }
    }

    /// Takes back the newest change. Files added by it that were edited or removed
    /// since are left alone; anything in the way stops it before touching a file.
    pub fn undo_change(&self, id: u32) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let Some((newest, kept)) = history(&self.instance_root()?)?.pop() else {
            return Err(CHANGED.into());
        };
        if newest != id {
            return Err(CHANGED.into());
        }
        let record = read_record(&kept)?;
        let folder = self.directory()?;
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut leaving = Vec::new();
        for file in &record.added {
            for name in [file.name.clone(), switched_name(&file.name)] {
                let path = safe_relative(&folder, &name)?;
                if path.is_file() && file_sha1(&path)?.eq_ignore_ascii_case(&file.sha1) {
                    leaving.push(name);
                }
            }
        }
        let mut returning = Vec::new();
        for name in &record.replaced {
            let backup = safe_relative(&kept, &format!("files/{name}"))?;
            if backup.is_file() {
                returning.push((name.clone(), backup));
            }
        }
        for name in &record.disabled {
            let path = safe_relative(&folder, &disabled_name(name))?;
            if path.is_file() {
                returning.push((name.clone(), path));
            }
        }
        for (name, _) in &returning {
            if folder.join(name).exists() && !leaving.contains(name) {
                return Err(format!("Ya existe {name}; no se sobrescribirá"));
            }
        }
        let flavor = self.review_flavor()?;
        let mut mods = ModSet::active_except(&folder, flavor, &leaving)?;
        let active: Vec<_> = returning
            .iter()
            .filter(|(name, _)| is_enabled(name))
            .cloned()
            .collect();
        if !record.repeated {
            for (_, path) in &active {
                mods.push(path, false)?;
            }
        }
        if let Some(flavor) = flavor
            && let Some(problem) = review::problems(
                &folder,
                &leaving,
                &active,
                false,
                &mut JarReader::new(flavor),
            )
            .new
            .iter()
            .find(|problem| !record.had(problem))
        {
            return Err(problem.to_string());
        }
        let paths: Vec<_> = leaving.iter().map(|name| folder.join(name)).collect();
        crate::trash::move_to_trash(&paths)?;
        restore(&folder, &kept, &record)?;
        fs::remove_dir_all(&kept).map_err(|e| e.to_string())
    }
}

/// Whether two active files are the same mod.
fn has_repeated(folder: &Path) -> Result<bool, String> {
    let mut seen = std::collections::HashSet::new();
    let mods = mod_ids_in_folder(folder, true)?;
    let mut ids = mods.into_iter().flat_map(|(_, ids)| ids);
    Ok(ids.any(|id| !seen.insert(id)))
}

/// Why other mods would not load without `files`, and then without those mods either.
/// With `all`, also why some do not load today.
pub(super) fn falling(
    folder: &Path,
    files: &[String],
    all: bool,
    reader: &mut JarReader,
) -> Vec<Problem> {
    let mut off = files.to_vec();
    let mut found: Vec<Problem> = vec![];
    loop {
        let judged = review::problems(folder, &off, &[], false, reader);
        let already = judged.already.into_iter().filter(|_| all);
        let next: Vec<_> = judged.new.into_iter().chain(already).collect();
        if next.is_empty() {
            return found;
        }
        for problem in next {
            if !off.contains(&problem.file) {
                off.push(problem.file.clone());
            }
            found.push(problem);
        }
    }
}

/// Puts replaced and disabled files back where they were, skipping what is not away.
fn restore(folder: &Path, kept: &Path, record: &Record) -> Result<(), String> {
    for name in &record.replaced {
        let backup = safe_relative(kept, &format!("files/{name}"))?;
        if backup.exists() {
            rename_free(&backup, &folder.join(name))?;
        }
    }
    for name in &record.disabled {
        let disabled = safe_relative(folder, &disabled_name(name))?;
        if disabled.exists() {
            rename_free(&disabled, &folder.join(name))?;
        }
    }
    Ok(())
}

fn rename_free(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("Ya existe {name}; no se sobrescribirá"));
    }
    fs::rename(from, to).map_err(file_in_use)
}

fn forget_oldest(mut past: Vec<(u32, PathBuf)>) {
    while past.len() > KEEP {
        let (_, folder) = past.remove(0);
        if let Err(error) = crate::trash::move_one_to_trash(&folder) {
            log::warn!("Could not retire an old change of the mods: {error}");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, InstanceStore, LauncherPaths};
    use std::io::Write;

    /// A Fabric JAR; `rest` is extra metadata such as `,"depends":{…}`.
    fn jar(path: &Path, id: &str, version: &str, rest: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(
            zip,
            "{{\"schemaVersion\":1,\"id\":\"{id}\",\"version\":\"{version}\"{rest}}}"
        )
        .unwrap();
        zip.finish().unwrap();
    }
    struct Fixture {
        _root: tempfile::TempDir,
        downloads: tempfile::TempDir,
        instances: InstanceStore,
        store: ModStore,
        mods: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let instances = InstanceStore::new(LauncherPaths::new(root.path()));
            let mut instance = Instance::new("Play".into(), "26.3".into());
            instance.loader = Some("fabric".into());
            instance.loader_version = Some("0.20.1".into());
            instances.create(&instance).unwrap();
            let mods = instances.directory("Play").unwrap().join("mods");
            fs::create_dir_all(&mods).unwrap();
            Self {
                store: ModStore::new(instances.clone(), "Play".into()),
                downloads: tempfile::tempdir().unwrap(),
                _root: root,
                instances,
                mods,
            }
        }
        fn download(&self, file: &str, id: &str, version: &str, rest: &str) -> PathBuf {
            let path = self.downloads.path().join(file);
            jar(&path, id, version, rest);
            path
        }
        fn apply(&self, sources: &[PathBuf], leaving: &Leaving) -> Result<usize, String> {
            let document = self.instances.load("Play").unwrap();
            self.store.apply_change(Incoming {
                sources,
                revision: document.revision(),
                existing: &[],
                snapshot: None,
                leaving,
                needs: true,
                brought: &[],
                known: false,
            })
        }
        fn files(&self) -> Vec<(String, Vec<u8>)> {
            let mut files: Vec<_> = fs::read_dir(&self.mods)
                .unwrap()
                .flatten()
                .map(|entry| {
                    let name = entry.file_name().into_string().unwrap();
                    (name, fs::read(entry.path()).unwrap())
                })
                .collect();
            files.sort();
            files
        }
        fn names(&self) -> Vec<String> {
            self.files().into_iter().map(|(name, _)| name).collect()
        }
    }
    fn leaving(replaced: &[&str], disabled: &[&str]) -> Leaving {
        let own = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        Leaving {
            replaced: own(replaced),
            disabled: own(disabled),
        }
    }

    #[test]
    fn changes_are_undone_one_by_one_back_to_the_same_bytes() {
        let it = Fixture::new();
        jar(&it.mods.join("sodium-1.jar"), "sodium", "0.9.2", "");
        jar(&it.mods.join("other.jar"), "other", "1.0.0", "");
        let start = it.files();
        assert_eq!(it.store.last_change().unwrap(), None);

        let new = it.download("sodium-2.jar", "sodium", "0.9.3", "");
        assert_eq!(it.apply(&[new], &leaving(&["sodium-1.jar"], &[])), Ok(1));
        assert_eq!(it.names(), ["other.jar", "sodium-2.jar"]);
        let middle = it.files();

        let next = it.download("fast.jar", "fast", "1.0.0", "");
        assert_eq!(it.apply(&[next], &leaving(&[], &["other.jar"])), Ok(1));
        assert_eq!(
            it.names(),
            ["fast.jar", "other.jar.disabled", "sodium-2.jar"]
        );

        let last = it.store.last_change().unwrap().unwrap();
        assert_eq!(last.added, ["fast.jar"]);
        assert_eq!(last.disabled, ["other.jar"]);
        it.store.undo_change(last.id).unwrap();
        assert_eq!(it.files(), middle);
        let first = it.store.last_change().unwrap().unwrap();
        assert_eq!(first.replaced, ["sodium-1.jar"]);
        assert!(it.store.undo_change(last.id).is_err(), "already undone");
        it.store.undo_change(first.id).unwrap();
        assert_eq!(it.files(), start);
        assert_eq!(it.store.last_change().unwrap(), None);
    }

    #[test]
    fn a_version_with_the_same_file_name_can_be_replaced_and_undone() {
        let it = Fixture::new();
        jar(&it.mods.join("sodium.jar"), "sodium", "0.9.2", "");
        let start = it.files();
        let new = it.download("sodium.jar", "sodium", "0.9.3", "");
        it.apply(&[new], &leaving(&["sodium.jar"], &[])).unwrap();
        assert_ne!(it.files(), start);
        let id = it.store.last_change().unwrap().unwrap().id;
        it.store.undo_change(id).unwrap();
        assert_eq!(it.files(), start);
    }

    #[test]
    fn a_change_that_would_break_another_mod_leaves_everything_as_it_was() {
        let it = Fixture::new();
        jar(&it.mods.join("sodium-1.jar"), "sodium", "0.9.2", "");
        jar(
            &it.mods.join("extra.jar"),
            "extra",
            "1.0.0",
            ",\"depends\":{\"sodium\":\"0.9.2\"}",
        );
        let start = it.files();
        let new = it.download("sodium-2.jar", "sodium", "0.9.3", "");
        let error = it
            .apply(std::slice::from_ref(&new), &leaving(&["sodium-1.jar"], &[]))
            .unwrap_err();
        assert!(error.contains("extra no admite sodium 0.9.3"), "{error}");
        let other = it.download("fast.jar", "fast", "1.0.0", "");
        let error = it
            .apply(&[other], &leaving(&[], &["sodium-1.jar"]))
            .unwrap_err();
        assert!(error.contains("extra se quedaría sin sodium"), "{error}");
        // A new mod that refuses one that stays.
        let picky = it.download(
            "picky.jar",
            "picky",
            "1.0.0",
            ",\"breaks\":{\"extra\":\"*\"}",
        );
        assert!(it.apply(&[picky], &Leaving::default()).is_err());
        assert_eq!(it.files(), start);
        assert_eq!(it.store.last_change().unwrap(), None);
        // Both together are fine.
        let extra = it.download(
            "extra-2.jar",
            "extra",
            "1.1.0",
            ",\"depends\":{\"sodium\":\">=0.9.3\"}",
        );
        it.apply(&[new, extra], &leaving(&["sodium-1.jar", "extra.jar"], &[]))
            .unwrap();
        assert_eq!(it.names(), ["extra-2.jar", "sodium-2.jar"]);
    }

    #[test]
    fn undo_respects_what_the_player_did_since() {
        let it = Fixture::new();
        jar(&it.mods.join("old.jar"), "mod", "1.0.0", "");
        let new = it.download("new.jar", "mod", "2.0.0", "");
        let lib = it.download("lib.jar", "lib", "1.0.0", "");
        it.apply(&[new, lib], &leaving(&["old.jar"], &[])).unwrap();
        let id = it.store.last_change().unwrap().unwrap().id;
        // Another mod needs the library that came with the change.
        jar(
            &it.mods.join("later.jar"),
            "later",
            "1.0.0",
            ",\"depends\":{\"lib\":\"*\"}",
        );
        let before = it.files();
        let error = it.store.undo_change(id).unwrap_err();
        assert!(error.contains("later se quedaría sin lib"), "{error}");
        assert_eq!(it.files(), before);
        fs::remove_file(it.mods.join("later.jar")).unwrap();
        // A file put where the old version goes back is never overwritten.
        jar(&it.mods.join("old.jar"), "mine", "1.0.0", "");
        assert!(it.store.undo_change(id).is_err());
        fs::remove_file(it.mods.join("old.jar")).unwrap();
        // An added file the player edited stays.
        jar(&it.mods.join("lib.jar"), "lib", "1.0.1", "");
        it.store.undo_change(id).unwrap();
        assert_eq!(it.names(), ["lib.jar", "old.jar"]);
    }

    #[test]
    fn undo_brings_back_a_state_that_already_lacked_a_dependency() {
        // More Culling 1.9.1 needs Cloth Config, which the instance did not have; the
        // update added it. Undo goes back to how it was, missing it again.
        let it = Fixture::new();
        jar(
            &it.mods.join("culling-1.jar"),
            "culling",
            "1.0.0",
            ",\"depends\":{\"cloth\":\"*\"}",
        );
        let new = it.download(
            "culling-2.jar",
            "culling",
            "2.0.0",
            ",\"depends\":{\"cloth\":\"*\"}",
        );
        let cloth = it.download("cloth.jar", "cloth", "1.0.0", "");
        it.apply(&[new, cloth], &leaving(&["culling-1.jar"], &[]))
            .unwrap();
        let id = it.store.last_change().unwrap().unwrap().id;
        it.store.undo_change(id).unwrap();
        assert_eq!(it.names(), ["culling-1.jar"]);
    }

    #[test]
    fn undo_takes_back_a_mod_that_was_missing_unless_another_one_needs_it_now() {
        let needs_cloth = ",\"depends\":{\"cloth\":\"*\"}";
        let it = Fixture::new();
        jar(
            &it.mods.join("culling.jar"),
            "culling",
            "1.0.0",
            needs_cloth,
        );
        let start = it.files();
        let cloth = it.download("cloth.jar", "cloth", "1.0.0", "");
        assert_eq!(it.apply(&[cloth], &Leaving::default()), Ok(1));
        let id = it.store.last_change().unwrap().unwrap().id;

        // One added later by hand works thanks to it: that one was not missing anything.
        let later = it.mods.join("later.jar");
        jar(&later, "later", "1.0.0", needs_cloth);
        let error = it.store.undo_change(id).unwrap_err();
        assert!(error.contains("later"), "{error}");
        fs::remove_file(later).unwrap();

        it.store.undo_change(id).unwrap();
        assert_eq!(it.files(), start);
    }

    #[test]
    fn what_is_turned_on_can_be_undone_and_does_not_break_another_mod() {
        let it = Fixture::new();
        jar(
            &it.mods.join("culling.jar"),
            "culling",
            "1.0.0",
            ",\"depends\":{\"cloth\":\"*\"}",
        );
        jar(&it.mods.join("cloth.jar.disabled"), "cloth", "1.0.0", "");
        let rival = ",\"breaks\":{\"culling\":\"*\"}";
        jar(&it.mods.join("rival.jar.disabled"), "rival", "1.0.0", rival);
        let start = it.files();
        let both = ["cloth.jar.disabled", "rival.jar.disabled"].map(str::to_owned);
        assert!(it.store.enable_change(both.to_vec()).is_err());
        assert_eq!(it.files(), start);

        assert_eq!(it.store.enable_change(both[..1].to_vec()), Ok(1));
        assert_eq!(
            it.names(),
            ["cloth.jar", "culling.jar", "rival.jar.disabled"]
        );
        let id = it.store.last_change().unwrap().unwrap().id;
        it.store.undo_change(id).unwrap();
        assert_eq!(it.files(), start);
    }

    #[test]
    fn an_interrupted_change_is_undone_like_a_finished_one() {
        let it = Fixture::new();
        jar(&it.mods.join("old.jar"), "mod", "1.0.0", "");
        jar(&it.mods.join("rival.jar"), "rival", "1.0.0", "");
        let start = it.files();
        // The launcher died after moving one file of two.
        let kept = it
            .instances
            .directory("Play")
            .unwrap()
            .join(FOLDER)
            .join("1");
        fs::create_dir_all(kept.join("files")).unwrap();
        let record = Record {
            schema: SCHEMA,
            added: vec![AddedFile {
                name: "new.jar".into(),
                sha1: "0".repeat(40),
            }],
            replaced: vec!["old.jar".into()],
            disabled: vec!["rival.jar".into()],
            conflicts: vec![],
            repeated: false,
        };
        fs::write(kept.join(RECORD), serde_json::to_vec(&record).unwrap()).unwrap();
        fs::rename(it.mods.join("old.jar"), kept.join("files/old.jar")).unwrap();
        it.store.undo_change(1).unwrap();
        assert_eq!(it.files(), start);
    }

    #[test]
    fn only_the_last_ten_changes_are_kept() {
        let it = Fixture::new();
        for index in 0..KEEP + 2 {
            let new = it.download(&format!("m{index}.jar"), &format!("m{index}"), "1", "");
            it.apply(&[new], &Leaving::default()).unwrap();
        }
        let root = it.instances.directory("Play").unwrap();
        let ids: Vec<_> = history(&root)
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids.len(), KEEP);
        assert_eq!(ids.first(), Some(&3));
    }
}
