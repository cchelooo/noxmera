//! What an instance keeps about its Global publication, and the snapshot compared with it.
use super::*;
use crate::{InstanceStore, instance_files, mod_catalog::DownloadControl, storage::safe_relative};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

pub(super) const RECEIPT: &str = ".noxmera-global.json";
const JOURNAL: &str = ".noxmera-global-transaction.json";
// Receipts and journals carry the whole manifest, including large modpack configs.
const LIMIT: u64 = 16 * 1024 * 1024;
mod files;
mod index;
mod loader;
pub(super) use files::{Change, Outcome, commit};
pub(super) use index::{HashIndex, learn as learn_index, record as record_index};
pub(super) use loader::{next as next_loader, record as record_loader};
#[cfg(test)]
mod identity_tests;
#[cfg(test)]
pub(super) mod tests;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub schema: u32,
    pub endpoint: String,
    pub instance_id: String,
    pub owner: Identity,
    pub revision: u64,
    pub mods: Vec<ModFile>,
    #[serde(default, skip_serializing_if = "SharedContent::is_empty")]
    pub content: SharedContent,
}
impl Binding {
    pub fn validate(&self) -> Result<(), String> {
        self.owner.validate()?;
        validate_hex(&self.instance_id, 32)?;
        if self.schema != SCHEMA || self.revision == 0 {
            return Err("Invalid Global binding".into());
        }
        Manifest {
            schema: SCHEMA,
            instance_id: self.instance_id.clone(),
            revision: self.revision,
            name: "Binding".into(),
            minecraft: "1.21.1".into(),
            loader: None,
            loader_version: None,
            mods: self.mods.clone(),
            content: self.content.clone(),
        }
        .validate()?;
        let _: reqwest::Url = self
            .endpoint
            .parse()
            .map_err(|_| "Invalid bound Global service")?;
        Ok(())
    }
    pub(super) fn from_details(endpoint: &str, details: &Details) -> Self {
        Self {
            schema: SCHEMA,
            endpoint: endpoint.into(),
            instance_id: details.manifest.instance_id.clone(),
            owner: details.access.owner.clone(),
            revision: details.manifest.revision,
            mods: details.manifest.mods.clone(),
            content: details.manifest.content.clone(),
        }
    }
}
pub fn binding(store: &InstanceStore, name: &str) -> Result<Option<Binding>, String> {
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    let root = store.directory(name).map_err(|e| e.to_string())?;
    recover(&root)?;
    let Some((value, legacy)) = read_binding(&root)? else {
        return Ok(None);
    };
    if legacy {
        save_binding(&root, &value)?;
    }
    Ok(Some(value))
}
pub(crate) fn load_binding(root: &Path) -> Result<Option<Binding>, String> {
    Ok(read_binding(root)?.map(|(value, _)| value))
}
fn read_binding(root: &Path) -> Result<Option<(Binding, bool)>, String> {
    let Some(bytes) = instance_files::read(&safe_relative(root, RECEIPT)?, LIMIT)? else {
        return Ok(None);
    };
    let mut stored: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Global binding")?;
    let directory = stored
        .as_object_mut()
        .ok_or("Invalid Global binding")?
        .remove("local_directory");
    let value: Binding = serde_json::from_value(stored).map_err(|_| "Invalid Global binding")?;
    value.validate()?;
    let legacy = directory.is_none();
    if let Some(directory) = directory {
        let directory: PathBuf =
            serde_json::from_value(directory).map_err(|_| "Invalid Global directory")?;
        if directory != fs::canonicalize(root).map_err(|e| e.to_string())? {
            // A filesystem copy keeps its game files, never the original's remote identity.
            return Ok(None);
        }
    } else {
        // Old receipts have no location. A normal Explorer copy still contains the
        // source name in instance.json; do not adopt it under the copy's new name.
        let config = instance_files::read(&safe_relative(root, "instance.json")?, 256 * 1024)?
            .ok_or("Instance configuration is missing")?;
        let instance: crate::Instance =
            serde_json::from_slice(&config).map_err(|_| "Invalid instance configuration")?;
        if root.file_name().and_then(|name| name.to_str()) != Some(instance.name.as_str()) {
            return Ok(None);
        }
    }
    Ok(Some((value, legacy)))
}
pub(crate) fn save_binding(root: &Path, value: &Binding) -> Result<(), String> {
    value.validate()?;
    let path = safe_relative(root, RECEIPT)?;
    let before = instance_files::read(&path, LIMIT)?;
    let mut stored = serde_json::to_value(value).map_err(|_| "Invalid binding")?;
    stored.as_object_mut().ok_or("Invalid binding")?.insert(
        "local_directory".into(),
        serde_json::to_value(fs::canonicalize(root).map_err(|e| e.to_string())?)
            .map_err(|_| "Invalid Global directory")?,
    );
    instance_files::replace(
        &path,
        &serde_json::to_vec(&stored).map_err(|_| "Invalid binding")?,
        before.as_deref(),
        LIMIT,
    )
}
pub fn stop_following(store: &InstanceStore, name: &str) -> Result<(), String> {
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    let root = store.directory(name).map_err(|e| e.to_string())?;
    recover(&root)?;
    let path = safe_relative(&root, RECEIPT)?;
    if instance_files::read(&path, LIMIT)?.is_some() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}
