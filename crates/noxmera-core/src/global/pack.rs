//! Explicit modpack folders, never a copy of the instance or the player's worlds.
use super::{MAX_PACK_BYTES, ModFile, local};
use crate::{
    mod_catalog::DownloadControl,
    storage::{safe_relative, validate_portable_name},
};
use std::{collections::BTreeMap, fs, path::Path};

pub(super) const ROOTS: &[&str] = &[
    "config",
    "defaultconfigs",
    "kubejs",
    "scripts",
    "datapacks",
    "global_packs",
    "openloader",
    "paxi",
    "resources",
    "patchouli_books",
    "fancymenu_data",
    "shaderpacks",
];
// Large packs (Craftoria: ~5k config/script files) fit with room to spare. Entries
// count files and folders; every walk (scan, stamps, staging copies) shares them.
pub(super) const MAX_FILES: usize = 16_384;
pub(super) const MAX_ENTRIES: usize = 40_000;
fn private(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    lower.starts_with('.')
        || lower.starts_with("noxmera-")
        || [
            "accounts.json",
            "credentials.json",
            "tokens.json",
            "session.lock",
        ]
        .contains(&lower.as_str())
}

pub(super) fn path(name: &str) -> Result<(), String> {
    let parts: Vec<_> = name.split('/').collect();
    if name.len() > 512 || parts.len() < 2 || parts.len() > 17 || !ROOTS.contains(&parts[0]) {
        return Err(format!("Invalid shared modpack path: {name}"));
    }
    for part in parts {
        validate_portable_name(part)?;
        if private(part) {
            return Err(format!("Private or temporary modpack path: {name}"));
        }
    }
    Ok(())
}

pub(super) fn validate(files: &[ModFile], mut total: u64) -> Result<(), String> {
    if files.len() > MAX_FILES {
        return Err("Too many shared modpack files".into());
    }
    let mut names = BTreeMap::new();
    for file in files {
        path(&file.name)?;
        file.validate_chunks(true)?;
        // Include directories: reject file/folder and case collisions on Windows.
        let parts: Vec<_> = file.name.split('/').collect();
        for index in 1..=parts.len() {
            let name = parts[..index].join("/");
            let key = name.to_lowercase();
            let directory = index < parts.len();
            if let Some((old, was_directory)) = names.get(&key) {
                if old != &name || !directory || !was_directory {
                    return Err(format!("Conflicting shared modpack paths: {}", file.name));
                }
            } else {
                names.insert(key, (name, directory));
            }
        }
        total = total
            .checked_add(file.size)
            .filter(|n| *n <= MAX_PACK_BYTES)
            .ok_or("Global instance exceeds 8 GiB")?;
    }
    Ok(())
}

