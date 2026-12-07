//! New modpacks inherit shared options after extracting their own defaults.
use super::*;
const PENDING: &str = ".noxmera-minecraft-settings.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    minecraft: String,
    profile: SharedSettings,
}

fn current_options(path: &Path) -> Result<Option<Vec<u8>>, String> {
    reject_symlink(path)?;
    match fs::symlink_metadata(path) {
        Ok(_) => read_bounded(path).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
fn text(bytes: &Option<Vec<u8>>) -> Result<&str, String> {
    bytes
        .as_deref()
        .map(std::str::from_utf8)
        .transpose()
        .map_err(|_| "options.txt is not UTF-8".into())
        .map(|text| text.unwrap_or(""))
}
fn save_options(directory: &Path, previous: &Option<Vec<u8>>, output: &str) -> Result<(), String> {
    let path = crate::storage::safe_relative(directory, "options.txt")?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    file.write_all(output.as_bytes())
        .map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    if &current_options(&path)? != previous {
        return Err("options.txt changed during synchronization".into());
    }
    file.persist(path).map_err(|e| e.to_string())?;
    stage_fullscreen(directory, output)
}
impl SettingsStore {
    /// Used on unpublished staging, or explicitly requested personal Sync reapplication.
    /// Never automatically reapplied to an existing played instance.
    pub(crate) fn stage_new(&self, directory: &Path, minecraft: &str) -> Result<(), String> {
        let saved = self.load()?;
        log::info!(
            "Sync Minecraft: profile saved={}, inheritance enabled={}",
            saved.is_some(),
            saved.as_ref().is_some_and(|profile| profile.enabled)
        );
        let Some(profile) = saved.filter(|profile| profile.enabled) else {
            return Ok(());
        };
        let path = crate::storage::safe_relative(directory, "options.txt")?;
        let previous = current_options(&path)?;
        let deferred = needs_migration(minecraft, text(&previous)?);
        let previous_schema = text(&previous)?
            .lines()
            .filter_map(|line| line.strip_prefix("version:"))
            .next_back()
            .and_then(|v| v.trim().parse::<u32>().ok());
        log::info!(
            "Sync Minecraft: target={minecraft}; options_present={}; options_schema={previous_schema:?}; expected_schema={}; saved_values={}; saved_keys={}; deferred_migration={deferred}",
            previous.is_some(),
            video::schema(minecraft),
            profile.values.len(),
            profile
                .values
                .keys()
                .filter(|key| key.starts_with("key_"))
                .count()
        );
        let output = merge_values(&profile, minecraft, text(&previous)?, !deferred)?;
        let keeps_gui_scale = profile.values.contains_key("guiScale");
        if deferred {
            // Keep the pack's true data version; retry this creation snapshot once
            // Minecraft has migrated options, without following later global edits.
            let pending = Pending {
                minecraft: minecraft.into(),
                profile,
            };
            let bytes = serde_json::to_vec(&pending).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > LIMIT {
                return Err("Minecraft settings exceeds 256 KiB".into());
            }
            let pending_path = crate::storage::safe_relative(directory, PENDING)?;
            let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            file.as_file().sync_all().map_err(|e| e.to_string())?;
            file.persist(pending_path).map_err(|e| e.to_string())?;
        }
        save_options(directory, &previous, &output)?;
        if !deferred {
            clear_pending(directory)?;
        }
        if keeps_gui_scale {
            respect_gui_scale(directory);
        }
        Ok(())
    }
}

/// Packs with FancyMenu can set `default_gui_scale`, applied on the first launch
/// over options.txt (All the Mods 11 sets 2). With a GUI scale in the user's
/// Sync profile, turn that default off (-1, FancyMenu's "unset") so the user's
/// value stays; the rest of the pack's FancyMenu setup is untouched.
fn respect_gui_scale(directory: &Path) {
    let Ok(path) = crate::storage::safe_relative(directory, "config/fancymenu/options.txt") else {
        return;
    };
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return;
    };
    if !metadata.is_file() || metadata.len() > 1024 * 1024 {
        return;
    }
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let mut changed = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("I:default_gui_scale")
                && let Some((_, value)) = rest.split_once('=')
                && value.trim().trim_end_matches(';').trim().trim_matches('\'') != "-1"
            {
                changed = true;
                let indent = &line[..line.len() - trimmed.len()];
                return format!("{indent}I:default_gui_scale = '-1';");
            }
            line.to_owned()
        })
        .collect();
    if !changed {
        return;
    }
    let mut output = lines.join("\n");
    if text.ends_with('\n') {
        output.push('\n');
    }
    let written = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(directory))
        .and_then(|mut file| file.write_all(output.as_bytes()).map(|()| file))
        .map_err(|e| e.to_string())
        .and_then(|file| file.persist(&path).map_err(|e| e.to_string()));
    match written {
        Ok(_) => {
            log::info!("Sync Minecraft: FancyMenu default GUI scale turned off to keep the user's")
        }
        Err(error) => log::warn!("Sync Minecraft: could not adjust FancyMenu GUI scale: {error}"),
    }
}
fn write_pending(directory: &Path, pending: Option<&Pending>) -> Result<(), String> {
    let path = crate::storage::safe_relative(directory, PENDING)?;
    reject_symlink(&path)?;
    let Some(pending) = pending else {
        return clear_pending(directory);
    };
    let bytes = serde_json::to_vec(pending).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Minecraft settings exceeds 256 KiB".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn read_pending(directory: &Path) -> Result<Option<Pending>, String> {
    let path = crate::storage::safe_relative(directory, PENDING)?;
    current_options(&path)?
        .map(|bytes| {
            serde_json::from_slice(&bytes).map_err(|_| "Invalid pending Minecraft settings".into())
        })
        .transpose()
}
/// Live Sync: settings changed in another instance, applied once before the next launch.
/// Merged into a pending creation snapshot when there is one.
pub(crate) fn stage_changes(
    directory: &Path,
    minecraft: &str,
    values: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut pending = read_pending(directory)?.unwrap_or_else(|| Pending {
        minecraft: minecraft.into(),
        profile: SharedSettings {
            values: BTreeMap::new(),
            ..Default::default()
        },
    });
    pending.minecraft = minecraft.into();
    pending.profile.values.extend(values.clone());
    pending.profile.validate()?;
    write_pending(directory, Some(&pending))
}
/// Removes `keys` from the pending settings (a newer in-game change wins). Returns how many.
pub(crate) fn withdraw_changes(
    directory: &Path,
    keys: &std::collections::BTreeSet<String>,
) -> Result<usize, String> {
    let Some(mut pending) = read_pending(directory)? else {
        return Ok(0);
    };
    let before = pending.profile.values.len();
    pending.profile.values.retain(|key, _| !keys.contains(key));
    let removed = before - pending.profile.values.len();
    if removed > 0 {
        write_pending(
            directory,
            (!pending.profile.values.is_empty()).then_some(&pending),
        )?;
    }
    Ok(removed)
}
/// Explicit synchronization replaces any older deferred creation snapshot.
pub(super) fn clear_pending(directory: &Path) -> Result<(), String> {
    let path = crate::storage::safe_relative(directory, PENDING)?;
    reject_symlink(&path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
/// False means Minecraft still needs to migrate the pack's original options once.
pub(crate) fn apply_pending(directory: &Path, minecraft: &str) -> Result<bool, String> {
    let path = crate::storage::safe_relative(directory, PENDING)?;
    let Some(bytes) = current_options(&path)? else {
        return Ok(true);
    };
    let pending: Pending =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid pending Minecraft settings")?;
    if pending.minecraft != minecraft {
        return Err("Minecraft version changed; pending settings kept".into());
    }
    pending.profile.validate()?;
    let previous = current_options(&crate::storage::safe_relative(directory, "options.txt")?)?;
    if needs_migration(minecraft, text(&previous)?) {
        log::info!(
            "Sync Minecraft: pending profile kept; target={minecraft}; reason=options_need_game_migration; launch_game_once=true"
        );
        return Ok(false);
    }
    let output = merge_options(&pending.profile, minecraft, text(&previous)?)?;
    save_options(directory, &previous, &output)?;
    if current_options(&path)?.as_deref() != Some(bytes.as_slice()) {
        return Err("Pending Minecraft settings changed during synchronization".into());
    }
    fs::remove_file(path).map_err(|e| e.to_string())?;
    log::info!("Sync Minecraft: pending profile applied; target={minecraft}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_pack_options_keep_their_version_and_retry_only_the_creation_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("pack");
        fs::create_dir(&directory).unwrap();
        let store = SettingsStore::new(LauncherPaths::new(root.path()));
        let mut profile = SharedSettings::default();
        profile.values.insert("renderDistance".into(), "22".into());
        store.save(&profile).unwrap();
        fs::write(
            directory.join("options.txt"),
            "version:2558\nrenderDistance:3\nforeign:kept\n",
        )
        .unwrap();
        store.stage_new(&directory, "26.2").unwrap();
        let first = fs::read_to_string(directory.join("options.txt")).unwrap();
        assert!(first.contains("version:2558\n"));
        assert!(!first.contains("version:4903\n"));
        assert!(first.contains("renderDistance:22\n"));
        assert!(first.contains("foreign:kept\n"));
        assert!(!apply_pending(&directory, "26.2").unwrap());
        assert_eq!(
            fs::read_to_string(directory.join("options.txt")).unwrap(),
            first
        );
        profile.values.insert("renderDistance".into(), "4".into());
        store.save(&profile).unwrap();
        // Minecraft owns this migration. The launcher must never forge it.
        fs::write(
            directory.join("options.txt"),
            "version:4903\nrenderDistance:6\nforeign:kept\n",
        )
        .unwrap();
        assert!(apply_pending(&directory, "26.2").unwrap());
        assert!(
            fs::read_to_string(directory.join("options.txt"))
                .unwrap()
                .contains("renderDistance:22\n")
        );
        assert!(!directory.join(PENDING).exists());
        fs::write(
            directory.join("options.txt"),
            "version:4903\nrenderDistance:8\n",
        )
        .unwrap();
        assert!(apply_pending(&directory, "26.2").unwrap());
        assert!(
            fs::read_to_string(directory.join("options.txt"))
                .unwrap()
                .contains("renderDistance:8\n")
        );
    }
    #[test]
    fn a_saved_gui_scale_turns_off_fancymenu_first_launch_default() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("pack");
        let fancymenu = directory.join("config/fancymenu");
        fs::create_dir_all(&fancymenu).unwrap();
        let config = "##[general]\nI:default_gui_scale = '2';\nB:force_fullscreen = 'false';\n";
        fs::write(fancymenu.join("options.txt"), config).unwrap();
        let store = SettingsStore::new(LauncherPaths::new(root.path()));
        // With Minecraft Sync off, the pack's choice stays.
        let mut profile = SharedSettings {
            enabled: false,
            ..Default::default()
        };
        store.save(&profile).unwrap();
        store.stage_new(&directory, "26.1.2").unwrap();
        assert_eq!(
            fs::read_to_string(fancymenu.join("options.txt")).unwrap(),
            config
        );
        profile.enabled = true;
        profile.values.insert("guiScale".into(), "3".into());
        store.save(&profile).unwrap();
        store.stage_new(&directory, "26.1.2").unwrap();
        assert_eq!(
            fs::read_to_string(fancymenu.join("options.txt")).unwrap(),
            "##[general]\nI:default_gui_scale = '-1';\nB:force_fullscreen = 'false';\n"
        );
        assert!(
            fs::read_to_string(directory.join("options.txt"))
                .unwrap()
                .contains("guiScale:3\n")
        );
    }
    #[test]
    fn inheritance_rejects_oversized_and_non_utf8_options_without_replacing_them() {
        let root = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(LauncherPaths::new(root.path()));
        store.save(&SharedSettings::default()).unwrap();
        for bytes in [vec![b'x'; LIMIT as usize + 1], vec![255]] {
            let path = root.path().join("options.txt");
            fs::write(&path, &bytes).unwrap();
            assert!(store.stage_new(root.path(), "26.2").is_err());
            assert_eq!(fs::read(path).unwrap(), bytes);
            assert!(!root.path().join(PENDING).exists());
        }
    }
    #[test]
    fn explicit_sync_supersedes_deferred_creation_preferences() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let settings = SettingsStore::new(paths.clone());
        let instances = crate::InstanceStore::new(paths);
        let mut profile = SharedSettings::default();
        profile.values.insert("renderDistance".into(), "22".into());
        settings.save(&profile).unwrap();
        instances
            .create(&crate::Instance::new("Pack".into(), "26.2".into()))
            .unwrap();
        let directory = instances.directory("Pack").unwrap();
        fs::write(
            directory.join("options.txt"),
            "version:2558\nrenderDistance:3\n",
        )
        .unwrap();
        settings.stage_new(&directory, "26.2").unwrap();
        assert!(directory.join(PENDING).exists());
        fs::write(
            directory.join("options.txt"),
            "version:4903\nrenderDistance:3\n",
        )
        .unwrap();
        profile.values.insert("renderDistance".into(), "8".into());
        let report = settings
            .apply_existing(&profile, |_| Ok(()), |_| {})
            .unwrap();
        assert_eq!(report.applied, 1);
        assert!(!directory.join(PENDING).exists());
        assert!(apply_pending(&directory, "26.2").unwrap());
        assert!(
            fs::read_to_string(directory.join("options.txt"))
                .unwrap()
                .contains("renderDistance:8\n")
        );
    }
}

#[cfg(test)]
mod probe {
    /// Read-only: what Sync writes for a new instance from the real profile.
    /// `NOXMERA_SYNC_PROBE=<data folder>`, `NOXMERA_SYNC_PROBE_VERSION=26.1.2`.
    #[test]
    #[ignore = "Reads the real Sync profile"]
    fn real_profile_new_instance_probe() {
        let root = std::path::PathBuf::from(std::env::var_os("NOXMERA_SYNC_PROBE").unwrap());
        let version = std::env::var("NOXMERA_SYNC_PROBE_VERSION").unwrap();
        let store = super::SettingsStore::new(crate::LauncherPaths::new(root));
        let target = tempfile::tempdir().unwrap();
        store.stage_new(target.path(), &version).unwrap();
        let options = std::fs::read_to_string(target.path().join("options.txt")).unwrap();
        for line in options.lines().filter(|l| {
            l.starts_with("version")
                || l.starts_with("guiScale")
                || l.starts_with("fullscreen")
                || l.starts_with("overrideWidth")
                || l.starts_with("overrideHeight")
        }) {
            println!("{line}");
        }
    }
}
