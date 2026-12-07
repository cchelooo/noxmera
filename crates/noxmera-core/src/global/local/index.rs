//! Hashes of shared files keyed by size and modification time, so a snapshot
//! only reads files that changed since the last one (like Git's index).
//! A cache: unreadable or invalid indexes are ignored and rebuilt.
//!
//! It also remembers, per SHA-256, the normalized hash of small config files
//! (`noise`: without date comments, comments and blank lines), including the published versions after the
//! game rewrites them, so a re-dated config is not a change.
use super::super::{Chunk, ModFile, noise};
use crate::{instance_files, mod_catalog::DownloadControl, storage::safe_relative};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

pub(crate) const INDEX: &str = ".noxmera-global-index.json";
const LIMIT: u64 = 32 * 1024 * 1024;
/// 2: entries carry the normalized hash and the index keeps `equivalents`.
const SCHEMA: u32 = 2;
const MAX_EQUIVALENTS: usize = 40_000;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    size: u64,
    modified: u128,
    sha1: String,
    sha256: String,
    chunks: Vec<Chunk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    normalized: Option<String>,
}
impl Entry {
    fn file(&self, name: String) -> ModFile {
        ModFile {
            name,
            size: self.size,
            sha1: self.sha1.clone(),
            sha256: self.sha256.clone(),
            chunks: self.chunks.clone(),
        }
    }
    fn from_file(file: &ModFile, modified: u128, normalized: Option<String>) -> Self {
        Self {
            size: file.size,
            modified,
            sha1: file.sha1.clone(),
            sha256: file.sha256.clone(),
            chunks: file.chunks.clone(),
            normalized,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Stored {
    schema: u32,
    files: HashMap<String, Entry>,
    /// SHA-256 → SHA-256 without date comments, for files that have them.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    equivalents: HashMap<String, String>,
}

fn modified(metadata: &fs::Metadata) -> Option<u128> {
    let time = metadata.modified().ok()?;
    Some(time.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos())
}
fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn load(root: &Path) -> Stored {
    let read = || -> Result<Stored, String> {
        let Some(bytes) = instance_files::read(&safe_relative(root, INDEX)?, LIMIT)? else {
            return Ok(Stored::default());
        };
        let mut stored: Stored = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if stored.schema != SCHEMA {
            return Ok(Stored::default());
        }
        stored
            .equivalents
            .retain(|raw, normalized| valid_hash(raw) && valid_hash(normalized));
        Ok(stored)
    };
    read().unwrap_or_else(|error| {
        log::info!("Global: hash index ignored and rebuilt ({error})");
        Stored::default()
    })
}
fn save(root: &Path, files: HashMap<String, Entry>, mut equivalents: HashMap<String, String>) {
    if equivalents.len() > MAX_EQUIVALENTS {
        equivalents.clear();
    }
    let write = || -> Result<(), String> {
        let bytes = serde_json::to_vec(&Stored {
            schema: SCHEMA,
            files,
            equivalents,
        })
        .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("index too large".into());
        }
        let mut file = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, &bytes).map_err(|e| e.to_string())?;
        file.persist(safe_relative(root, INDEX)?)
            .map_err(|e| e.error.to_string())?;
        Ok(())
    };
    if let Err(error) = write() {
        log::warn!("Global: could not save hash index: {error}");
    }
}

/// One snapshot's lookups; `finish` keeps exactly the files it saw.
pub(in crate::global) struct HashIndex {
    known: HashMap<String, Entry>,
    seen: HashMap<String, Entry>,
    known_equivalents: HashMap<String, String>,
    pub(in crate::global) equivalents: HashMap<String, String>,
    pub hits: usize,
    pub misses: usize,
}
impl HashIndex {
    /// A lookup that never reuses or saves anything (validation scans).
    pub fn empty() -> Self {
        Self {
            known: HashMap::new(),
            seen: HashMap::new(),
            known_equivalents: HashMap::new(),
            equivalents: HashMap::new(),
            hits: 0,
            misses: 0,
        }
    }
    pub fn load(root: &Path) -> Self {
        let stored = load(root);
        Self {
            known: stored.files,
            seen: HashMap::new(),
            known_equivalents: stored.equivalents.clone(),
            equivalents: stored.equivalents,
            hits: 0,
            misses: 0,
        }
    }
    /// `relative` is the root-relative path; `name` the manifest name.
    /// `archive` selects the mod/resource-pack inspection (archive validated).
    pub fn file(
        &mut self,
        relative: &str,
        path: &Path,
        name: String,
        archive: bool,
        control: &DownloadControl,
    ) -> Result<ModFile, String> {
        let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let stamp = modified(&metadata).filter(|_| metadata.is_file());
        if let Some(stamp) = stamp
            && let Some(entry) = self.known.get(relative)
            && entry.size == metadata.len()
            && entry.modified == stamp
            && metadata.len() <= super::MAX_MOD_BYTES
            && !metadata.file_type().is_symlink()
        {
            let file = entry.file(name);
            if archive {
                file.validate_file(path.extension().is_some_and(|ext| ext == "zip"))?;
            }
            if let Some(normalized) = &entry.normalized {
                self.equivalents
                    .insert(entry.sha256.clone(), normalized.clone());
            }
            self.seen.insert(relative.to_owned(), entry.clone());
            self.hits += 1;
            return Ok(file);
        }
        // Stamp taken before reading: a write during hashing changes the
        // modification time, so the next snapshot reads the file again.
        let file = if archive {
            super::inspect(path, name, control)?
        } else {
            super::inspect_blob(path, name, control)?
        };
        let normalized = (!archive)
            .then(|| noise::normalized_file(relative, path, file.size))
            .flatten();
        if let Some(normalized) = &normalized {
            self.equivalents
                .insert(file.sha256.clone(), normalized.clone());
        }
        if let Some(stamp) = stamp {
            self.seen.insert(
                relative.to_owned(),
                Entry::from_file(&file, stamp, normalized),
            );
        }
        self.misses += 1;
        Ok(file)
    }
    /// Saves what this snapshot saw. Equivalents survive for the hashes in
    /// `keep` (the published files) besides the local ones.
    pub fn finish(mut self, root: &Path, keep: &HashSet<&str>) {
        let local: HashSet<&str> = self.seen.values().map(|e| e.sha256.as_str()).collect();
        self.equivalents
            .retain(|raw, _| local.contains(raw.as_str()) || keep.contains(raw.as_str()));
        if self.seen != self.known || self.equivalents != self.known_equivalents {
            save(root, self.seen, self.equivalents);
        }
    }
}

/// Normalized hashes learned from published bytes (downloaded to compare).
pub(in crate::global) fn learn(root: &Path, learned: &[(String, String)]) {
    if learned.is_empty() {
        return;
    }
    let stored = load(root);
    let mut equivalents = stored.equivalents;
    for (raw, normalized) in learned {
        equivalents.insert(raw.clone(), normalized.clone());
    }
    save(root, stored.files, equivalents);
}

/// Files whose bytes are known to match `file` (verified downloads just placed
/// at `root/relative`) enter the index without being read again (only small
/// modpack files are read, for their date comments); removed paths leave it.
/// Call before anything else may rewrite those files.
pub(in crate::global) fn record(root: &Path, placed: &[(String, &ModFile)], removed: &[String]) {
    let stored = load(root);
    let (mut files, mut equivalents) = (stored.files, stored.equivalents);
    for relative in removed {
        files.remove(relative);
    }
    for (relative, file) in placed {
        let Ok(path) = safe_relative(root, relative) else {
            continue;
        };
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && metadata.len() == file.size => {
                if let Some(stamp) = modified(&metadata) {
                    let archive =
                        relative.starts_with("mods/") || relative.starts_with("resourcepacks/");
                    let normalized = (!archive)
                        .then(|| noise::normalized_file(relative, &path, file.size))
                        .flatten();
                    if let Some(normalized) = &normalized {
                        equivalents.insert(file.sha256.clone(), normalized.clone());
                    }
                    files.insert(relative.clone(), Entry::from_file(file, stamp, normalized));
                }
            }
            _ => {
                files.remove(relative);
            }
        }
    }
    save(root, files, equivalents);
}
