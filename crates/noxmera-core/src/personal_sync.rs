//! Explicit application to one local instance, independent of Global membership.
use crate::{InstanceStore, game::GameLauncher, mod_settings::compatibility::Selection};

#[derive(Debug, Default)]
pub struct Report {
    pub applied: usize,
    pub pending: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}
impl Report {
    fn record(&mut self, label: &str, result: Result<Option<Selection>, String>) {
        match result {
            Ok(Some(selection)) => {
                self.applied += usize::from(!selection.applied.is_empty());
                self.pending += usize::from(!selection.deferred.is_empty());
            }
            Ok(None) => self.skipped += 1,
            Err(error) => self.errors.push(format!("{label}: {error}")),
        }
    }
}

/// The caller runs this off the UI thread. Missing/disabled profiles and absent
/// mods are skipped; actual IO errors are reported independently per component.
pub fn apply(store: &InstanceStore, name: &str, game: &GameLauncher) -> Result<Report, String> {
    let _reservation = game.reserve_modification(name)?;
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    let document = store.load(name).map_err(|e| e.to_string())?;
    let root = store.directory(name).map_err(|e| e.to_string())?;
    // Sync only writes settings, but a world backup first costs nothing when the
    // worlds have not changed since their last backup. A failure does not stop Sync.
    if let Err(error) =
        crate::world_backups::backup_worlds(&root, crate::world_backups::Reason::Sync)
    {
        log::warn!("World backup before Sync failed: {error}");
    }
    let paths = store.paths();
    let mut report = Report::default();
    let minecraft = (|| {
        let settings = crate::minecraft_settings::SettingsStore::new(paths.clone());
        if !settings.load()?.is_some_and(|p| p.enabled) {
            return Ok(None);
        }
        settings.stage_new(&root, &document.instance.version)?;
        let ready = crate::minecraft_settings::apply_pending(&root, &document.instance.version)?;
        crate::minecraft_settings::mod_keys::apply_pending(&root, &document.instance.version)?;
        let mut selection = Selection::default();
        if ready {
            selection.applied.insert("Minecraft".into());
        } else {
            selection.deferred.insert("Minecraft".into());
        }
        Ok(Some(selection))
    })();
    report.record("Minecraft", minecraft);
    report.record(
        "Sodium",
        crate::sodium_settings::SettingsStore::new(paths.clone())
            .apply_saved(&root, &document.instance.version),
    );
    for component in crate::xaero_settings::Component::ALL {
        report.record(
            component.label(),
            crate::xaero_settings::SettingsStore::new(paths.clone()).apply_saved(&root, component),
        );
    }
    report.record(
        "Sodium Extra",
        crate::sodium_extra_settings::SettingsStore::new(paths.clone()).apply_saved(&root),
    );
    report.record(
        "Litematica",
        crate::litematica_settings::SettingsStore::new(paths.clone()).apply_saved(&root),
    );
    report.record(
        "Extras",
        crate::extras_settings::SettingsStore::new(paths.clone())
            .apply_saved(&root, &document.instance.version),
    );
    for component in crate::recipe_settings::Component::ALL {
        report.record(
            component.name(),
            crate::recipe_settings::SettingsStore::new(paths.clone(), component).apply_saved(&root),
        );
    }
    log::info!(
        "Personal Sync: {} applied, {} pending, {} skipped, {} errors",
        report.applied,
        report.pending,
        report.skipped,
        report.errors.len()
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Instance, LauncherPaths,
        recipe_settings::{Component, Profile, SettingsStore},
    };
    use std::{collections::BTreeMap, fs, io::Write};
    fn instance(root: &std::path::Path) -> InstanceStore {
        let store = InstanceStore::new(LauncherPaths::new(root));
        let mut instance = Instance::new("Local".into(), "1.16.5".into());
        instance.loader = Some("forge".into());
        store.create(&instance).unwrap();
        store
    }
    #[test]
    fn forge_without_sync_mods_applies_minecraft_only_and_can_repeat() {
        let temp = tempfile::tempdir().unwrap();
        let store = instance(temp.path());
        let root = store.directory("Local").unwrap();
        crate::sodium_settings::SettingsStore::new(store.paths().clone())
            .save(&Default::default())
            .unwrap();
        crate::sodium_extra_settings::SettingsStore::new(store.paths().clone())
            .save(&Default::default())
            .unwrap();
        crate::xaero_settings::SettingsStore::new(store.paths().clone())
            .save(&Default::default())
            .unwrap();
        for component in Component::ALL {
            SettingsStore::new(store.paths().clone(), component)
                .save(&Profile::defaults(component))
                .unwrap();
        }
        let minecraft = crate::minecraft_settings::SharedSettings {
            values: BTreeMap::from([("renderDistance".into(), "19".into())]),
            ..Default::default()
        };
        crate::minecraft_settings::SettingsStore::new(store.paths().clone())
            .save(&minecraft)
            .unwrap();
        for _ in 0..2 {
            fs::write(
                root.join("options.txt"),
                "renderDistance:2\nprivateOption:keep\n",
            )
            .unwrap();
            let report = apply(&store, "Local", &GameLauncher::default()).unwrap();
            assert_eq!((report.applied, report.pending, report.skipped), (1, 0, 9));
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            let options = fs::read_to_string(root.join("options.txt")).unwrap();
            assert!(options.contains("renderDistance:19\n"));
            assert!(options.contains("privateOption:keep\n"));
            assert!(!root.join("config").exists());
            assert!(!fs::read_dir(&root).unwrap().any(|e| {
                e.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with("-settings.json")
            }));
        }
    }
    #[test]
    fn renamed_forge_mod_uses_existing_schema_and_keeps_unknown_fields_pending() {
        let temp = tempfile::tempdir().unwrap();
        let store = instance(temp.path());
        let root = store.directory("Local").unwrap();
        fs::create_dir(root.join("mods")).unwrap();
        let mut jar = zip::ZipWriter::new(fs::File::create(root.join("mods/renamed.jar")).unwrap());
        jar.start_file(
            "META-INF/mods.toml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        jar.write_all(b"[[mods]]\nmodId='emi'\nversion='99.0.0'\n")
            .unwrap();
        jar.finish().unwrap();
        fs::create_dir(root.join("config")).unwrap();
        fs::write(
            root.join("config/emi.css"),
            "#general {enabled: true;}\n#foreign {keep: true;}\n",
        )
        .unwrap();
        let profile = Profile {
            schema: 1,
            component: Component::Emi,
            enabled: true,
            values: BTreeMap::from([
                ("general.enabled".into(), false.into()),
                ("ui.center-search-bar".into(), false.into()),
            ]),
        };
        SettingsStore::new(store.paths().clone(), Component::Emi)
            .save(&profile)
            .unwrap();
        for _ in 0..2 {
            let report = apply(&store, "Local", &GameLauncher::default()).unwrap();
            assert_eq!((report.applied, report.pending, report.skipped), (1, 1, 9));
            assert!(report.errors.is_empty(), "{:?}", report.errors);
            let config = fs::read_to_string(root.join("config/emi.css")).unwrap();
            assert!(config.contains("enabled: false"));
            assert!(config.contains("keep: true"));
            assert!(!config.contains("center-search"));
        }
        let pending: Profile =
            serde_json::from_slice(&fs::read(root.join(Component::Emi.pending())).unwrap())
                .unwrap();
        assert_eq!(
            pending.values.keys().collect::<Vec<_>>(),
            vec!["ui.center-search-bar"]
        );
    }
    #[test]
    fn no_profiles_is_a_noop_and_modification_reservation_blocks_writes() {
        let temp = tempfile::tempdir().unwrap();
        let store = instance(temp.path());
        let game = GameLauncher::default();
        let report = apply(&store, "Local", &game).unwrap();
        assert_eq!((report.applied, report.pending, report.skipped), (0, 0, 10));
        assert!(report.errors.is_empty());
        let reservation = game.reserve_modification("Local").unwrap();
        assert!(apply(&store, "Local", &game).is_err());
        drop(reservation);
        assert!(
            !store
                .directory("Local")
                .unwrap()
                .join("options.txt")
                .exists()
        );
    }
}
