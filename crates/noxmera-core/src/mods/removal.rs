//! What deleting or disabling mods leaves behind: the mods that needed them, and the
//! dependencies that nobody else uses. A dependency is only offered when the launcher
//! brought it for another mod, or when its author calls it a library: any other one may
//! be there because the player wants it.
use super::{
    ModStore, changes,
    changes::{AddedFile, FOLDER, Incoming},
    file_sha1, jar_ids,
    review::{self, JarReader, Problem},
};
use crate::storage::safe_relative;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "dependencies.json";
const SCHEMA: u32 = 1;
const LIMIT: u64 = 256 * 1024;
/// Remembered files; the oldest are forgotten.
const REMEMBERED: usize = 4_000;

/// A dependency that would be left without use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unused {
    pub file: String,
    pub name: String,
    pub version: String,
    /// The launcher installed it because another mod needed it.
    pub brought: bool,
    /// Whether it goes too: at first, only the ones that the launcher brought.
    pub chosen: bool,
    /// Other unused ones that need it.
    needed_by: Vec<String>,
}
/// Chooses one or leaves it, without leaving any that stays short of what it needs.
pub fn toggle_unused(unused: &mut [Unused], index: usize) {
    let Some(item) = unused.get_mut(index) else {
        return;
    };
    item.chosen = !item.chosen;
    let chosen = item.chosen;
    let mut pending = vec![item.file.clone()];
    while let Some(file) = pending.pop() {
        let needing = unused.iter().find(|item| item.file == file);
        let needing = needing.map_or_else(Vec::new, |item| item.needed_by.clone());
        for item in unused.iter_mut().filter(|item| item.chosen != chosen) {
            // A library leaves with the ones that need it; one that stays keeps its own.
            if chosen && needing.contains(&item.file) || !chosen && item.needed_by.contains(&file) {
                item.chosen = chosen;
                pending.push(item.file.clone());
            }
        }
    }
}

/// What follows from deleting or disabling some mods.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Aftermath {
    /// Why other mods would not load.
    pub broken: Vec<Problem>,
    pub unused: Vec<Unused>,
}
impl Aftermath {
    pub fn is_empty(&self) -> bool {
        self.broken.is_empty() && self.unused.is_empty()
    }
    /// The files of the mods that would not load.
    pub fn broken_files(&self) -> Vec<String> {
        let mut files: Vec<String> = vec![];
        for problem in &self.broken {
            if !files.contains(&problem.file) {
                files.push(problem.file.clone());
            }
        }
        files
    }
}

impl ModStore {
    /// What deleting `files` would leave behind. Read-only.
    pub fn after_removing(&self, files: &[String]) -> Result<Aftermath, String> {
        self.aftermath(files, true)
    }
    /// What disabling `files` would leave behind. Read-only, and quick when no other mod
    /// needs them.
    pub fn after_disabling(&self, files: &[String]) -> Result<Aftermath, String> {
        self.aftermath(files, false)
    }
    fn aftermath(&self, files: &[String], removing: bool) -> Result<Aftermath, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let folder = self.directory()?;
        let Some(mut reader) = self.review_flavor()?.map(JarReader::new) else {
            return Ok(Aftermath::default());
        };
        let broken = if review::may_need(&folder, files, &mut reader) {
            changes::falling(&folder, files, false, &mut reader)
        } else {
            vec![]
        };
        if !removing {
            return Ok(Aftermath {
                broken,
                unused: vec![],
            });
        }
        let known = Brought::read(&self.instance_root()?);
        let mut brought = vec![];
        let found = review::unneeded(&folder, files, &mut reader, |item| {
            let ours = !known.files.is_empty()
                && file_sha1(&folder.join(&item.file)).is_ok_and(|sha1| known.has(&sha1));
            if ours {
                brought.push(item.file.clone());
            }
            !ours && !item.library
        });
        let mut unused: Vec<Unused> = vec![];
        for item in found {
            let brought = brought.contains(&item.file);
            // Those that need it come first.
            let mut needing = unused.iter().filter(|o| item.needed_by.contains(&o.file));
            unused.push(Unused {
                chosen: brought && needing.all(|other| other.chosen),
                brought,
                file: item.file,
                name: item.name,
                version: item.version,
                needed_by: item.needed_by,
            });
        }
        Ok(Aftermath { broken, unused })
    }
    /// Deletes some mods and disables others that would not load without them.
    pub fn remove_and_disable(&self, remove: &[String], disable: &[String]) -> Result<(), String> {
        self.set_enabled(disable, false)?;
        self.remove(remove).inspect_err(|_| {
            let off: Vec<_> = disable
                .iter()
                .map(|name| format!("{name}.disabled"))
                .collect();
            if let Err(error) = self.set_enabled(&off, true) {
                log::warn!("The mods could not be enabled again: {error}");
            }
        })
    }
}