pub(super) fn scan(root: &Path, control: &DownloadControl) -> Result<Vec<ModFile>, String> {
    scan_indexed(root, control, &mut local::HashIndex::empty())
}
/// `index` reuses hashes of files unchanged since the last snapshot.
pub(super) fn scan_indexed(
    root: &Path,
    control: &DownloadControl,
    index: &mut local::HashIndex,
) -> Result<Vec<ModFile>, String> {
    let mut files = vec![];
    let mut pending = vec![];
    for folder in ROOTS {
        let target = safe_relative(root, folder)?;
        if target.exists() {
            pending.push((target, folder.to_string(), 0));
        }
    }
    let mut entries = 0;
    let mut queued = pending.len();
    let mut total = 0u64;
    while let Some((target, name, depth)) = pending.pop() {
        control.check()?;
        entries += 1;
        if depth > 16 || entries > MAX_ENTRIES {
            return Err("Shared modpack folders exceed limits".into());
        }
        let metadata = fs::symlink_metadata(&target).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err(format!("Global cannot follow modpack links: {name}"));
        }
        if metadata.is_dir() {
            for entry in fs::read_dir(&target).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let child = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "Invalid modpack filename")?;
                let relative = format!("{name}/{child}");
                // Never offer hidden/private/temporary files for publication.
                if private(&child) {
                    continue;
                }
                path(&relative)?;
                queued += 1;
                if queued > MAX_ENTRIES {
                    return Err("Shared modpack folders exceed limits".into());
                }
                pending.push((safe_relative(&target, &child)?, relative, depth + 1));
            }
        } else if metadata.is_file() {
            if files.len() >= MAX_FILES {
                return Err("Too many shared modpack files".into());
            }
            total = total
                .checked_add(metadata.len())
                .filter(|n| *n <= MAX_PACK_BYTES)
                .ok_or("Global instance exceeds 8 GiB")?;
            files.push(index.file(&name, &target, name.clone(), false, control)?);
        } else {
            return Err("Global modpack files must be regular files".into());
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    validate(&files, 0)?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, InstanceStore, LauncherPaths};

    #[test]
    fn paths_do_not_share_player_or_launcher_data_and_reject_collisions() {
        for name in [
            "../config/a",
            "config/../accounts.json",
            "config/tokens.json",
            "config/.hidden",
            "saves/world/level.dat",
            "options.txt",
            "instance.json",
            "config/AUX.txt",
            "config/a\\b",
            "config/file.",
        ] {
            assert!(path(name).is_err(), "{name}");
        }
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("data");
        fs::write(&file, b"fixture").unwrap();
        let a = local::inspect_blob(&file, "config/a".into(), &Default::default()).unwrap();
        for name in ["config/a", "config/A", "config/a/child"] {
            let mut b = a.clone();
            b.name = name.into();
            assert!(validate(&[a.clone(), b], 0).is_err());
        }
        let mut b = a.clone();
        b.name = "config/Dir/a".into();
        let mut c = a.clone();
        c.name = "config/dir/b".into();
        assert!(validate(&[b, c], 0).is_err());
        assert!(validate(&[a], MAX_PACK_BYTES).is_err());
    }

    #[test]
    fn snapshot_includes_config_scripts_and_empty_files_but_not_private_files() {
        let temp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(temp.path()));
        store
            .create(&Instance::new("Pack".into(), "1.21.1".into()))
            .unwrap();
        let root = store.directory("Pack").unwrap();
        for name in [
            "config/mod.json",
            "kubejs/server_scripts/main.js",
            "scripts/recipes.zs",
            "config/empty.txt",
            "config/accounts.json",
            "config/.cache/value",
            "saves/world/level.dat",
            "options.txt",
        ] {
            let target = root.join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, b"").unwrap();
        }
        let snapshot = super::super::snapshot(&store, "Pack", &Default::default()).unwrap();
        assert_eq!(snapshot.manifest.content.pack_files.len(), 4);
        assert!(
            snapshot
                .manifest
                .content
                .pack_files
                .iter()
                .all(|file| file.size == 0 && file.chunks.is_empty())
        );
        let cancel = DownloadControl::default();
        cancel.abort();
        assert!(scan(&root, &cancel).is_err());
        fs::write(
            root.join("kubejs/server_scripts/main.js"),
            b"concurrent edit",
        )
        .unwrap();
        assert!(local::check_snapshot(&store, "Pack", &snapshot, &Default::default()).is_err());
    }

    #[test]
    fn large_script_trees_like_craftoria_fit_and_the_cap_still_applies() {
        // Craftoria ships ~5k config/kubejs files; the old cap was 4096.
        let temp = tempfile::tempdir().unwrap();
        for i in 0..5_000 {
            let target = temp
                .path()
                .join(format!("kubejs/data/{:02}/{i}.js", i % 50));
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, b"").unwrap();
        }
        assert_eq!(scan(temp.path(), &Default::default()).unwrap().len(), 5_000);
        let one = scan(temp.path(), &Default::default()).unwrap().remove(0);
        let over = (0..=MAX_FILES)
            .map(|i| {
                let mut file = one.clone();
                file.name = format!("config/{i}.json");
                file
            })
            .collect::<Vec<_>>();
        assert!(validate(&over[..MAX_FILES], 0).is_ok());
        assert_eq!(
            validate(&over, 0).unwrap_err(),
            "Too many shared modpack files"
        );
    }

    #[test]
    #[ignore = "Requires NOXMERA_GLOBAL_PACK_ROOT; source read-only, copies only accepted files into a temporary instance"]
    fn real_modpack_with_configuration_can_be_snapshotted() {
        let source = std::path::PathBuf::from(
            std::env::var_os("NOXMERA_GLOBAL_PACK_ROOT").expect("Set NOXMERA_GLOBAL_PACK_ROOT"),
        );
        let files = scan(&source, &Default::default()).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(temp.path()));
        store
            .create(&Instance::new("Pack fixture".into(), "1.21.1".into()))
            .unwrap();
        let root = store.directory("Pack fixture").unwrap();
        fs::create_dir_all(root.join("mods")).unwrap();
        let mut mods = 0;
        for entry in fs::read_dir(source.join("mods")).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.ends_with(".jar") && !name.ends_with(".jar.disabled") {
                continue;
            }
            assert!(fs::symlink_metadata(entry.path()).unwrap().is_file());
            fs::copy(entry.path(), root.join("mods").join(name)).unwrap();
            mods += 1;
        }
        for file in &files {
            let target = safe_relative(&root, &file.name).unwrap();
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(safe_relative(&source, &file.name).unwrap(), target).unwrap();
        }
        let mut resources = 0;
        if source.join("resourcepacks").is_dir() {
            fs::create_dir_all(root.join("resourcepacks")).unwrap();
            for entry in fs::read_dir(source.join("resourcepacks")).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if !name.ends_with(".zip") {
                    continue;
                }
                assert!(fs::symlink_metadata(entry.path()).unwrap().is_file());
                fs::copy(entry.path(), root.join("resourcepacks").join(name)).unwrap();
                resources += 1;
            }
        }
        let snapshot = super::super::snapshot(&store, "Pack fixture", &Default::default()).unwrap();
        assert_eq!(snapshot.manifest.mods.len(), mods);
        assert_eq!(snapshot.manifest.content.pack_files, files);
        assert_eq!(snapshot.manifest.content.resource_packs.len(), resources);
        crate::mods::validate_global_folder(&root.join("mods")).unwrap();
        snapshot.manifest.validate().unwrap();
        println!(
            "Serialized manifest: {} bytes",
            serde_json::to_vec(&snapshot.manifest).unwrap().len()
        );
        println!(
            "Read-only real pack: {mods} mods, {resources} resource ZIPs, {} configuration/script/pack files, {} bytes of shared data; no network or Java",
            files.len(),
            snapshot
                .manifest
                .mods
                .iter()
                .chain(&snapshot.manifest.content.resource_packs)
                .chain(&files)
                .map(|f| f.size)
                .sum::<u64>()
        );
    }
}
