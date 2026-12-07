use super::*;
use crate::Instance;
use std::io::Write;
#[test]
fn atmospheric_fog_off_is_imported_preserved_and_applied_without_becoming_default() {
    const KEY: &str = "render_settings.fog_settings.atmospheric.distance_chunks";
    let original = br#"{"render_settings":{"fog_settings":{"atmospheric":{"distance_chunks":-1,"start_percent":100},"dimension_overrides":{"example:world":{"distance_chunks":9}}}},"foreign":true}"#;
    let profile = Profile::from_config(original).unwrap();
    assert_eq!(profile.values[KEY], "-1");
    profile.validate().unwrap();
    for value in ["-1", "0", "33"] {
        validate_value(KEY, value).unwrap();
    }
    for value in ["-2", "34", "-1.5"] {
        assert!(validate_value(KEY, value).is_err());
    }
    let output: Value = serde_json::from_slice(&profile.merge(original, "0.9.4").unwrap()).unwrap();
    assert_eq!(
        output.pointer("/render_settings/fog_settings/atmospheric/distance_chunks"),
        Some(&json!(-1))
    );
    assert_eq!(
        output.pointer(
            "/render_settings/fog_settings/dimension_overrides/example:world/distance_chunks"
        ),
        Some(&json!(9))
    );
    assert_eq!(output["foreign"], true);
    let root = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(LauncherPaths::new(root.path()));
    store.save(&profile).unwrap();
    assert_eq!(store.load().unwrap().unwrap().values[KEY], "-1");
    // The 26.2 build uses the existing field adapter; do not widen release trust.
    jar(root.path(), "renamed.jar", "0.9.4+mc26.2");
    fs::create_dir(root.path().join("config")).unwrap();
    fs::write(root.path().join(CONFIG), original).unwrap();
    let one = Profile {
        values: BTreeMap::from([(KEY.into(), "-1".into())]),
        ..profile
    };
    fs::write(root.path().join(PENDING), serde_json::to_vec(&one).unwrap()).unwrap();
    let report = apply_pending_report(root.path()).unwrap();
    assert_eq!((report.applied.len(), report.deferred.len()), (1, 0));
    let after: Value =
        serde_json::from_slice(&fs::read(root.path().join(CONFIG)).unwrap()).unwrap();
    assert_eq!(after, serde_json::from_slice::<Value>(original).unwrap());
}
pub(super) fn jar(directory: &Path, name: &str, version: &str) {
    fs::create_dir_all(directory.join("mods")).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(directory.join("mods").join(name)).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        json!({"id":"sodium-extra","version":version})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    zip.finish().unwrap();
}
#[test]
fn verified_schemas_preserve_dynamic_rules_and_adapt_old_animation_names() {
    let mut profile = Profile::default();
    profile
        .values
        .insert("animation_settings.water".into(), "false".into());
    let old=br#"{"particle_settings":{"other":{"minecraft:flame":false}},"render_settings":{"fog_type_config":{"WATER":{"enable":false,"custom":17}},"dimension_fog_distance":{"minecraft:the_nether":7},"fog_settings":{"dimension_overrides":{"minecraft:the_end":{"start_percent":12}},"protected_gameplay":{"enabled_when_allowed":true}}},"foreign":{"keep":19}}"#;
    let original: Value = serde_json::from_slice(old).unwrap();
    for release in RELEASES {
        let output = profile.merge(old, release).unwrap();
        let config: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(
            config["particle_settings"]["other"],
            original["particle_settings"]["other"]
        );
        assert_eq!(
            config["render_settings"]["fog_type_config"]["WATER"]["custom"],
            17
        );
        assert_eq!(
            config["render_settings"]["fog_type_config"]["WATER"]["enable"],
            *release == "0.8.7"
        );
        assert_eq!(
            config["render_settings"]["fog_settings"]["dimension_overrides"],
            original["render_settings"]["fog_settings"]["dimension_overrides"]
        );
        assert_eq!(
            config["render_settings"]["fog_settings"]["protected_gameplay"],
            original["render_settings"]["fog_settings"]["protected_gameplay"]
        );
        assert_eq!(config["foreign"]["keep"], 19);
        let legacy = matches!(*release, "0.3.6" | "0.3.7");
        assert_eq!(
            config["animation_settings"][if legacy { "animate_water" } else { "water" }],
            false
        );
        assert!(
            config["animation_settings"][if legacy { "water" } else { "animate_water" }].is_null()
        );
        assert_eq!(
            Profile::from_config(&output).unwrap().values["animation_settings.water"],
            "false"
        );
        let clean: Value = serde_json::from_slice(&profile.merge(b"", release).unwrap()).unwrap();
        assert_eq!(
            clean["render_settings"].get("fog_settings").is_some(),
            *release == "0.9.4"
        );
        assert_eq!(
            clean["render_settings"].get("global_fog").is_some(),
            *release == "0.8.7"
        );
        assert_eq!(
            clean["extra_settings"].get("panini_projection").is_some(),
            *release == "0.9.4"
        );
    }
    assert!(profile.merge(old, "0.10.0").is_err());
    assert_eq!(release("0.4.18+mc1.16.5-build.96"), Some("0.4.18"));
    assert_eq!(release("0.4.18+mc1.19.3-build.1"), None);
    assert_eq!(release("0.9.40+mc26.3"), None);
}
#[test]
fn invalid_files_types_and_unsafe_values_are_rejected_before_writing() {
    for bytes in [
        b"[]".as_slice(),
        b"{}",
        b"broken",
        br#"{"animation_settings":{"water":"false"}}"#,
        br#"{"extra_settings":{"cloud_height":9999}}"#,
    ] {
        assert!(Profile::from_config(bytes).is_err());
    }
    let mut p = Profile::default();
    p.values
        .insert("extra_settings.cloud_height".into(), "-64".into());
    assert!(p.merge(b"{}", "0.3.6").is_err());
    assert!(p.merge(b"{}", "0.5.4").is_ok());
    assert!(
        p.merge(br#"{"animation_settings":false}"#, "0.9.4")
            .is_err()
    );
    assert!(p.merge(&vec![b' '; LIMIT as usize + 1], "0.9.4").is_err());
    p.values
        .insert("super_secret_settings.fetch".into(), "true".into());
    assert!(p.validate().is_err());
}
#[test]
fn inheritance_is_snapshot_once_and_explicit_apply_reports_busy_bad_and_unsupported() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let settings = SettingsStore::new(paths.clone());
    let instances = InstanceStore::new(paths.clone());
    let mut profile = Profile::default();
    profile
        .values
        .insert("extra_settings.show_fps".into(), "true".into());
    settings.save(&profile).unwrap();
    for name in ["good", "busy", "bad", "unknown", "no-mod"] {
        instances
            .create(&Instance::new(name.into(), "26.3".into()))
            .unwrap();
    }
    let good = instances.directory("good").unwrap();
    assert!(good.join(PENDING).is_file());
    assert!(!apply_pending(&good).unwrap());
    profile
        .values
        .insert("extra_settings.show_fps".into(), "false".into());
    settings.save(&profile).unwrap();
    for name in ["good", "busy", "bad"] {
        jar(
            &instances.directory(name).unwrap(),
            "renamed.jar",
            "0.9.4+mc26.3",
        );
    }
    jar(
        &instances.directory("unknown").unwrap(),
        "extra.jar",
        "0.10.0",
    );
    assert!(!apply_pending(&instances.directory("unknown").unwrap()).unwrap());
    assert!(apply_pending(&good).unwrap());
    let config: Value = serde_json::from_slice(&fs::read(good.join(CONFIG)).unwrap()).unwrap();
    assert_eq!(config["extra_settings"]["show_fps"], true);
    assert!(!good.join(PENDING).exists());
    fs::write(good.join(CONFIG), b"{}").unwrap();
    assert!(!apply_pending(&good).unwrap());
    assert_eq!(fs::read(good.join(CONFIG)).unwrap(), b"{}");
    let bad = instances.directory("bad").unwrap();
    fs::create_dir_all(bad.join("config")).unwrap();
    fs::write(bad.join(CONFIG), b"broken").unwrap();
    assert!(apply_pending(&bad).is_err());
    assert!(bad.join(PENDING).exists());
    let progress = std::cell::RefCell::new(Vec::new());
    let report = settings
        .apply_existing(
            &profile,
            |name| {
                if name == "busy" {
                    Err("running".into())
                } else {
                    Ok(())
                }
            },
            |p| progress.borrow_mut().push(p),
        )
        .unwrap();
    assert_eq!((report.applied, report.skipped, report.failed), (1, 1, 2));
    assert_eq!(report.settings_pending, profile.values.len());
    assert_eq!(progress.borrow().last().unwrap().completed, 5);
    assert_eq!(fs::read(bad.join(CONFIG)).unwrap(), b"broken");
    assert!(!instances.directory("busy").unwrap().join(CONFIG).exists());
    profile.enabled = false;
    settings.save(&profile).unwrap();
    instances
        .create(&Instance::new("disabled".into(), "26.3".into()))
        .unwrap();
    assert!(
        !instances
            .directory("disabled")
            .unwrap()
            .join(PENDING)
            .exists()
    );
}
#[test]
fn metadata_detection_ignores_disabled_jars_and_refuses_duplicates() {
    let root = tempfile::tempdir().unwrap();
    jar(root.path(), "a.jar.disabled", "0.9.4+mc26.3");
    assert_eq!(installed_release(root.path()).unwrap(), None);
    jar(root.path(), "renamed.JAR", "0.9.4+mc26.3");
    assert_eq!(
        installed_release(root.path()).unwrap(),
        Some("0.9.4".into())
    );
    jar(root.path(), "second.jar", "0.8.7+mc26.1.1");
    assert!(installed_release(root.path()).is_err());
}
#[test]
#[ignore = "requires NOXMERA_SODIUM_EXTRA_INSTANCES; read-only local reference inspection"]
fn inspect_eight_prepared_versions_without_writing() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_SODIUM_EXTRA_INSTANCES").expect("explicit reference path"),
    );
    let mut count = 0;
    for item in fs::read_dir(root).unwrap() {
        let directory = item.unwrap().path();
        if !directory.is_dir() {
            continue;
        }
        let Some(release) = installed_release(&directory).unwrap() else {
            continue;
        };
        let path = directory.join(CONFIG);
        let previous = read(&path).unwrap();
        let profile = previous
            .as_deref()
            .map(Profile::from_config)
            .transpose()
            .unwrap()
            .unwrap_or_default();
        let bytes = profile
            .merge(previous.as_deref().unwrap_or_default(), &release)
            .unwrap();
        assert!(serde_json::from_slice::<Value>(&bytes).unwrap().is_object());
        assert_eq!(previous, read(&path).unwrap());
        eprintln!(
            "{}: Sodium Extra {release}, existing config={}",
            directory.file_name().unwrap().to_string_lossy(),
            previous.is_some()
        );
        count += 1;
    }
    assert_eq!(count, 8);
}