/// The files (by SHA-1) that the launcher installed because another mod needed them. By
/// contents, so that one that the player put there by hand never counts.
#[derive(Default, Serialize, Deserialize)]
struct Brought {
    schema: u32,
    files: Vec<String>,
}
impl Brought {
    fn path(root: &Path) -> Result<PathBuf, String> {
        safe_relative(root, &format!("{FOLDER}/{FILE}"))
    }
    /// Without a readable list nothing was brought: less is offered.
    fn read(root: &Path) -> Self {
        let bytes = Self::path(root).and_then(|path| crate::instance_files::read(&path, LIMIT));
        let bytes = bytes.ok().flatten().unwrap_or_default();
        serde_json::from_slice::<Self>(&bytes)
            .ok()
            .filter(|list| list.schema == SCHEMA)
            .unwrap_or_default()
    }
    fn has(&self, sha1: &str) -> bool {
        self.files.iter().any(|known| known == sha1)
    }
}

/// What a change adds: files that came for another mod, and files that the player chose.
#[derive(Default)]
pub(super) struct Origin {
    brought: Vec<String>,
    chosen: Vec<String>,
}
impl Origin {
    /// Before anything moves: a new version is what the old one was.
    pub fn of(
        root: &Path,
        folder: &Path,
        change: &Incoming<'_>,
        added: &[AddedFile],
    ) -> Result<Self, String> {
        let mut origin = Self::default();
        let known = Brought::read(root);
        for file in added {
            let source = change.sources.iter().find(|path| {
                path.file_name()
                    .is_some_and(|name| name == file.name.as_str())
            });
            let ids = source.map_or(Ok(vec![]), |path| jar_ids(path))?;
            let mut replaces = false;
            let mut inherited = false;
            for old in &change.leaving.replaced {
                let path = folder.join(old);
                if jar_ids(&path).is_ok_and(|old| old.iter().any(|id| ids.contains(id))) {
                    replaces = true;
                    inherited |= !known.files.is_empty() && known.has(&file_sha1(&path)?);
                }
            }
            if inherited || !replaces && change.brought.contains(&file.name) {
                origin.brought.push(file.sha1.clone());
            } else if !replaces {
                origin.chosen.push(file.sha1.clone());
            }
        }
        Ok(origin)
    }
    /// Only decides what is offered later: a failure does not undo the change.
    pub fn remember(self, root: &Path) {
        let mut list = Brought::read(root);
        let before = list.files.len();
        list.files
            .retain(|sha1| !self.chosen.contains(sha1) && !self.brought.contains(sha1));
        if self.brought.is_empty() && list.files.len() == before {
            return;
        }
        list.schema = SCHEMA;
        list.files.extend(self.brought);
        let extra = list.files.len().saturating_sub(REMEMBERED);
        list.files.drain(..extra);
        let written = serde_json::to_vec(&list)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                let path = Brought::path(root)?;
                let current = crate::instance_files::read(&path, LIMIT)?;
                crate::instance_files::replace(&path, &bytes, current.as_deref(), LIMIT)
            });
        if let Err(error) = written {
            log::warn!("Could not remember which mods came as dependencies: {error}");
        }
    }
}

#[cfg(test)]
mod tests;
