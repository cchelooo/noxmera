//! Automatic world backups before risky changes (a Global pack update, applying
//! Sync) and on request. Each backup is one ZIP per world inside the instance
//! (`.noxmera-backups/worlds`), so it follows renames and stays out of exports.
//! A world unchanged since its newest backup is not copied again, and only the
//! newest few per world are kept. Restoring first backs up the current world.
use crate::storage::{safe_relative, validate_name};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const FOLDER: &str = ".noxmera-backups/worlds";
/// Newest backups kept per world; older ones are deleted after a new one.
pub const KEEP_PER_WORLD: usize = 3;
const MAX_WORLDS: usize = 200;
const MAX_ENTRIES: usize = 500_000;
const TREE_LIMIT: u64 = 64 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Global,
    Sync,
    Manual,
    /// The world as it was right before a restore replaced it.
    Restore,
}
impl Reason {
    fn key(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Sync => "sync",
            Self::Manual => "manual",
            Self::Restore => "restore",
        }
    }
    fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "global" => Self::Global,
            "sync" => Self::Sync,
            "manual" => Self::Manual,
            "restore" => Self::Restore,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldBackup {
    /// The world folder inside `saves`.
    pub world: String,
    /// The ZIP file name inside the backups folder.
    pub file: String,
    /// Seconds since the Unix epoch.
    pub created: u64,
    pub reason: Reason,
    pub size: u64,
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn backups_dir(instance: &Path) -> Result<PathBuf, String> {
    safe_relative(instance, FOLDER)
}

/// `<seconds>_<reason>_<world>.zip`; the world keeps its folder name.
fn file_name(created: u64, reason: Reason, world: &str) -> String {
    format!("{created}_{}_{world}.zip", reason.key())
}

fn parse(file: &str, size: u64) -> Option<WorldBackup> {
    let stem = file.strip_suffix(".zip")?;
    let (created, rest) = stem.split_once('_')?;
    let (reason, world) = rest.split_once('_')?;
    Some(WorldBackup {
        world: world.to_owned(),
        file: file.to_owned(),
        created: created.parse().ok()?,
        reason: Reason::parse(reason)?,
        size,
    })
}

/// Every backup of the instance, newest first.
pub fn list_backups(instance: &Path) -> Vec<WorldBackup> {
    let Ok(folder) = backups_dir(instance) else {
        return vec![];
    };
    let mut backups: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let size = entry.metadata().ok()?.len();
            parse(&entry.file_name().into_string().ok()?, size)
        })
        .collect();
    backups.sort_by(|a, b| b.created.cmp(&a.created).then(b.file.cmp(&a.file)));
    backups
}

/// World folders (with `level.dat`) inside `saves`.
fn worlds(instance: &Path) -> Vec<(String, PathBuf)> {
    let Ok(saves) = safe_relative(instance, "saves") else {
        return vec![];
    };
    let mut found: Vec<_> = fs::read_dir(saves)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).ok()?;
            (meta.is_dir() && path.join("level.dat").is_file() && validate_name(&name).is_ok())
                .then_some((name, path))
        })
        .take(MAX_WORLDS)
        .collect();
    found.sort();
    found
}

/// Newest modification time of any file in a world (seconds), bounded.
fn newest_change(world: &Path) -> u64 {
    let mut newest = 0;
    let mut stack = vec![world.to_owned()];
    let mut seen = 0;
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                return u64::MAX;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if let Ok(modified) = meta.modified() {
                let seconds = modified
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                newest = newest.max(seconds);
            }
        }
    }
    newest
}

