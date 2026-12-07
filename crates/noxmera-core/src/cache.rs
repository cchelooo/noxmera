//! Download caches: verified copies of mods/packs (`cache/content`) and Global
//! chunks and icons (`cache/global`). Everything here can be downloaded again,
//! so the oldest files are removed once the configured limit is exceeded.
//! Reuse refreshes a file's modification time, which orders the cleanup.
use crate::{LauncherPaths, storage::safe_relative};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Cache folders under the launcher root.
pub const FOLDERS: [&str; 2] = ["cache/content", "cache/global"];
/// Limits offered in Settings, in MiB; 0 means no automatic cleanup.
pub const LIMITS_MB: [u64; 5] = [1024, 2048, 5120, 10240, 0];
pub const DEFAULT_LIMIT_MB: u64 = 2048;
/// Files this recent may belong to a download or install still running.
const RECENT: Duration = Duration::from_secs(30 * 60);
const MAX_FILES: usize = 1_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub content: u64,
    pub global: u64,
    pub files: usize,
}
impl Usage {
    pub fn total(&self) -> u64 {
        self.content + self.global
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub files: usize,
    pub bytes: u64,
    /// Recent files left in place (possibly in use).
    pub kept: usize,
}

struct Entry {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}
fn entries(paths: &LauncherPaths, folder: &str) -> Result<Vec<Entry>, String> {
    let root = safe_relative(paths.root(), folder)?;
    let mut found = Vec::new();
    let mut pending = vec![(root, 0)];
    while let Some((directory, depth)) = pending.pop() {
        let items = match fs::read_dir(&directory) {
            Ok(items) => items,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.to_string()),
        };
        for item in items {
            let item = item.map_err(|e| e.to_string())?;
            let Ok(metadata) = fs::symlink_metadata(item.path()) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() && depth < 4 {
                pending.push((item.path(), depth + 1));
            } else if metadata.is_file() {
                found.push(Entry {
                    path: item.path(),
                    size: metadata.len(),
                    modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                });
                if found.len() > MAX_FILES {
                    return Err("Too many cached files".into());
                }
            }
        }
    }
    Ok(found)
}
pub fn usage(paths: &LauncherPaths) -> Result<Usage, String> {
    let content = entries(paths, FOLDERS[0])?;
    let global = entries(paths, FOLDERS[1])?;
    Ok(Usage {
        content: content.iter().map(|e| e.size).sum(),
        global: global.iter().map(|e| e.size).sum(),
        files: content.len() + global.len(),
    })
}
fn remove(entries: impl IntoIterator<Item = Entry>, now: SystemTime) -> Removed {
    let mut removed = Removed::default();
    for entry in entries {
        if now.duration_since(entry.modified).unwrap_or_default() < RECENT {
            removed.kept += 1;
            continue;
        }
        if fs::remove_file(&entry.path).is_ok() {
            removed.files += 1;
            removed.bytes += entry.size;
            if let Some(parent) = entry.path.parent() {
                // Only empty two-character shard folders go away.
                let _ = fs::remove_dir(parent);
            }
        }
    }
    removed
}
/// Removes least recently used files until both caches fit in `limit` bytes.
pub fn prune(paths: &LauncherPaths, limit: u64) -> Result<Removed, String> {
    let mut all = entries(paths, FOLDERS[0])?;
    all.extend(entries(paths, FOLDERS[1])?);
    let mut total: u64 = all.iter().map(|e| e.size).sum();
    if total <= limit {
        return Ok(Removed::default());
    }
    all.sort_by_key(|e| e.modified);
    let now = SystemTime::now();
    let mut selected = Vec::new();
    for entry in all {
        if total <= limit {
            break;
        }
        if now.duration_since(entry.modified).unwrap_or_default() >= RECENT {
            total = total.saturating_sub(entry.size);
            selected.push(entry);
        }
    }
    Ok(remove(selected, now))
}
/// Prune with the limit chosen in Settings (none when unlimited).
pub fn prune_to_limit(paths: &LauncherPaths) -> Result<Removed, String> {
    let limit = crate::launcher_settings::LauncherSettings::load(paths.root())
        .map(|s| s.cache_limit_mb)
        .unwrap_or(DEFAULT_LIMIT_MB);
    if limit == 0 {
        return Ok(Removed::default());
    }
    let removed = prune(paths, limit * 1024 * 1024)?;
    if removed.files > 0 {
        log::info!(
            "Cache: removed {} files ({} bytes) over the {limit} MiB limit; {} recent kept",
            removed.files,
            removed.bytes,
            removed.kept
        );
    }
    Ok(removed)
}
/// Removes every cached file except recent ones.
pub fn clear(paths: &LauncherPaths) -> Result<Removed, String> {
    let mut all = entries(paths, FOLDERS[0])?;
    all.extend(entries(paths, FOLDERS[1])?);
    let removed = remove(all, SystemTime::now());
    log::info!(
        "Cache: cleared {} files ({} bytes); {} recent kept",
        removed.files,
        removed.bytes,
        removed.kept
    );
    Ok(removed)
}
/// After new cache files: prune in the background, at most every five minutes.
pub(crate) fn prune_later(paths: &LauncherPaths) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let last = LAST.load(Ordering::Relaxed);
    if now.saturating_sub(last) < 300
        || LAST
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    let paths = paths.clone();
    let _ = std::thread::Builder::new()
        .name("cache-prune".into())
        .spawn(move || {
            if let Err(error) = prune_to_limit(&paths) {
                log::warn!("Cache: cleanup failed: {error}");
            }
        });
}
/// Marks a cached file as just used (best effort), so cleanup keeps it longer.
pub(crate) fn touch(path: &Path) {
    if let Ok(file) = fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write(paths: &LauncherPaths, relative: &str, size: usize, age: Duration) -> PathBuf {
        let path = paths.root().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![1; size]).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
        path
    }
    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn prune_removes_oldest_files_and_keeps_recent_ones() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let oldest = write(&paths, "cache/content/aa/old", 400, HOUR * 5);
        let middle = write(&paths, "cache/global/chunks/bb/mid", 400, HOUR * 3);
        let used = write(&paths, "cache/content/cc/used", 400, HOUR * 4);
        let recent = write(
            &paths,
            "cache/global/chunks/dd/new",
            400,
            Duration::from_secs(60),
        );
        // Reuse makes an old file the newest one.
        touch(&used);
        let other = write(&paths, "instances/keep/file", 4000, HOUR * 10);
        assert_eq!(
            usage(&paths).unwrap(),
            Usage {
                content: 800,
                global: 800,
                files: 4
            }
        );
        let removed = prune(&paths, 1000).unwrap();
        assert_eq!((removed.files, removed.bytes), (2, 800));
        assert!(!oldest.exists() && !middle.exists());
        assert!(used.exists() && recent.exists() && other.exists());
        // Empty shard folders are removed with their last file.
        assert!(!paths.root().join("cache/content/aa").exists());
        // Under the limit nothing happens.
        assert_eq!(prune(&paths, 1000).unwrap(), Removed::default());
    }

    #[test]
    fn clear_empties_both_caches_except_files_in_use() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        write(&paths, "cache/content/aa/old", 10, HOUR);
        write(&paths, "cache/global/icons/x.png", 10, HOUR);
        let recent = write(&paths, "cache/global/chunks/dd/new", 10, Duration::ZERO);
        let removed = clear(&paths).unwrap();
        assert_eq!((removed.files, removed.kept), (2, 1));
        assert!(recent.exists());
        assert_eq!(usage(&paths).unwrap().files, 1);
        // Missing caches are simply empty.
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            usage(&LauncherPaths::new(empty.path())).unwrap(),
            Usage::default()
        );
    }

    #[test]
    fn settings_limit_drives_automatic_pruning() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        write(&paths, "cache/content/aa/big", 3 * 1024 * 1024, HOUR);
        let mut settings = crate::launcher_settings::LauncherSettings::default();
        assert_eq!(settings.cache_limit_mb, DEFAULT_LIMIT_MB);
        settings.cache_limit_mb = 0;
        settings.save(paths.root()).unwrap();
        assert_eq!(prune_to_limit(&paths).unwrap().files, 0);
        settings.cache_limit_mb = 1024;
        settings.save(paths.root()).unwrap();
        assert_eq!(prune_to_limit(&paths).unwrap().files, 0);
        settings.cache_limit_mb = 3;
        assert!(settings.save(paths.root()).is_err());
    }
}
