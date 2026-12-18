//! Changes of Optimizar instancia that can be undone: mods added, replaced by
//! another version or disabled. Replaced JARs wait in a private folder of the
//! instance, with a record written before anything moves, so an interrupted change
//! is undone the same way. Nothing is deleted: what leaves goes to the trash.
use super::{
    ExistingFile, InstalledModIds, ModSet, ModStore, file_in_use, file_sha1, is_enabled, publish,
    review, stage,
};
use crate::storage::safe_relative;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const FOLDER: &str = ".noxmera-optimization";
const RECORD: &str = "change.json";
const SCHEMA: u32 = 1;
const LIMIT: u64 = 256 * 1024;
/// Older changes can no longer be undone; their JARs go to the trash.
const KEEP: usize = 10;

/// Active files a plan takes out of the way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaving {
    /// Replaced by another version of the same mod.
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
struct AddedFile {
    name: String,
    sha1: String,
}
#[derive(Serialize, Deserialize)]
struct Record {
    schema: u32,
    added: Vec<AddedFile>,
    replaced: Vec<String>,
    disabled: Vec<String>,
}

/// The newest change that can be undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptimizationChange {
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
    let invalid = || "No se puede leer el cambio anterior de la optimización".to_owned();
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
        if !is_enabled(name) || !crate::content::ContentKind::Mod.accepts(name) {
            return Err(invalid());
        }
    }
    (record.schema == SCHEMA)
        .then_some(record)
        .ok_or_else(invalid)
}

fn disabled_name(name: &str) -> String {
    format!("{name}.disabled")
}

impl ModStore {
    fn instance_root(&self) -> Result<PathBuf, String> {
        self.instances
            .directory(&self.name)
            .map_err(|e| e.to_string())
    }