fn zip_world(world: &Path, target: &Path) -> Result<u64, String> {
    use zip::{CompressionMethod, write::SimpleFileOptions};
    let parent = target.parent().ok_or("Ruta de copia inválida")?;
    fs::create_dir_all(parent).map_err(err)?;
    let staged = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    let mut writer = zip::ZipWriter::new(staged.reopen().map_err(err)?);
    // Fast compression: worlds compress well and backups must not stall updates.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1))
        .large_file(true);
    let mut total = 0_u64;
    let mut entries = 0;
    let mut stack = vec![world.to_owned()];
    let mut buffer = vec![0; 256 * 1024];
    while let Some(folder) = stack.pop() {
        let mut children: Vec<_> = fs::read_dir(&folder).map_err(err)?.flatten().collect();
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            entries += 1;
            if entries > MAX_ENTRIES {
                return Err("El mundo tiene demasiados archivos para copiarlo".into());
            }
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(err)?;
            if meta.file_type().is_symlink() {
                continue;
            }
            let relative = path
                .strip_prefix(world)
                .map_err(err)?
                .to_string_lossy()
                .replace('\\', "/");
            if meta.is_dir() {
                writer
                    .add_directory(format!("{relative}/"), options)
                    .map_err(err)?;
                stack.push(path);
                continue;
            }
            // The lock only exists while a game runs; it is recreated on load.
            if relative == "session.lock" {
                continue;
            }
            total = total.saturating_add(meta.len());
            if total > TREE_LIMIT {
                return Err("El mundo supera 64 GiB".into());
            }
            writer.start_file(relative, options).map_err(err)?;
            let mut file = File::open(&path).map_err(err)?;
            loop {
                let count = file.read(&mut buffer).map_err(err)?;
                if count == 0 {
                    break;
                }
                writer.write_all(&buffer[..count]).map_err(err)?;
            }
        }
    }
    writer.finish().map_err(err)?;
    let size = staged.as_file().metadata().map_err(err)?.len();
    staged.persist(target).map_err(err)?;
    Ok(size)
}

/// Delete all but the newest [`KEEP_PER_WORLD`] backups of `world`.
fn prune(instance: &Path, world: &str) {
    let Ok(folder) = backups_dir(instance) else {
        return;
    };
    for old in list_backups(instance)
        .into_iter()
        .filter(|backup| backup.world == world)
        .skip(KEEP_PER_WORLD)
    {
        let _ = fs::remove_file(folder.join(&old.file));
    }
}

/// Back up every world changed since its newest backup. Returns the backups made.
/// The game must not be running (callers hold the instance reservation).
pub fn backup_worlds(instance: &Path, reason: Reason) -> Result<Vec<WorldBackup>, String> {
    let existing = list_backups(instance);
    let folder = backups_dir(instance)?;
    let mut made = Vec::new();
    for (name, path) in worlds(instance) {
        let latest = existing.iter().find(|backup| backup.world == name);
        if latest.is_some_and(|backup| newest_change(&path) <= backup.created) {
            continue;
        }
        made.push(backup_one(instance, &folder, &name, &path, reason)?);
    }
    if !made.is_empty() {
        log::info!(
            "World backups ({}): {} world(s), {} bytes",
            reason.key(),
            made.len(),
            made.iter().map(|b| b.size).sum::<u64>()
        );
    }
    Ok(made)
}

fn backup_one(
    instance: &Path,
    folder: &Path,
    name: &str,
    path: &Path,
    reason: Reason,
) -> Result<WorldBackup, String> {
    let mut created = now();
    // Two backups of one world in the same second get distinct names.
    while folder.join(file_name(created, reason, name)).exists() {
        created += 1;
    }
    let file = file_name(created, reason, name);
    let size = zip_world(path, &safe_relative(folder, &file)?)?;
    prune(instance, name);
    Ok(WorldBackup {
        world: name.to_owned(),
        file,
        created,
        reason,
        size,
    })
}

/// Replace a world with a backup. The current world (if any) is backed up first
/// and moved to the system Recycle Bin, so nothing is lost.
pub fn restore(instance: &Path, backup: &WorldBackup) -> Result<(), String> {
    validate_name(&backup.world)?;
    let folder = backups_dir(instance)?;
    let source = safe_relative(&folder, &backup.file)?;
    let saves = safe_relative(instance, "saves")?;
    fs::create_dir_all(&saves).map_err(err)?;
    let target = safe_relative(&saves, &backup.world)?;
    let staged = tempfile::tempdir_in(&saves).map_err(err)?;
    extract(&source, staged.path())?;
    if !staged.path().join("level.dat").is_file() {
        return Err("La copia no contiene un mundo válido".into());
    }
    if target.exists() {
        // Keep the backup being restored even if pruning would drop it.
        backup_one_unpruned(&folder, &backup.world, &target)?;
        crate::trash::move_one_to_trash(&target)?;
    }
    fs::rename(staged.keep(), &target).map_err(err)?;
    log::info!(
        "World backup restored: {} ({})",
        backup.world,
        backup.reason.key()
    );
    Ok(())
}

