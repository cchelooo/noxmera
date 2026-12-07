use super::*;
use crate::{Instance, minecraft_settings::mod_keys::ModKey};
use std::{fs, io::Write};

fn store(root: &Path) -> InstanceStore {
    let store = InstanceStore::new(LauncherPaths::new(root));
    for (name, version) in [("A", "1.21.1"), ("B", "26.3"), ("C", "1.20.1")] {
        store
            .create(&Instance::new(name.into(), version.into()))
            .unwrap();
    }
    store
}
fn options(store: &InstanceStore, name: &str, text: &str) {
    fs::write(store.directory(name).unwrap().join("options.txt"), text).unwrap();
}
fn sodium_jar(directory: &Path) {
    fs::create_dir_all(directory.join("mods")).unwrap();
    let mut jar = zip::ZipWriter::new(fs::File::create(directory.join("mods/sodium.jar")).unwrap());
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    jar.write_all(br#"{"id":"sodium","version":"99.0.0"}"#)
        .unwrap();
    jar.finish().unwrap();
}
fn pending_minecraft(directory: &Path) -> Value {
    serde_json::from_slice(&fs::read(directory.join(".noxmera-minecraft-settings.json")).unwrap())
        .unwrap()
}

#[test]
fn changes_made_in_game_reach_the_profile_and_the_other_instances_once() {
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let paths = store.paths().clone();
    let a = store.directory("A").unwrap();
    let b = store.directory("B").unwrap();
    // Nothing happens while live Sync is off.
    options(&store, "A", "version:3955\nrenderDistance:10\nfov:0.0\n");
    snapshot(&paths, &a).unwrap();
    assert!(!a.join(BASE).exists());
    Settings {
        components: BTreeSet::from([Component::Minecraft, Component::Sodium, Component::Extras]),
        command_history: false,
    }
    .save(&paths)
    .unwrap();
    options(
        &store,
        "A",
        "version:3955\nrenderDistance:10\nfov:0.0\nkey_create.rotate:key.keyboard.r\n",
    );
    sodium_jar(&a);
    fs::create_dir_all(a.join("config")).unwrap();
    fs::write(
        a.join("config/sodium-options.json"),
        r#"{"quality":{"weather_quality":"FAST"}}"#,
    )
    .unwrap();
    snapshot(&paths, &a).unwrap();
    assert!(a.join(BASE).exists());
    // The player changes the render distance, a mod key and a Sodium option.
    options(
        &store,
        "A",
        "version:3955\nrenderDistance:20\nfov:0.0\nkey_create.rotate:key.keyboard.t\n",
    );
    fs::write(
        a.join("config/sodium-options.json"),
        r#"{"quality":{"weather_quality":"FANCY"}}"#,
    )
    .unwrap();
    let messages = collect(&store, "A").unwrap();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert!(messages[0].contains("2 other instances"));
    assert!(!a.join(BASE).exists());
    let saved = minecraft::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(saved.values["renderDistance"], "20");
    assert_eq!(saved.values["fov"], "0.0");
    let extras = crate::extras_settings::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(extras.keys["key_create.rotate"].value, "key.keyboard.t");
    let sodium_profile = sodium::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(sodium_profile.values["quality.weather_quality"], "FANCY");
    // Only the changed fields travel, for each instance's own version.
    let pending = pending_minecraft(&b);
    assert_eq!(pending["minecraft"], "26.3");
    assert_eq!(
        pending["profile"]["values"],
        serde_json::json!({"renderDistance": "20"})
    );
    assert!(b.join(minecraft::mod_keys::PENDING).exists());
    let sodium_pending: Value =
        serde_json::from_slice(&fs::read(b.join(sodium::PENDING)).unwrap()).unwrap();
    assert_eq!(
        sodium_pending["values"],
        serde_json::json!({"quality.weather_quality": "FANCY"})
    );
    assert!(!a.join(sodium::PENDING).exists());
    // A closing without a new snapshot (crash before launch) does nothing.
    assert!(collect(&store, "A").unwrap().is_empty());

    // Later, B closes with its own render distance: the newest close wins everywhere,
    // and A's older value waiting in B is withdrawn.
    options(&store, "B", "version:5023\nrenderDistance:5\n");
    snapshot(&paths, &b).unwrap();
    options(&store, "B", "version:5023\nrenderDistance:7\n");
    let messages = collect(&store, "B").unwrap();
    assert!(
        messages.iter().any(|m| m.contains("replaced")),
        "{messages:?}"
    );
    assert!(!b.join(".noxmera-minecraft-settings.json").exists());
    assert_eq!(
        pending_minecraft(&a)["profile"]["values"],
        serde_json::json!({"renderDistance": "7"})
    );
    assert_eq!(
        pending_minecraft(&store.directory("C").unwrap())["profile"]["values"],
        serde_json::json!({"renderDistance": "7"})
    );
    let saved = minecraft::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(saved.values["renderDistance"], "7");
    // B's pending Sodium value from A is untouched: B did not change Sodium.
    assert!(b.join(sodium::PENDING).exists());
}

#[test]
fn pending_changes_apply_once_before_the_next_launch_without_touching_later_edits() {
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let b = store.directory("B").unwrap();
    options(
        &store,
        "B",
        "version:5023\nrenderDistance:5\nkey_create.rotate:key.keyboard.r\n",
    );
    propagate(
        &b,
        "26.3",
        &Profile::Minecraft(minecraft::SharedSettings {
            values: BTreeMap::from([("renderDistance".into(), "12".into())]),
            ..Default::default()
        }),
    )
    .unwrap();
    propagate(
        &b,
        "26.3",
        &Profile::Extras(crate::extras_settings::Profile {
            keys: BTreeMap::from([(
                "key_create.rotate".into(),
                ModKey {
                    value: "key.keyboard.g".into(),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        }),
    )
    .unwrap();
    crate::mod_settings::prepare_pending(&b, "26.3");
    let text = fs::read_to_string(b.join("options.txt")).unwrap();
    assert!(text.contains("renderDistance:12\n"));
    assert!(text.contains("key_create.rotate:key.keyboard.g\n"));
    assert!(!b.join(".noxmera-minecraft-settings.json").exists());
    assert!(!b.join(minecraft::mod_keys::PENDING).exists());
    // A later in-game edit is not overwritten by another launch.
    options(
        &store,
        "B",
        "version:5023\nrenderDistance:3\nkey_create.rotate:key.keyboard.h\n",
    );
    crate::mod_settings::prepare_pending(&b, "26.3");
    assert_eq!(
        fs::read_to_string(b.join("options.txt")).unwrap(),
        "version:5023\nrenderDistance:3\nkey_create.rotate:key.keyboard.h\n"
    );
}

#[test]
fn every_component_round_trips_its_fields() {
    for component in Component::ALL {
        let profile = Profile::defaults(component);
        let all = fields(&profile);
        let rebuilt = subset(component, &all);
        assert_eq!(fields(&rebuilt), all, "{}", component.name());
        rebuilt.validate().unwrap();
    }
}

#[test]
fn reformatted_numbers_are_not_changes() {
    assert!(same(&serde_json::json!(1), &serde_json::json!(1.0)));
    assert!(same(
        &Value::String("0.5".into()),
        &Value::String("0.50".into())
    ));
    assert!(!same(
        &Value::String("0.5".into()),
        &Value::String("0.6".into())
    ));
    assert!(!same(
        &Value::String("true".into()),
        &Value::String("false".into())
    ));
}

#[test]
fn command_history_follows_the_launch_and_close_hooks_only_when_enabled() {
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let paths = store.paths().clone();
    let a = store.directory("A").unwrap();
    let b = store.directory("B").unwrap();
    fs::write(a.join("command_history.txt"), "/home\n").unwrap();
    snapshot(&paths, &a).unwrap();
    fs::write(a.join("command_history.txt"), "/home\n/spawn\n").unwrap();
    assert!(collect(&store, "A").unwrap().is_empty());
    snapshot(&paths, &b).unwrap();
    assert!(!b.join("command_history.txt").exists());
    Settings {
        command_history: true,
        ..Default::default()
    }
    .save(&paths)
    .unwrap();
    snapshot(&paths, &a).unwrap();
    fs::write(a.join("command_history.txt"), "/home\n/spawn\n/warp mine\n").unwrap();
    collect(&store, "A").unwrap();
    snapshot(&paths, &b).unwrap();
    assert_eq!(
        fs::read_to_string(b.join("command_history.txt")).unwrap(),
        "/home\n/spawn\n/warp mine\n"
    );
}

/// Seen in a real 1.21.1 session: the game drops options that version lacks and starts
/// windowed. Neither is a change made by the player; only the render distance is.
#[test]
fn dropped_and_window_options_are_not_changes() {
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let paths = store.paths().clone();
    let a = store.directory("A").unwrap();
    Settings {
        components: BTreeSet::from([Component::Minecraft]),
        command_history: false,
    }
    .save(&paths)
    .unwrap();
    options(
        &store,
        "A",
        "version:3955\nrenderDistance:12\nfullscreen:true\nhighContrastBlockOutline:true\n",
    );
    snapshot(&paths, &a).unwrap();
    options(
        &store,
        "A",
        "version:3955\nrenderDistance:11\nfullscreen:false\n",
    );
    collect(&store, "A").unwrap();
    let pending = pending_minecraft(&store.directory("B").unwrap());
    assert_eq!(
        pending["profile"]["values"],
        serde_json::json!({"renderDistance": "11"})
    );
}