/// Called only after the service confirms retirement, or after a successful unpublish.
/// Re-read under the mutation lock so a different/newly linked publication survives.
pub(super) fn unlink_publication(
    store: &InstanceStore,
    expected: &Binding,
) -> Result<bool, String> {
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    let mut changed = false;
    let matches = |current: &Binding| {
        current.instance_id == expected.instance_id
            && current.owner.uuid == expected.owner.uuid
            && current.endpoint.trim_end_matches('/') == expected.endpoint.trim_end_matches('/')
    };
    for name in store.names().map_err(|e| e.to_string())? {
        let root = store.directory(&name).map_err(|e| e.to_string())?;
        // Unrelated or invalid receipts/journals are outside this operation's scope.
        let Ok(Some(current)) = load_binding(&root) else {
            continue;
        };
        if !matches(&current) {
            continue;
        }
        recover(&root)?;
        let Some(current) = load_binding(&root)? else {
            continue;
        };
        if matches(&current) {
            fs::remove_file(safe_relative(&root, RECEIPT)?).map_err(|e| e.to_string())?;
            changed = true;
        }
    }
    Ok(changed)
}
#[derive(Clone)]
pub struct Snapshot {
    pub manifest: Manifest,
    pub artwork: LocalArtwork,
    pub binding: Option<Binding>,
    pub(super) revision: Vec<u8>,
    pub(super) root: PathBuf,
    pub(super) tree: Vec<(String, u64, u128, bool)>,
    pub(super) content_revision: Vec<u8>,
}
impl Snapshot {
    pub fn matches(&self, other: &Self) -> bool {
        self.manifest == other.manifest
            && self.artwork == other.artwork
            && self.binding == other.binding
            && self.revision == other.revision
            && self.root == other.root
            && self.tree == other.tree
            && self.content_revision == other.content_revision
    }
}
pub fn snapshot(
    store: &InstanceStore,
    name: &str,
    control: &DownloadControl,
) -> Result<Snapshot, String> {
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    let root = store.directory(name).map_err(|e| e.to_string())?;
    recover(&root)?;
    let document = store.load(name).map_err(|e| e.to_string())?;
    let reference = document
        .instance
        .icon
        .clone()
        .filter(|id| crate::icons::valid_reference(id));
    let png = reference
        .as_deref()
        .filter(|id| crate::icons::custom_id(id).is_some())
        .map(|id| {
            let path = crate::icons::IconStore::new(store.clone()).image_path(id)?;
            let bytes =
                instance_files::read(&path, 256 * 1024)?.ok_or("Instance icon is missing")?;
            if crate::icons::custom_id(id) != Some(hex::encode(Sha256::digest(&bytes)).as_str()) {
                return Err("Instance icon changed".into());
            }
            Ok::<_, String>(bytes)
        })
        .transpose()?;
    let binding = load_binding(&root)?;
    let started = std::time::Instant::now();
    // Stamps first: any change after this point fails the commit check.
    let tree = tree_stamp(&root)?;
    let mut index = HashIndex::load(&root);
    let mut files = scan(&root, control, &mut index)?;
    files.sort_by_key(|file| file.name.to_lowercase());
    let mut content = super::content::scan(store, name, &root, control, &mut index)?;
    log::info!(
        "Global: local snapshot in {} ms; hashed={}, reused={}",
        started.elapsed().as_millis(),
        index.misses,
        index.hits
    );
    // Re-dated configs and runtime files are not edits (see `noise`).
    let published = binding
        .as_ref()
        .map_or(&[][..], |b| b.content.pack_files.as_slice());
    content.pack_files = super::noise::settle(
        std::mem::take(&mut content.pack_files),
        published,
        &index.equivalents,
    );
    let keep = published.iter().map(|f| f.sha256.as_str()).collect();
    index.finish(&root, &keep);
    let manifest = Manifest {
        schema: SCHEMA,
        instance_id: binding
            .as_ref()
            .map_or_else(|| "0".repeat(32), |b| b.instance_id.clone()),
        revision: binding.as_ref().map_or(1, |b| b.revision),
        name: document.instance.name.clone(),
        minecraft: document.instance.version.clone(),
        loader: document.instance.loader.clone().filter(|l| l != "vanilla"),
        loader_version: document.instance.loader_version.clone(),
        mods: files,
        content,
    };
    manifest.validate()?;
    Ok(Snapshot {
        manifest,
        artwork: LocalArtwork { reference, png },
        binding,
        revision: document.revision().to_vec(),
        content_revision: super::content::revision(&root)?,
        root,
        tree,
    })
}
fn scan(
    root: &Path,
    control: &DownloadControl,
    index: &mut HashIndex,
) -> Result<Vec<ModFile>, String> {
    let folder = safe_relative(root, "mods")?;
    let mut result = vec![];
    let mut total = 0u64;
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(result),
        Err(e) => return Err(e.to_string()),
    };
    for entry in entries {
        control.check()?;
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "Invalid mod filename")?;
        if !name.ends_with(".jar") && !name.ends_with(".jar.disabled") {
            continue;
        }
        if result.len() >= MAX_MODS {
            return Err("Too many Global mods".into());
        }
        let path = safe_relative(&folder, &name)?;
        let file = index.file(&format!("mods/{name}"), &path, name, true, control)?;
        total = total.checked_add(file.size).ok_or("Invalid mod sizes")?;
        if total > MAX_PACK_BYTES {
            return Err("Global instance exceeds 8 GiB".into());
        }
        result.push(file);
    }
    result.sort_by_key(|file| file.name.to_lowercase());
    Ok(result)
}
pub(super) fn inspect(
    path: &Path,
    name: String,
    control: &DownloadControl,
) -> Result<ModFile, String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_MOD_BYTES {
        return Err("Global mods must be regular files up to 512 MiB".into());
    }
    crate::mods::validate_archive(path).map_err(|error| format!("{name}: {error}"))?;
    let file = inspect_blob(path, name, control)?;
    file.validate_file(path.extension().is_some_and(|ext| ext == "zip"))?;
    Ok(file)
}
pub(super) fn inspect_blob(
    path: &Path,
    name: String,
    control: &DownloadControl,
) -> Result<ModFile, String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_MOD_BYTES {
        return Err(format!(
            "Shared files must be regular files up to 512 MiB: {name}"
        ));
    }
    let mut source = File::open(path).map_err(|e| e.to_string())?;
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut part = Sha256::new();
    let mut part_size = 0u64;
    let mut total = 0u64;
    let mut chunks = vec![];
    let mut buffer = [0; 64 * 1024];
    loop {
        control.check()?;
        let count = source.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > MAX_MOD_BYTES || total > metadata.len() {
            return Err("Global mod changed while reading".into());
        }
        sha1.update(&buffer[..count]);
        sha256.update(&buffer[..count]);
        let mut offset = 0;
        while offset < count {
            let take = (CHUNK_BYTES - part_size).min((count - offset) as u64) as usize;
            part.update(&buffer[offset..offset + take]);
            part_size += take as u64;
            offset += take;
            if part_size == CHUNK_BYTES {
                chunks.push(Chunk {
                    sha256: hex::encode(part.finalize_reset()),
                    size: part_size,
                });
                part_size = 0;
            }
        }
    }
    if part_size > 0 {
        chunks.push(Chunk {
            sha256: hex::encode(part.finalize()),
            size: part_size,
        });
    }
    if total != metadata.len() {
        return Err("Global mod changed while reading".into());
    }
    let file = ModFile {
        name,
        size: total,
        sha1: hex::encode(sha1.finalize()),
        sha256: hex::encode(sha256.finalize()),
        chunks,
    };
    Ok(file)
}
/// Cheap: sizes and modification times of every shared file and folder were
/// stamped before the snapshot hashed them, so any later edit (even one made
/// while hashing) differs here without reading the files again.
pub(super) fn check_snapshot(
    store: &InstanceStore,
    name: &str,
    expected: &Snapshot,
    control: &DownloadControl,
) -> Result<(), String> {
    control.check()?;
    let doc = store.load(name).map_err(|e| e.to_string())?;
    if doc.revision() != expected.revision
        || load_binding(&expected.root)? != expected.binding
        || tree_stamp(&expected.root)? != expected.tree
        || super::content::revision(&expected.root)? != expected.content_revision
    {
        return Err("The local instance changed; refresh before updating Global".into());
    }
    Ok(())
}
fn tree_stamp(root: &Path) -> Result<Vec<(String, u64, u128, bool)>, String> {
    let mut stamps = folder_stamp(root, "mods")?;
    stamps.extend(folder_stamp(root, "resourcepacks")?);
    for folder in super::pack::ROOTS {
        stamps.extend(folder_stamp(root, folder)?);
    }
    Ok(stamps)
}
fn folder_stamp(root: &Path, folder: &str) -> Result<Vec<(String, u64, u128, bool)>, String> {
    let mods = safe_relative(root, folder)?;
    if !mods.exists() {
        return Ok(vec![]);
    }
    let mut pending = vec![(mods, folder.to_owned(), 0)];
    let mut queued = 1;
    let mut result = vec![];
    while let Some((path, relative, depth)) = pending.pop() {
        if depth > 16 || result.len() > super::pack::MAX_ENTRIES {
            return Err("Mods directory exceeds Global limits".into());
        }
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("Global cannot follow symbolic links in mods".into());
        }
        let time = metadata
            .modified()
            .map_err(|e| e.to_string())?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        result.push((relative.clone(), metadata.len(), time, metadata.is_dir()));
        if metadata.is_dir() {
            for entry in fs::read_dir(&path).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "Invalid mod filename")?;
                queued += 1;
                if queued > super::pack::MAX_ENTRIES {
                    return Err("Shared directory exceeds Global limits".into());
                }
                pending.push((
                    safe_relative(&path, &name)?,
                    format!("{relative}/{name}"),
                    depth + 1,
                ));
            }
        }
    }
    result.sort();
    Ok(result)
}
pub fn recover_instance(store: &InstanceStore, name: &str) -> Result<(), String> {
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    recover(&store.directory(name).map_err(|e| e.to_string())?)
}
/// Test fixtures only: updates stage changed files instead of copying folders.
#[cfg(test)]
pub(super) fn copy_tree(
    source: &Path,
    target: &Path,
    control: &DownloadControl,
) -> Result<(), String> {
    if !source.exists() {
        fs::create_dir_all(target).map_err(|e| e.to_string())?;
        return Ok(());
    }
    use std::io::Write;
    let mut pending = vec![(source.to_path_buf(), target.to_path_buf(), 0)];
    let mut queued = 1;
    let mut count = 0;
    let mut bytes = 0u64;
    while let Some((source, target, depth)) = pending.pop() {
        control.check()?;
        if depth > 16 {
            return Err("Mods directory nesting is too deep".into());
        }
        let metadata = fs::symlink_metadata(&source).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("Global cannot replace a mods directory containing symbolic links".into());
        }
        if metadata.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            for entry in fs::read_dir(&source).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "Invalid mods directory entry")?;
                let source = safe_relative(&source, &name)?;
                let target = safe_relative(&target, &name)?;
                queued += 1;
                if queued > super::pack::MAX_ENTRIES {
                    return Err("Shared directory exceeds Global copy limits".into());
                }
                pending.push((source, target, depth + 1));
            }
        } else if metadata.is_file() {
            count += 1;
            bytes = bytes
                .checked_add(metadata.len())
                .ok_or("Mods directory too large")?;
            if count > super::pack::MAX_ENTRIES
                || metadata.len() > MAX_MOD_BYTES
                || bytes > 16 * 1024 * 1024 * 1024
            {
                return Err("Mods directory exceeds Global copy limits".into());
            }
            let mut input = File::open(&source).map_err(|e| e.to_string())?;
            let mut output = File::create(&target).map_err(|e| e.to_string())?;
            let mut buffer = [0; 64 * 1024];
            let mut size = 0;
            loop {
                control.check()?;
                let count = input.read(&mut buffer).map_err(|e| e.to_string())?;
                if count == 0 {
                    break;
                }
                size += count as u64;
                if size > metadata.len() {
                    return Err("Local mod file changed".into());
                }
                output
                    .write_all(&buffer[..count])
                    .map_err(|e| e.to_string())?;
            }
            if size != metadata.len() {
                return Err("Local mod file changed".into());
            }
            output.sync_all().map_err(|e| e.to_string())?;
        } else {
            return Err("Unsupported file in mods directory".into());
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u32,
    stage: String,
    backup: String,
    had_mods: bool,
    new_binding: Binding,
    #[serde(default)]
    components: Vec<(String, bool)>,
    /// Incremental updates: root-relative files put from the stage or removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<files::Change>,
}
fn transaction_path(root: &Path, name: &str, kind: &str) -> Result<PathBuf, String> {
    if !name.starts_with(&format!(".noxmera-global-{kind}-")) || name.len() > 100 {
        return Err("Invalid Global recovery directory".into());
    }
    crate::storage::validate_portable_name(name)?;
    safe_relative(root, name)
}
pub(super) fn recover(root: &Path) -> Result<(), String> {
    let journal_path = safe_relative(root, JOURNAL)?;
    let Some(bytes) = instance_files::read(&journal_path, LIMIT)? else {
        return Ok(());
    };
    let value: Journal =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Global recovery journal")?;
    if value.schema != SCHEMA {
        return Err("Unknown Global recovery journal".into());
    }
    value.new_binding.validate()?;
    let stage = transaction_path(root, &value.stage, "stage")?;
    let backup = transaction_path(root, &value.backup, "backup")?;
    let mods = safe_relative(root, "mods")?;
    if !value.files.is_empty() {
        return files::recover(root, &journal_path, &stage, &backup, &value);
    }
    if !value.components.is_empty() {
        return recover_components(root, &journal_path, &stage, &backup, &value);
    }
    if load_binding(root)?.as_ref() != Some(&value.new_binding) {
        if backup.exists() {
            if mods.exists() {
                let rescued = stage.join("interrupted-mods");
                if rescued.exists() {
                    return Err("Global recovery requires reviewing interrupted mods".into());
                }
                fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
                fs::rename(&mods, &rescued).map_err(|e| e.to_string())?;
            }
            fs::rename(&backup, &mods).map_err(|e| e.to_string())?;
        } else if !value.had_mods && mods.exists() {
            let rescued = stage.join("interrupted-mods");
            fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
            if !rescued.exists() {
                fs::rename(&mods, rescued).map_err(|e| e.to_string())?;
            }
        }
        // Keep an interrupted replacement for inspection; never discard edits
        // that could have been made while the process was down.
    } else {
        if backup.exists() {
            fs::remove_dir_all(&backup).map_err(|e| e.to_string())?;
        }
        if stage.exists() {
            fs::remove_dir_all(&stage).map_err(|e| e.to_string())?;
        }
    }
    fs::remove_file(journal_path).map_err(|e| e.to_string())?;
    Ok(())
}
fn content_component(name: &str) -> Result<(), String> {
    if !["mods", "resourcepacks", "servers.dat", "options.txt"].contains(&name)
        && !super::pack::ROOTS.contains(&name)
    {
        return Err("Invalid Global transaction component".into());
    }
    Ok(())
}
fn recover_components(
    root: &Path,
    journal_path: &Path,
    stage: &Path,
    backup: &Path,
    value: &Journal,
) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for (name, _) in &value.components {
        content_component(name)?;
        if !names.insert(name) {
            return Err("Duplicate Global recovery component".into());
        }
    }
    if load_binding(root)?.as_ref() == Some(&value.new_binding) {
        if backup.exists() {
            fs::remove_dir_all(backup).map_err(|e| e.to_string())?;
        }
        if stage.exists() {
            fs::remove_dir_all(stage).map_err(|e| e.to_string())?;
        }
    } else {
        for (name, had) in value.components.iter().rev() {
            let current = safe_relative(root, name)?;
            let previous = safe_relative(backup, name)?;
            if previous.exists() || !had && current.exists() && !stage.join(name).exists() {
                if current.exists() {
                    let rescue = safe_relative(stage, &format!("interrupted-{name}"))?;
                    if rescue.exists() {
                        return Err("Global recovery requires reviewing interrupted content".into());
                    }
                    fs::create_dir_all(stage).map_err(|e| e.to_string())?;
                    fs::rename(&current, rescue).map_err(|e| e.to_string())?;
                }
                if previous.exists() {
                    fs::rename(previous, current).map_err(|e| e.to_string())?;
                }
            }
        }
        let _ = fs::remove_dir(backup);
    }
    fs::remove_file(journal_path).map_err(|e| e.to_string())?;
    Ok(())
}