fn backup_one_unpruned(folder: &Path, name: &str, path: &Path) -> Result<(), String> {
    let mut created = now();
    while folder
        .join(file_name(created, Reason::Restore, name))
        .exists()
    {
        created += 1;
    }
    zip_world(
        path,
        &safe_relative(folder, &file_name(created, Reason::Restore, name))?,
    )?;
    Ok(())
}

fn extract(zip: &Path, target: &Path) -> Result<(), String> {
    let mut archive = crate::mods::archive(zip)?;
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let mut item = archive.by_index(index).map_err(err)?;
        let relative = item
            .enclosed_name()
            .ok_or("Ruta insegura dentro de la copia")?
            .to_string_lossy()
            .replace('\\', "/");
        let path = safe_relative(target, relative.trim_end_matches('/'))?;
        if item.is_dir() {
            fs::create_dir_all(path).map_err(err)?;
            continue;
        }
        total = total.checked_add(item.size()).ok_or("Tamaño inválido")?;
        if total > TREE_LIMIT {
            return Err("La copia supera 64 GiB".into());
        }
        fs::create_dir_all(path.parent().ok_or("Ruta inválida")?).map_err(err)?;
        let mut out = File::create(path).map_err(err)?;
        let size = item.size();
        let copied = std::io::copy(&mut (&mut item).take(size + 1), &mut out).map_err(err)?;
        if copied != size {
            return Err("Copia con tamaño incorrecto".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(instance: &Path, name: &str, data: &[u8]) {
        let path = instance.join("saves").join(name);
        fs::create_dir_all(path.join("region")).unwrap();
        fs::write(path.join("level.dat"), b"level").unwrap();
        fs::write(path.join("region/r.0.0.mca"), data).unwrap();
        fs::write(path.join("session.lock"), b"lock").unwrap();
    }

    #[test]
    fn backups_skip_unchanged_worlds_and_keep_the_newest_few() {
        let instance = tempfile::tempdir().unwrap();
        world(instance.path(), "Survival", b"chunks");
        world(instance.path(), "Creative", b"blocks");
        fs::create_dir_all(instance.path().join("saves/not a world")).unwrap();
        let made = backup_worlds(instance.path(), Reason::Global).unwrap();
        assert_eq!(made.len(), 2);
        assert!(
            backup_worlds(instance.path(), Reason::Sync)
                .unwrap()
                .is_empty(),
            "unchanged"
        );
        // Changes after the newest backup make a new one; only KEEP_PER_WORLD stay.
        for round in 0..(KEEP_PER_WORLD + 2) {
            let latest = list_backups(instance.path())[0].created;
            let file = instance.path().join("saves/Survival/region/r.0.0.mca");
            fs::write(&file, format!("round {round}")).unwrap();
            File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(latest + 1))
                .unwrap();
            assert_eq!(
                backup_worlds(instance.path(), Reason::Manual)
                    .unwrap()
                    .len(),
                1
            );
        }
        let survival: Vec<_> = list_backups(instance.path())
            .into_iter()
            .filter(|b| b.world == "Survival")
            .collect();
        assert_eq!(survival.len(), KEEP_PER_WORLD);
        assert!(survival.iter().all(|b| b.reason == Reason::Manual));
    }

    #[test]
    fn restore_replaces_the_world_and_keeps_the_current_one() {
        let instance = tempfile::tempdir().unwrap();
        world(instance.path(), "Survival", b"before update");
        let backup = backup_worlds(instance.path(), Reason::Global)
            .unwrap()
            .remove(0);
        // The update breaks the world.
        fs::write(
            instance.path().join("saves/Survival/region/r.0.0.mca"),
            b"broken",
        )
        .unwrap();
        restore(instance.path(), &backup).unwrap();
        let world = instance.path().join("saves/Survival");
        assert_eq!(
            fs::read(world.join("region/r.0.0.mca")).unwrap(),
            b"before update"
        );
        assert!(!world.join("session.lock").exists());
        let backups = list_backups(instance.path());
        assert!(
            backups.iter().any(|b| b.reason == Reason::Restore),
            "current saved first"
        );
        // The replaced world went to the system Recycle Bin.
        assert!(!instance.path().join(".noxmera-trash").exists());
        assert!(list_backups(tempfile::tempdir().unwrap().path()).is_empty());
    }
}
