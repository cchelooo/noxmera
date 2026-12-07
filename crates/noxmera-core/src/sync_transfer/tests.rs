use super::*;
use serde_json::json;
use std::{fs, io::Write};

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn jar(root: &Path, id: &str, version: &str) {
    let path = root.join(format!("mods/{id}-renamed.jar"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut jar = zip::ZipWriter::new(fs::File::create(path).unwrap());
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    jar.write_all(json!({"id":id,"version":version}).to_string().as_bytes())
        .unwrap();
    jar.finish().unwrap();
}
fn encoded(profile: &Profile) -> Vec<u8> {
    serde_json::to_vec(profile).unwrap()
}
fn snapshot(root: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut result = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            result.extend(snapshot(&path));
        } else {
            result.push((path.clone(), fs::read(path).unwrap()));
        }
    }
    result.sort();
    result
}

#[test]
#[ignore = "Creates a synthetic 300-mod pack to measure local Sync inspection"]
fn large_pack_sync_preview_benchmark() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    store
        .create(&crate::Instance::new("Pack".into(), "1.21.1".into()))
        .unwrap();
    let directory = store.directory("Pack").unwrap();
    fs::create_dir_all(directory.join("mods")).unwrap();
    for index in 0..300 {
        let mut jar = zip::ZipWriter::new(
            fs::File::create(directory.join(format!("mods/renamed-{index}.jar"))).unwrap(),
        );
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(
            json!({"id":format!("unrelated_{index}"),"version":"1.0"})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        for asset in 0..128 {
            jar.start_file(
                format!("assets/unrelated/{asset}.txt"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            jar.write_all(b"fixture").unwrap();
        }
        jar.finish().unwrap();
    }
    write(&directory, "options.txt", b"mouseSensitivity:0.75\nkey_key.forward:key.keyboard.w\nkey_simplemagnets.keys.toggle:key.keyboard.m:IN_GAME\n");
    // Sync must not read or walk world data, irrespective of its size.
    let world = directory.join("saves/World/region");
    fs::create_dir_all(&world).unwrap();
    fs::File::create(world.join("r.0.0.mca"))
        .unwrap()
        .set_len(1024 * 1024 * 1024)
        .unwrap();
    for pass in 0..2 {
        let started = std::time::Instant::now();
        let previews = from_instance(&store, "Pack").unwrap();
        assert!(previews.iter().all(|p| p.result.is_ok()));
        println!(
            "Sync benchmark: pass={pass} mods=300 entries_per_mod=129 elapsed_ms={} errors={}",
            started.elapsed().as_millis(),
            previews.iter().filter(|p| p.result.is_err()).count()
        );
    }
}

#[test]
fn duplicate_mods_fail_only_their_component_and_the_next_preview_uses_fresh_metadata() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    store
        .create(&crate::Instance::new("Pack".into(), "1.21.1".into()))
        .unwrap();
    let directory = store.directory("Pack").unwrap();
    write(
        &directory,
        "options.txt",
        b"mouseSensitivity:0.75\nkey_simplemagnets.keys.toggle:unrelated:format\n",
    );
    jar(&directory, "sodium", "0.8.0");
    write(
        &directory,
        "config/sodium-options.json",
        br#"{"quality":{"weather_quality":"FAST"}}"#,
    );
    let duplicate = directory.join("mods/duplicate.jar");
    fs::copy(directory.join("mods/sodium-renamed.jar"), &duplicate).unwrap();
    for preview in from_instance(&store, "Pack").unwrap() {
        assert_eq!(
            preview.result.is_err(),
            preview.component == Component::Sodium
        );
    }
    fs::remove_file(duplicate).unwrap();
    let previews = from_instance(&store, "Pack").unwrap();
    assert!(previews.iter().all(|p| p.result.is_ok()));
    assert_eq!(previews[1].found, ["Sodium"]);
    fs::rename(
        directory.join("mods/sodium-renamed.jar"),
        directory.join("mods/sodium.jar.disabled"),
    )
    .unwrap();
    assert!(from_instance(&store, "Pack").unwrap()[1].found.is_empty());
}
#[test]
fn every_component_round_trips_independently_and_keeps_local_inheritance() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path().join("launcher"));
    for component in Component::ALL {
        let mut original = Profile::defaults(component);
        match &mut original {
            Profile::Minecraft(p) => {
                p.values.insert("mouseSensitivity".into(), "0.75".into());
            }
            Profile::Sodium(p) => {
                p.values
                    .insert("quality.weather_quality".into(), "FAST".into());
            }
            Profile::SodiumExtra(p) => {
                p.values
                    .insert("animation_settings.water".into(), "false".into());
            }
            Profile::Xaero(p) => {
                p.values.insert("minimap.minimap_zoom".into(), "4".into());
            }
            Profile::Litematica(p) => {
                p.set_hotkey("addSelectionBox", Some("LEFT_CONTROL,M"))
                    .unwrap();
            }
            Profile::Extras(p) => {
                p.keys.insert(
                    "key_key.freecam.toggle".into(),
                    crate::minecraft_settings::mod_keys::ModKey {
                        value: "key.keyboard.f6".into(),
                        mod_id: Some("freecam".into()),
                        ..Default::default()
                    },
                );
                p.mods.insert(
                    "freecam".into(),
                    crate::minecraft_settings::mod_keys::ModInfo {
                        name: "Freecam".into(),
                        icon: None,
                    },
                );
            }
            Profile::Jei(p) | Profile::Rei(p) | Profile::Emi(p) => {
                p.enabled = false;
                let field = recipe::definitions()
                    .iter()
                    .find(|d| d.component == p.component && d.kind == recipe::Kind::Bool)
                    .unwrap();
                p.values.insert(
                    field.key.clone(),
                    (!field.default.as_bool().unwrap()).into(),
                );
            }
        }
        original.validate().unwrap();
        let path = root.path().join(component.filename());
        original.export(&path).unwrap();
        let imported = Profile::import(&path, component).unwrap();
        assert_eq!(encoded(&original), encoded(&imported));
        let other = Component::ALL
            .into_iter()
            .find(|c| *c != component)
            .unwrap();
        assert!(Profile::import(&path, other).is_err());
        // Keep a disabled local profile even if the imported file enables inheritance.
        let mut local = Profile::defaults(component);
        local.set_enabled(false);
        match &local {
            Profile::Minecraft(p) => minecraft::SettingsStore::new(paths.clone())
                .save(p)
                .unwrap(),
            Profile::Sodium(p) => sodium::SettingsStore::new(paths.clone()).save(p).unwrap(),
            Profile::SodiumExtra(p) => extra::SettingsStore::new(paths.clone()).save(p).unwrap(),
            Profile::Xaero(p) => xaero::SettingsStore::new(paths.clone()).save(p).unwrap(),
            Profile::Litematica(p) => crate::litematica_settings::SettingsStore::new(paths.clone())
                .save(p)
                .unwrap(),
            Profile::Extras(p) => crate::extras_settings::SettingsStore::new(paths.clone())
                .save(p)
                .unwrap(),
            Profile::Jei(p) | Profile::Rei(p) | Profile::Emi(p) => {
                recipe::SettingsStore::new(paths.clone(), p.component)
                    .save(p)
                    .unwrap()
            }
        }
        let before = Component::ALL
            .into_iter()
            .filter(|c| *c != component)
            .map(|c| (c, encoded(&Profile::load(&paths, c).unwrap())))
            .collect::<Vec<_>>();
        imported.save(&paths).unwrap();
        let loaded = Profile::load(&paths, component).unwrap();
        let mut expected = imported;
        expected.set_enabled(false);
        assert_eq!(encoded(&loaded), encoded(&expected));
        for (c, bytes) in before {
            assert_eq!(encoded(&Profile::load(&paths, c).unwrap()), bytes);
        }
    }
}
#[test]
fn rejects_wrong_schema_mislabeled_recipe_unknown_values_and_oversized_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("sync.json");
    Profile::defaults(Component::Rei).export(&path).unwrap();
    let valid: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for variant in 0..5 {
        let mut doc = valid.clone();
        match variant {
            0 => doc["schema"] = 2.into(),
            1 => doc["format"] = "another-app".into(),
            2 => doc["profile"]["settings"]["component"] = "jei".into(),
            3 => doc["profile"]["settings"]["values"]["private.favorites"] = json!(["private"]),
            _ => doc["extra"] = true.into(),
        }
        fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        assert!(Profile::import(&path, Component::Rei).is_err(), "{variant}");
    }
    fs::write(&path, vec![b' '; 256 * 1024 + 1]).unwrap();
    assert!(Profile::import(&path, Component::Rei).is_err());
    assert!(fs::read_dir(root.path()).unwrap().count() == 1);
}
#[test]
fn instance_import_reads_all_supported_codecs_and_active_layers_without_writing() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let store = InstanceStore::new(paths.clone());
    store
        .create(&crate::Instance::new("configured".into(), "26.2".into()))
        .unwrap();
    let dir = store.directory("configured").unwrap();
    write(&dir, "options.txt", b"mouseSensitivity:0.75\nkey_key.jei.showRecipe:key.keyboard.u\nkey_gui.xaero_zoom_in:key.keyboard.k\nkey_key.freecam.toggle:key.keyboard.f6\n");
    for (id, version) in [
        ("sodium", "0.8.0"),
        ("sodium-extra", "0.8.0"),
        ("xaerominimap", "26.6.0"),
        ("xaeroworldmap", "1.47.0"),
        ("jei", "30.42.0.236"),
        ("roughlyenoughitems", "26.2.820"),
        ("emi", "1.1.24"),
        ("litematica", "0.29.1"),
    ] {
        jar(&dir, id, version);
    }
    write(
        &dir,
        "config/litematica.json",
        br#"{"Hotkeys":{"addSelectionBox":{"keys":"LEFT_CONTROL,M"}},"Generic":{"customSchematicBaseDirectory":"secret"}}"#,
    );
    write(
        &dir,
        "config/sodium-options.json",
        br#"{"quality":{"weather_quality":"FAST"},"unknown":"private"}"#,
    );
    write(
        &dir,
        "config/sodium-extra-options.json",
        br#"{"animation_settings":{"water":false},"render_settings":{"fog_settings":{"atmospheric":{"distance_chunks":-1}}},"particle_rules":{"private":true}}"#,
    );
    write(
        &dir,
        "config/xaero/minimap/client.cfg",
        b"current_profile = custom\n",
    );
    write(
        &dir,
        "config/xaero/minimap/profiles/custom.cfg",
        b"minimap_zoom = 4\n",
    );
    write(
        &dir,
        "config/xaero/minimap/profiles/default.cfg",
        b"minimap_zoom = 2\n",
    );
    write(
        &dir,
        "config/xaero/world-map/profiles/default.cfg",
        b"zoom_buttons = false\n",
    );
    write(
        &dir,
        "config/jei/client/default/jei-client.ini",
        b"[cheating]\ncheatToHotbarUsingHotkeysEnabled = false\n",
    );
    write(
        &dir,
        "config/jei/client/jei-client.ini",
        b"[cheating]\ncheatToHotbarUsingHotkeysEnabled = true\n",
    );
    write(&dir, "config/roughlyenoughitems/config.json5", br#"{basics:{favorites:[{private:'secret'}],keyBindings:{recipeKeybind:{keyCode:'key.keyboard.y',modifier:2}}}}"#);
    write(&dir, "config/emi.css", b"#general {\n enabled: false;\n}\n");
    let before = snapshot(root.path());
    let previews = from_instance(&store, "configured").unwrap();
    assert_eq!(previews.len(), 9);
    for p in &previews {
        assert!(
            p.result.is_ok(),
            "{}: {:?}",
            p.component.name(),
            p.result.as_ref().err()
        );
        assert!(!p.found.is_empty(), "{}", p.component.name());
    }
    let profiles = previews
        .into_iter()
        .map(|p| p.result.unwrap())
        .collect::<Vec<_>>();
    let values = profiles
        .iter()
        .map(|p| serde_json::to_value(p).unwrap()["settings"]["values"].clone())
        .collect::<Vec<_>>();
    assert_eq!(values[0]["mouseSensitivity"], "0.75");
    assert_eq!(values[1]["quality.weather_quality"], "FAST");
    assert_eq!(values[2]["animation_settings.water"], "false");
    assert_eq!(
        values[2]["render_settings.fog_settings.atmospheric.distance_chunks"],
        "-1"
    );
    assert_eq!(values[3]["minimap.minimap_zoom"], "4");
    assert_eq!(values[3]["minimap.gui.xaero_zoom_in"], "key.keyboard.k");
    assert_eq!(values[4]["cheating.cheatToHotbarUsingHotkeysEnabled"], true);
    assert_eq!(
        values[4]["keys.key.jei.showRecipe"],
        json!(["key.keyboard.u"])
    );
    assert_eq!(
        values[5]["basics.keyBindings.recipeKeybind"],
        json!(["ctrl key.keyboard.y"])
    );
    assert_eq!(values[6]["general.enabled"], false);
    assert_eq!(
        values[7]["Hotkeys"]["addSelectionBox"]["keys"],
        "LEFT_CONTROL,M"
    );
    for profile in &profiles {
        assert!(
            !String::from_utf8(encoded(profile))
                .unwrap()
                .contains("secret")
        );
    }
    assert_eq!(snapshot(root.path()), before);
    // Saving targets only the personal profiles, never the source instance.
    let source_before = snapshot(&dir);
    for profile in profiles {
        profile.save(&paths).unwrap();
    }
    assert_eq!(snapshot(&dir), source_before);
}
#[test]
fn absent_mods_ignore_leftover_configs_and_corrupt_installed_configs_are_not_defaults() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    store
        .create(&crate::Instance::new("empty".into(), "26.2".into()))
        .unwrap();
    let dir = store.directory("empty").unwrap();
    write(&dir, "config/sodium-options.json", b"invalid stale data");
    for p in from_instance(&store, "empty").unwrap() {
        assert!(p.found.is_empty());
        assert_eq!(
            encoded(&p.result.unwrap()),
            encoded(&Profile::defaults(p.component))
        );
    }
    jar(&dir, "sodium", "0.8.0");
    let previews = from_instance(&store, "empty").unwrap();
    assert!(
        previews
            .iter()
            .find(|p| p.component == Component::Sodium)
            .unwrap()
            .result
            .is_err()
    );
    assert!(
        previews
            .iter()
            .filter(|p| p.component != Component::Sodium)
            .all(|p| p.result.is_ok())
    );
    assert!(from_instance(&store, "../empty").is_err());
}