    /// The newest change that can be undone, if any.
    pub fn last_optimization(&self) -> Result<Option<OptimizationChange>, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let Some((id, folder)) = history(&self.instance_root()?)?.pop() else {
            return Ok(None);
        };
        let record = read_record(&folder)?;
        Ok(Some(OptimizationChange {
            id,
            added: record.added.into_iter().map(|file| file.name).collect(),
            replaced: record.replaced,
            disabled: record.disabled,
        }))
    }

    /// Publishes a reviewed plan, all of it or nothing, and remembers how to undo it.
    pub(crate) fn apply_optimization(&self, change: Incoming<'_>) -> Result<usize, String> {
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
            self.file(name)?;
            if !is_enabled(name) || leaving[..index].contains(name) {
                return Err(
                    "Los mods de la instancia cambiaron. Revisa la optimización de nuevo.".into(),
                );
            }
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
                return Err(format!("Ya existe {name}; no se sobrescribirá"));
            }
            added.push(AddedFile {
                name: name.to_owned(),
                sha1: file_sha1(source)?,
            });
            incoming.push((name.to_owned(), source.clone()));
            staged.push((stage(&folder, source)?, target));
        }
        let flavor = self.review_flavor()?;
        let mut mods = ModSet::active_except(&folder, flavor, &leaving)?;
        for (_, source) in &incoming {
            mods.push(source, true)?;
        }
        mods.conflict()?;
        if let Some(flavor) = flavor
            && !leaving.is_empty()
            && let Some(problem) = review::regression(&folder, &leaving, &incoming, flavor, false)
        {
            return Err(problem);
        }
        let root = self.instance_root()?;
        let mut past = history(&root)?;
        let id = past.last().map_or(1, |(id, _)| id.saturating_add(1));
        let kept = safe_relative(&root, &format!("{FOLDER}/{id}"))?;
        fs::create_dir_all(safe_relative(&kept, "files")?).map_err(|e| e.to_string())?;
        let record = Record {
            schema: SCHEMA,
            added,
            replaced: change.leaving.replaced.clone(),
            disabled: change.leaving.disabled.clone(),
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
    pub fn undo_optimization(&self, id: u32) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let changed = "Los mods de la instancia cambiaron. Revisa la optimización de nuevo.";
        let Some((newest, kept)) = history(&self.instance_root()?)?.pop() else {
            return Err(changed.into());
        };
        if newest != id {
            return Err(changed.into());
        }
        let record = read_record(&kept)?;
        let folder = self.directory()?;
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut leaving = Vec::new();
        for file in &record.added {
            for name in [file.name.clone(), disabled_name(&file.name)] {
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
        for (_, path) in &returning {
            mods.push(path, false)?;
        }
        if let Some(flavor) = flavor
            && let Some(problem) = review::regression(&folder, &leaving, &returning, flavor, true)
        {
            return Err(problem);
        }
        let paths: Vec<_> = leaving.iter().map(|name| folder.join(name)).collect();
        crate::trash::move_to_trash(&paths)?;
        restore(&folder, &kept, &record)?;
        fs::remove_dir_all(&kept).map_err(|e| e.to_string())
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
            log::warn!("Could not retire an old optimization change: {error}");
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
            self.store.apply_optimization(Incoming {
                sources,
                revision: document.revision(),
                existing: &[],
                snapshot: None,
                leaving,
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
        assert_eq!(it.store.last_optimization().unwrap(), None);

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

        let last = it.store.last_optimization().unwrap().unwrap();
        assert_eq!(last.added, ["fast.jar"]);
        assert_eq!(last.disabled, ["other.jar"]);
        it.store.undo_optimization(last.id).unwrap();
        assert_eq!(it.files(), middle);
        let first = it.store.last_optimization().unwrap().unwrap();
        assert_eq!(first.replaced, ["sodium-1.jar"]);
        assert!(
            it.store.undo_optimization(last.id).is_err(),
            "already undone"
        );
        it.store.undo_optimization(first.id).unwrap();
        assert_eq!(it.files(), start);
        assert_eq!(it.store.last_optimization().unwrap(), None);
    }

    #[test]
    fn a_version_with_the_same_file_name_can_be_replaced_and_undone() {
        let it = Fixture::new();
        jar(&it.mods.join("sodium.jar"), "sodium", "0.9.2", "");
        let start = it.files();
        let new = it.download("sodium.jar", "sodium", "0.9.3", "");
        it.apply(&[new], &leaving(&["sodium.jar"], &[])).unwrap();
        assert_ne!(it.files(), start);
        let id = it.store.last_optimization().unwrap().unwrap().id;
        it.store.undo_optimization(id).unwrap();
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
        assert_eq!(it.store.last_optimization().unwrap(), None);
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
        let id = it.store.last_optimization().unwrap().unwrap().id;
        // Another mod needs the library that came with the change.
        jar(
            &it.mods.join("later.jar"),
            "later",
            "1.0.0",
            ",\"depends\":{\"lib\":\"*\"}",
        );
        let before = it.files();
        let error = it.store.undo_optimization(id).unwrap_err();
        assert!(error.contains("later se quedaría sin lib"), "{error}");
        assert_eq!(it.files(), before);
        fs::remove_file(it.mods.join("later.jar")).unwrap();
        // A file put where the old version goes back is never overwritten.
        jar(&it.mods.join("old.jar"), "mine", "1.0.0", "");
        assert!(it.store.undo_optimization(id).is_err());
        fs::remove_file(it.mods.join("old.jar")).unwrap();
        // An added file the player edited stays.
        jar(&it.mods.join("lib.jar"), "lib", "1.0.1", "");
        it.store.undo_optimization(id).unwrap();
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
        let id = it.store.last_optimization().unwrap().unwrap().id;
        it.store.undo_optimization(id).unwrap();
        assert_eq!(it.names(), ["culling-1.jar"]);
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
        };
        fs::write(kept.join(RECORD), serde_json::to_vec(&record).unwrap()).unwrap();
        fs::rename(it.mods.join("old.jar"), kept.join("files/old.jar")).unwrap();
        it.store.undo_optimization(1).unwrap();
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
