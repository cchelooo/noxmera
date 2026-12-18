//! Incremental Global updates. Only new or changed files are staged; the
//! commit moves them in one by one and backs up just the files it replaces or
//! removes, so a one-mod update no longer copies the whole instance.
use super::*;

/// A root-relative shared file, put from the stage or removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::global) struct Change {
    pub path: String,
    pub put: bool,
}
impl Change {
    pub fn put(path: String) -> Self {
        Self { path, put: true }
    }
    pub fn remove(path: String) -> Self {
        Self { path, put: false }
    }
}

fn check(change: &Change) -> Result<(), String> {
    let first = change.path.split('/').next().unwrap_or_default();
    content_component(first)?;
    if change.path.len() > 1024 {
        return Err("Invalid Global transaction file".into());
    }
    Ok(())
}

/// Moves `root/relative` to `backup/relative`, if it exists. Only regular
/// files: a folder or link at a shared file's path is never replaced.
fn set_aside(root: &Path, backup: &Path, relative: &str) -> Result<(), String> {
    let current = safe_relative(root, relative)?;
    match fs::symlink_metadata(&current) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(format!(
                "Global cannot replace a folder or link: {relative}"
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    let previous = safe_relative(backup, relative)?;
    if previous.exists() {
        return Err(format!("Duplicate Global change: {relative}"));
    }
    if let Some(parent) = previous.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::rename(current, previous).map_err(|e| e.to_string())
}

/// What a commit leaves behind: the new receipt and, if it moves, the loader version.
pub(in crate::global) struct Outcome {
    pub binding: Binding,
    pub loader_version: Option<String>,
}
impl From<Binding> for Outcome {
    fn from(binding: Binding) -> Self {
        Self {
            binding,
            loader_version: None,
        }
    }
}

pub(in crate::global) fn commit(
    store: &InstanceStore,
    name: &str,
    expected: &Snapshot,
    staging: tempfile::TempDir,
    changes: Vec<Change>,
    outcome: impl Into<Outcome>,
    control: &DownloadControl,
) -> Result<(), String> {
    let Outcome {
        binding: new_binding,
        loader_version,
    } = outcome.into();
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    check_snapshot(store, name, expected, control)?;
    let root = &expected.root;
    for change in &changes {
        check(change)?;
    }
    // The loader goes right before the receipt: if the launcher dies in between,
    // the old receipt makes the next launch repeat the update.
    let finish = || {
        let Some(version) = loader_version.as_deref() else {
            return save_binding(root, &new_binding);
        };
        store
            .set_loader_version_locked(name, Some(version))
            .map_err(|e| e.to_string())?;
        save_binding(root, &new_binding).inspect_err(|_| {
            let previous = expected.manifest.loader_version.as_deref();
            let _ = store.set_loader_version_locked(name, previous);
        })
    };
    if changes.is_empty() {
        return finish();
    }
    let stage_name = staging
        .path()
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("Invalid Global staging directory")?
        .to_owned();
    transaction_path(root, &stage_name, "stage")?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| "Could not prepare Global transaction")?;
    let backup_name = format!(".noxmera-global-backup-{}", hex::encode(random));
    let backup = transaction_path(root, &backup_name, "backup")?;
    let journal = Journal {
        schema: SCHEMA,
        stage: stage_name,
        backup: backup_name,
        had_mods: false,
        new_binding: new_binding.clone(),
        components: vec![],
        files: changes,
    };
    instance_files::replace(
        &safe_relative(root, JOURNAL)?,
        &serde_json::to_vec(&journal).map_err(|_| "Invalid Global journal")?,
        None,
        LIMIT,
    )?;
    let stage = staging.keep();
    let result = (|| {
        fs::create_dir(&backup).map_err(|e| e.to_string())?;
        // Removals first: a case-only rename on Windows frees the name for its put.
        for change in journal.files.iter().filter(|change| !change.put) {
            set_aside(root, &backup, &change.path)?;
        }
        for change in journal.files.iter().filter(|change| change.put) {
            set_aside(root, &backup, &change.path)?;
            let target = safe_relative(root, &change.path)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::rename(safe_relative(&stage, &change.path)?, target).map_err(|e| e.to_string())?;
        }
        finish()
    })();
    if let Err(error) = result {
        super::recover(root).map_err(|recovery| format!("{error}. Global recovery: {recovery}"))?;
        return Err(error);
    }
    // Cleanup is recoverable; the new receipt is already committed.
    let _ = super::recover(root);
    Ok(())
}

/// Committed (receipt matches): drop backup and stage. Otherwise undo puts,
/// then removals, newest first. A put already in place goes back to the stage
/// under `.interrupted/` instead of being deleted.
pub(super) fn recover(
    root: &Path,
    journal_path: &Path,
    stage: &Path,
    backup: &Path,
    value: &Journal,
) -> Result<(), String> {
    for change in &value.files {
        check(change)?;
    }
    if load_binding(root)?.as_ref() == Some(&value.new_binding) {
        if backup.exists() {
            fs::remove_dir_all(backup).map_err(|e| e.to_string())?;
        }
        if stage.exists() {
            fs::remove_dir_all(stage).map_err(|e| e.to_string())?;
        }
    } else {
        let mut rescued = false;
        let mut kept = false;
        let puts = value.files.iter().filter(|change| change.put).rev();
        let removals = value.files.iter().filter(|change| !change.put).rev();
        for change in puts.chain(removals) {
            let current = safe_relative(root, &change.path)?;
            let previous = safe_relative(backup, &change.path)?;
            if change.put && !safe_relative(stage, &change.path)?.exists() && current.exists() {
                let rescue = safe_relative(stage, &format!(".interrupted/{}", change.path))?;
                if rescue.exists() {
                    return Err("Global recovery requires reviewing interrupted files".into());
                }
                if let Some(parent) = rescue.parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                fs::rename(&current, rescue).map_err(|e| e.to_string())?;
                rescued = true;
            }
            if previous.exists() {
                if current.exists() {
                    kept = true;
                    continue;
                }
                if let Some(parent) = current.parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                fs::rename(previous, current).map_err(|e| e.to_string())?;
            }
        }
        if !kept && backup.exists() {
            fs::remove_dir_all(backup).map_err(|e| e.to_string())?;
        }
        if !rescued && stage.exists() {
            fs::remove_dir_all(stage).map_err(|e| e.to_string())?;
        }
    }
    fs::remove_file(journal_path).map_err(|e| e.to_string())?;
    Ok(())
}
