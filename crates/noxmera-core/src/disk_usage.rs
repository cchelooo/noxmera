//! Disk usage of each instance for Settings → Storage. Read-only, except for
//! removing rotated game logs (`logs/*.log.gz`), which Minecraft recreates and
//! nothing in the launcher reads.
use crate::InstanceStore;
use std::{fs, path::Path};

/// Files counted across all instances before giving up (keeps the walk bounded).
const MAX_FILES: usize = 5_000_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceUsage {
    pub name: String,
    /// `saves/`
    pub worlds: u64,
    /// `mods/`
    pub mods: u64,
    /// `resourcepacks/`, `shaderpacks/`
    pub packs: u64,
    /// `screenshots/`
    pub screenshots: u64,
    /// `logs/`, `crash-reports/`
    pub logs: u64,
    /// Everything else (configs, launcher files, schematics…).
    pub other: u64,
    /// Bytes of rotated logs that [`clear_old_logs`] would remove.
    pub old_logs: u64,
}
impl InstanceUsage {
    pub fn total(&self) -> u64 {
        self.worlds + self.mods + self.packs + self.screenshots + self.logs + self.other
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub files: usize,
    pub bytes: u64,
}

fn is_old_log(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".log.gz")
}

/// Size of a file or directory tree, without following links.
fn size(path: &Path, budget: &mut usize) -> Result<u64, String> {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_file() {
            *budget = budget
                .checked_sub(1)
                .ok_or("Too many files to measure the instances")?;
            total += metadata.len();
        } else if metadata.is_dir() {
            // A folder that disappears or cannot be read is simply not counted.
            if let Ok(items) = fs::read_dir(&path) {
                pending.extend(items.flatten().map(|item| item.path()));
            }
        }
    }
    Ok(total)
}

fn measure(name: String, directory: &Path, budget: &mut usize) -> Result<InstanceUsage, String> {
    let mut usage = InstanceUsage {
        name,
        ..Default::default()
    };
    let Ok(items) = fs::read_dir(directory) else {
        return Ok(usage);
    };
    for item in items.flatten() {
        let path = item.path();
        let bytes = size(&path, budget)?;
        let entry = item.file_name().to_string_lossy().to_ascii_lowercase();
        let slot = match entry.as_str() {
            "saves" => &mut usage.worlds,
            "mods" => &mut usage.mods,
            "resourcepacks" | "shaderpacks" => &mut usage.packs,
            "screenshots" => &mut usage.screenshots,
            "logs" | "crash-reports" => &mut usage.logs,
            _ => &mut usage.other,
        };
        *slot += bytes;
        #[cfg(feature = "network")]
        if entry == crate::mods::CHANGES {
            *slot -= crate::last_good::shared_bytes(directory).min(*slot);
        }
        if entry == "logs"
            && let Ok(logs) = fs::read_dir(&path)
        {
            for log in logs.flatten() {
                if is_old_log(&log.file_name().to_string_lossy())
                    && let Ok(meta) = fs::symlink_metadata(log.path())
                    && meta.is_file()
                {
                    usage.old_logs += meta.len();
                }
            }
        }
    }
    Ok(usage)
}

/// Every instance's usage, largest first. Unreadable instances count as empty.
pub fn instances(store: &InstanceStore) -> Result<Vec<InstanceUsage>, String> {
    let mut budget = MAX_FILES;
    let mut result = Vec::new();
    for name in store.names().map_err(|e| e.to_string())? {
        let Ok(directory) = store.directory(&name) else {
            continue;
        };
        result.push(measure(name, &directory, &mut budget)?);
    }
    result.sort_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.name.cmp(&b.name)));
    Ok(result)
}

/// Remove rotated logs (`logs/*.log.gz`) of every instance. `latest.log`,
/// `debug.log` and crash reports stay. Files that cannot be removed are skipped.
pub fn clear_old_logs(store: &InstanceStore) -> Result<Removed, String> {
    let mut removed = Removed::default();
    for name in store.names().map_err(|e| e.to_string())? {
        let Ok(directory) = store.directory(&name) else {
            continue;
        };
        let Ok(logs) = fs::read_dir(directory.join("logs")) else {
            continue;
        };
        for log in logs.flatten() {
            if !is_old_log(&log.file_name().to_string_lossy()) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(log.path()) else {
                continue;
            };
            if meta.is_file() && fs::remove_file(log.path()).is_ok() {
                removed.files += 1;
                removed.bytes += meta.len();
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, LauncherPaths};

    #[test]
    fn instances_are_measured_by_folder_and_only_rotated_logs_are_cleared() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        for name in ["small", "big"] {
            store
                .create(&Instance::new(name.into(), "1.21.1".into()))
                .unwrap();
        }
        let big = store.directory("big").unwrap();
        let write = |relative: &str, bytes: usize| {
            let path = big.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![0u8; bytes]).unwrap();
        };
        write("saves/World/level.dat", 1000);
        write("saves/World/region/r.0.0.mca", 4000);
        write("mods/a.jar", 300);
        write("resourcepacks/p.zip", 200);
        write("shaderpacks/s.zip", 100);
        write("screenshots/s.png", 50);
        write("logs/latest.log", 20);
        write("logs/2026-11-19-1.log.gz", 30);
        write("crash-reports/c.txt", 10);
        write("config/x.json", 5);
        let usage = instances(&store).unwrap();
        assert_eq!(usage[0].name, "big");
        let big_usage = &usage[0];
        assert_eq!(
            (
                big_usage.worlds,
                big_usage.mods,
                big_usage.packs,
                big_usage.screenshots,
                big_usage.logs,
                big_usage.old_logs
            ),
            (5000, 300, 300, 50, 60, 30)
        );
        // `other` holds the config plus the launcher's own instance files.
        assert!(big_usage.other >= 5);
        assert_eq!(
            big_usage.total(),
            5000 + 300 + 300 + 50 + 60 + big_usage.other
        );
        assert!(usage[1].total() < big_usage.total());

        let removed = clear_old_logs(&store).unwrap();
        assert_eq!(
            removed,
            Removed {
                files: 1,
                bytes: 30
            }
        );
        assert!(big.join("logs/latest.log").is_file());
        assert!(big.join("crash-reports/c.txt").is_file());
        assert!(!big.join("logs/2026-11-19-1.log.gz").exists());
        assert_eq!(instances(&store).unwrap()[0].old_logs, 0);
    }
}
