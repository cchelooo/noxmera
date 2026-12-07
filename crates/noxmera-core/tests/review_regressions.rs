//! Public API regressions from the documented October review; all data is disposable.
use noxmera_core::{
    Instance, InstanceSettings, InstanceStore, LauncherPaths, launcher_settings::LauncherSettings,
};

#[test]
fn partial_memory_overrides_use_global_defaults_and_preserve_inheritance() {
    for (global_min, global_max, min, max) in
        [(64, 2048, None, Some(128)), (512, 8192, Some(4096), None)]
    {
        let root = tempfile::tempdir().unwrap();
        let mut global = LauncherSettings::default();
        global.java.minimum_memory = global_min;
        global.java.maximum_memory = global_max;
        global.save(root.path()).unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("partial".into(), "1.21.1".into());
        instance.min_memory = min;
        instance.max_memory = max;
        store.create(&instance).unwrap();
        let before = store.load("partial").unwrap();
        let settings = InstanceSettings::from(&before.instance);
        let after = store
            .save_settings("partial", &settings, Some(before.revision()))
            .unwrap();
        assert_eq!(
            (after.instance.min_memory, after.instance.max_memory),
            (min, max)
        );
        assert!(global.resolve_instance(&after.instance).is_ok());
        // A later global edit can invalidate that combination; report it without rewriting.
        if min.is_none() {
            global.java.minimum_memory = 512;
        } else {
            global.java.maximum_memory = 2048;
        }
        global.save(root.path()).unwrap();
        assert!(
            store
                .save_settings("partial", &settings, Some(after.revision()))
                .is_err()
        );
        assert_eq!(store.load("partial").unwrap().revision(), after.revision());
    }
}

#[test]
fn oversized_serialized_global_settings_never_replace_a_readable_previous_file() {
    let root = tempfile::tempdir().unwrap();
    let mut settings = LauncherSettings::default();
    settings.save(root.path()).unwrap();
    let path = root.path().join("launcher-settings.json");
    let previous = std::fs::read(&path).unwrap();
    // Individually valid strings expand when JSON escapes them.
    for index in 0..6 {
        settings.folders.set(index, "\"".repeat(2500).into());
    }
    settings.java.arguments = format!("-Dlabel={}", "a".repeat(7000));
    assert!(settings.validate().is_ok());
    assert!(serde_json::to_vec_pretty(&settings).unwrap().len() > 32768);
    assert!(settings.save(root.path()).is_err());
    assert_eq!(std::fs::read(path).unwrap(), previous);
    assert_eq!(
        LauncherSettings::load(root.path()).unwrap(),
        LauncherSettings::default()
    );
}

#[cfg(feature = "network")]
#[tokio::test]
async fn java_picker_uses_launch_metadata_instead_of_stale_instance_java_major() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    for (version, major) in [("1.1", None), ("1.10.2", None), ("modern", Some(21))] {
        let folder = root.path().join("versions").join(version);
        std::fs::create_dir_all(&folder).unwrap();
        let metadata = serde_json::json!({"mainClass":"Fixture","libraries":[],"javaVersion":major.map(|major|serde_json::json!({"component":"fixture","majorVersion":major}))});
        std::fs::write(folder.join(format!("{version}.json")), metadata.to_string()).unwrap();
        let requirement = noxmera_core::game::runtime_requirement(&paths, version)
            .await
            .unwrap();
        assert_eq!(requirement.major, major.unwrap_or(8));
        if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
            assert_eq!(requirement.architecture, "x86_64");
        }
    }
}
