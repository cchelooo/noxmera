use super::*;
use serde_json::json;
use std::{fs, io::Write};
fn profile(component: Component, values: &[(&str, Value)]) -> Profile {
    Profile {
        schema: 1,
        component,
        enabled: true,
        values: values
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    }
}
fn write(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn jar(root: &Path, id: &str) {
    let path = root.join("mods/renamed.jar");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut jar = zip::ZipWriter::new(fs::File::create(path).unwrap());
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    jar.write_all(json!({"id":id,"version":"99.0.0"}).to_string().as_bytes())
        .unwrap();
    jar.finish().unwrap();
}
#[test]
fn audited_defaults_are_typed_unique_and_bounded() {
    assert_eq!(definitions().len(), 257);
    for component in Component::ALL {
        let p = Profile::defaults(component);
        p.validate().unwrap();
        assert_eq!(
            p.values.len(),
            definitions()
                .iter()
                .filter(|d| d.component == component)
                .count()
        );
        assert!(serde_json::to_vec(&p).unwrap().len() < crate::mod_settings::LIMIT as usize);
    }
}
#[test]
fn rei_json5_preserves_local_data_and_real_modifier_masks() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(dir,"config/roughlyenoughitems/config.json5",br#"{basics:{favorites:[{id:'keep'}],keyBindings:{useNativeKeybinds:false,recipeKeybind:{keyCode:'key.keyboard.r',modifier:0,extra:'kept'}}},advanced:{commands:{giveCommand:'/custom'},future:[1,2]},}"#);
    let p = profile(
        Component::Rei,
        &[(
            "basics.keyBindings.recipeKeybind",
            json!(["ctrl alt shift key.keyboard.k"]),
        )],
    );
    let result = codecs::apply(&p, dir, false, true).unwrap();
    assert_eq!(result.applied.len(), 1);
    let value: Value = json5::from_str(
        &fs::read_to_string(dir.join("config/roughlyenoughitems/config.json5")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        value["basics"]["keyBindings"]["recipeKeybind"]["modifier"],
        7
    );
    assert_eq!(
        value["basics"]["keyBindings"]["recipeKeybind"]["extra"],
        "kept"
    );
    assert_eq!(value["basics"]["favorites"], json!([{"id":"keep"}]));
    assert_eq!(value["advanced"]["commands"]["giveCommand"], "/custom");
    assert_eq!(value["advanced"]["future"], json!([1, 2]));
}
#[test]
fn rei_native_bindings_and_unknown_modifier_bits_wait() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = "config/roughlyenoughitems/config.json5";
    for config in [br#"{"basics":{"keyBindings":{"useNativeKeybinds":true,"recipeKeybind":{"keyCode":"key.keyboard.r","modifier":0}}}}"#.as_slice(),br#"{"basics":{"keyBindings":{"recipeKeybind":{"keyCode":"key.keyboard.r","modifier":8}}}}"#]{
        write(dir,path,config);let p=profile(Component::Rei,&[("basics.keyBindings.recipeKeybind",json!(["ctrl key.keyboard.g"]))]);
        let result=codecs::apply(&p,dir,true,true).unwrap();assert_eq!(result.deferred.len(),1);assert_eq!(fs::read(dir.join(path)).unwrap(),config);
    }
}
#[test]
fn rei_bindings_written_by_rei_apply_with_a_new_cloth_build() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = "config/roughlyenoughitems/config.json5";
    let p = profile(
        Component::Rei,
        &[
            (
                "basics.keyBindings.recipeKeybind",
                json!(["ctrl key.keyboard.r"]),
            ),
            (
                "basics.keyBindings.usageKeybind",
                json!(["ctrl key.keyboard.u"]),
            ),
        ],
    );
    // Cloth not audited (keys_trusted=false): the file REI wrote proves the format.
    write(
        dir,
        path,
        br#"{"basics":{"keyBindings":{"useNativeKeybinds":false,"recipeKeybind":{"keyCode":"key.keyboard.r","modifier":0}}}}"#,
    );
    let result = codecs::apply(&p, dir, true, false).unwrap();
    assert!(result.applied.contains("basics.keyBindings.recipeKeybind"));
    // A binding absent from the file would be created blindly, so it waits.
    assert!(result.deferred.contains("basics.keyBindings.usageKeybind"));
    let value: Value = json5::from_str(&fs::read_to_string(dir.join(path)).unwrap()).unwrap();
    assert_eq!(
        value["basics"]["keyBindings"]["recipeKeybind"]["modifier"],
        2
    );
    assert!(value["basics"]["keyBindings"].get("usageKeybind").is_none());
    // Before the first launch the template is not evidence either.
    let fresh = tempfile::tempdir().unwrap();
    let result = codecs::apply(&p, fresh.path(), true, false).unwrap();
    assert_eq!(result.deferred.len(), 2);
}
#[test]
fn emi_repeated_bindings_and_unknown_comments_survive() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = "config/emi.css";
    write(dir,path,b"/* keep */\n#binds {view-recipes: \"key.keyboard.r\"; /* mouse */ view-recipes: \"key.mouse.left\"; future: \"keep\";}\n#ui {future: 4;}\n");
    let p = profile(
        Component::Emi,
        &[(
            "binds.view-recipes",
            json!([
                "ctrl shift key.keyboard.k",
                "key.mouse.right",
                "alt key.keyboard.g"
            ]),
        )],
    );
    assert_eq!(codecs::apply(&p, dir, true, true).unwrap().applied.len(), 1);
    let bytes = fs::read(dir.join(path)).unwrap();
    let imported = codecs::import(Component::Emi, &dir.join(path), &bytes).unwrap();
    assert_eq!(
        imported.values["binds.view-recipes"],
        p.values["binds.view-recipes"]
    );
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("/* keep */"));
    assert!(text.contains("/* mouse */"));
    assert!(text.contains("future: \"keep\""));
    assert!(text.contains("#ui {future: 4;}"));
    let one = profile(
        Component::Emi,
        &[("binds.view-recipes", json!(["key.keyboard.unknown"]))],
    );
    codecs::apply(&one, dir, false, true).unwrap();
    let updated = fs::read(dir.join(path)).unwrap();
    assert_eq!(
        codecs::import(Component::Emi, &dir.join(path), &updated)
            .unwrap()
            .values["binds.view-recipes"],
        json!(["key.keyboard.unknown"])
    );
}
#[test]
fn ini_layers_use_active_override_and_additions_stay_in_their_sections() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(
        dir,
        "config/jei/client/default/jei-client.ini",
        b"[search]\nsearchModIds = true\n[tooltips]\nshowCreativeTabNamesEnabled = false\n",
    );
    write(
        dir,
        "config/jei/client/jei-client.ini",
        b"# keep\n[search]\nsearchModIds = false # note\nunknown = keep\n",
    );
    write(
        dir,
        "options.txt",
        b"version:5086\nkey_key.forward:key.keyboard.w\n",
    );
    let p = profile(
        Component::Jei,
        &[
            ("search.searchModIds", json!(true)),
            ("search.searchModAliases", json!(false)),
            ("tooltips.showCreativeTabNamesEnabled", json!(true)),
            ("keys.key.jei.showRecipe", json!(["key.keyboard.k"])),
        ],
    );
    assert_eq!(codecs::apply(&p, dir, true, true).unwrap().applied.len(), 4);
    let imported = codecs::import(
        Component::Jei,
        &dir.join("config/jei/client/default/jei-client.ini"),
        &fs::read(dir.join("config/jei/client/default/jei-client.ini")).unwrap(),
    )
    .unwrap();
    for (key, value) in &p.values {
        assert_eq!(&imported.values[key], value, "{key}");
    }
    let text = fs::read_to_string(dir.join("config/jei/client/jei-client.ini")).unwrap();
    assert!(text.contains("# note"));
    assert!(text.contains("unknown = keep"));
    let options = fs::read_to_string(dir.join("options.txt")).unwrap();
    assert!(options.contains("key_key.forward:key.keyboard.w"));
    assert!(options.contains("key_key.jei.showRecipe:key.keyboard.k"));
    assert!(!options.contains("[key_key]"));
}
#[test]
fn unknown_formats_only_patch_present_typed_fields() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(
        dir,
        "config/emi.css",
        b"#general { enabled: true; help-level: future-value; future: false;}\n",
    );
    let p = profile(
        Component::Emi,
        &[
            ("general.enabled", json!(false)),
            ("general.help-level", json!("normal")),
            ("ui.center-search-bar", json!(false)),
        ],
    );
    let result = codecs::apply(&p, dir, false, true).unwrap();
    assert_eq!(result.applied.len(), 1);
    assert_eq!(result.deferred.len(), 2);
    let text = fs::read_to_string(dir.join("config/emi.css")).unwrap();
    assert!(text.contains("enabled: false"));
    assert!(text.contains("help-level: future-value"));
    assert!(!text.contains("center-search"));
}
#[test]
fn malformed_duplicate_deep_and_changed_types_are_kept() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = "config/roughlyenoughitems/config.json5";
    let p = profile(Component::Rei, &[("basics.overlayVisible", json!(false))]);
    for content in [
        "{bad",
        "{basics:{overlayVisible:true,overlayVisible:false}}",
        &format!("{}{}", "[".repeat(70), "]".repeat(70)),
    ] {
        write(dir, path, content.as_bytes());
        assert!(codecs::apply(&p, dir, true, true).is_err());
        assert_eq!(fs::read_to_string(dir.join(path)).unwrap(), content);
    }
    let changed = b"{basics:{overlayVisible:'future'}}";
    write(dir, path, changed);
    assert_eq!(
        codecs::apply(&p, dir, true, true).unwrap().deferred.len(),
        1
    );
    assert_eq!(fs::read(dir.join(path)).unwrap(), changed);
}
#[test]
fn pending_fields_are_consumed_once_and_absent_mods_wait() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let p = profile(
        Component::Emi,
        &[
            ("general.enabled", json!(false)),
            ("ui.center-search-bar", json!(false)),
        ],
    );
    write(
        dir,
        Component::Emi.pending(),
        &serde_json::to_vec(&p).unwrap(),
    );
    // Absent viewer: nothing reported as pending compatibility, marker kept.
    assert_eq!(apply_pending(dir, Component::Emi).unwrap(), (0, 0));
    assert!(dir.join(Component::Emi.pending()).exists());
    jar(dir, "emi");
    write(dir, "config/emi.css", b"#general {enabled: true;}\n");
    assert_eq!(apply_pending(dir, Component::Emi).unwrap(), (1, 1));
    write(
        dir,
        "config/emi.css",
        b"#general {enabled: true;}\n#ui {center-search-bar: true;}\n",
    );
    assert_eq!(apply_pending(dir, Component::Emi).unwrap(), (1, 0));
    assert!(!dir.join(Component::Emi.pending()).exists());
    assert!(
        fs::read_to_string(dir.join("config/emi.css"))
            .unwrap()
            .contains("enabled: true")
    );
}
#[test]
fn each_profile_inherits_only_when_saved_and_enabled() {
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    for component in Component::ALL {
        let settings = SettingsStore::new(store.paths().clone(), component);
        let mut p = Profile::defaults(component);
        p.enabled = component != Component::Rei;
        settings.save(&p).unwrap();
    }
    store
        .create(&crate::Instance::new("New".into(), "26.2".into()))
        .unwrap();
    let dir = store.directory("New").unwrap();
    assert!(dir.join(Component::Jei.pending()).is_file());
    assert!(!dir.join(Component::Rei.pending()).exists());
    assert!(dir.join(Component::Emi.pending()).is_file());
}
#[test]
fn sidebar_duplicates_and_profile_cross_mod_values_are_rejected() {
    let mut p = Profile::defaults(Component::Emi);
    p.values.insert(
        "ui.left-sidebar-subpanels".into(),
        json!([{"page":"favorites","rows":4}]),
    );
    assert!(p.validate().is_err());
    let mut p = Profile::defaults(Component::Jei);
    p.values.insert("general.enabled".into(), json!(true));
    assert!(p.validate().is_err());
}

#[test]
fn partial_sidebar_retry_keeps_conflicting_local_pages() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let original = b"#ui {left-sidebar-pages: favorites;left-sidebar-subpanels: index 4;}\n";
    write(dir, "config/emi.css", original);
    let p = profile(
        Component::Emi,
        &[("ui.left-sidebar-pages", json!(["index"]))],
    );
    let result = codecs::apply(&p, dir, true, true).unwrap();
    assert_eq!(result.deferred.len(), 1);
    assert_eq!(fs::read(dir.join("config/emi.css")).unwrap(), original);
}

#[test]
#[ignore = "opt-in, reads only the three explicitly prepared reference instances"]
fn inspect_prepared_recipe_instances_without_writing() {
    use sha2::{Digest, Sha256};
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_RECIPE_INSTANCES").expect("NOXMERA_RECIPE_INSTANCES"),
    );
    for (component, name, config) in [
        (
            Component::Jei,
            "26.2",
            "config/jei/client/default/jei-client.ini",
        ),
        (
            Component::Rei,
            "26.2(2)",
            "config/roughlyenoughitems/config.json5",
        ),
        (Component::Emi, "26.2(3)", "config/emi.css"),
    ] {
        let source = root.join(name);
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let before = fs::read(source.join(config)).unwrap();
        let hash = Sha256::digest(&before);
        fs::create_dir(dir.join("mods")).unwrap();
        for entry in fs::read_dir(source.join("mods")).unwrap() {
            let p = entry.unwrap().path();
            if p.extension().is_some_and(|v| v == "jar") {
                fs::copy(&p, dir.join("mods").join(p.file_name().unwrap())).unwrap();
            }
        }
        write(dir, config, &before);
        if component == Component::Jei {
            write(
                dir,
                "options.txt",
                &fs::read(source.join("options.txt")).unwrap(),
            );
        }
        let settings = SettingsStore::new(LauncherPaths::new(temp.path()), component);
        let mut profile = settings.import(&source.join(config)).unwrap();
        let key = match component {
            Component::Jei => "search.searchModIds",
            Component::Rei => "basics.overlayVisible",
            Component::Emi => "general.enabled",
        };
        profile.values.insert(key.into(), json!(false));
        let result = apply_to(&profile, dir).unwrap();
        assert_eq!(result.deferred.len(), 0, "{}", component.name());
        assert!(result.applied.contains(key));
        let imported = settings.import(&dir.join(config)).unwrap();
        assert_eq!(
            imported.values,
            profile.values,
            "{} applied configuration",
            component.name()
        );
        // Exact audited classes must also support creating config before first launch.
        let fresh = tempfile::tempdir().unwrap();
        fs::create_dir(fresh.path().join("mods")).unwrap();
        for entry in fs::read_dir(dir.join("mods")).unwrap() {
            let p = entry.unwrap().path();
            fs::copy(&p, fresh.path().join("mods").join(p.file_name().unwrap())).unwrap();
        }
        let expected_keys = profile
            .values
            .keys()
            .filter(|k| k.starts_with("keys."))
            .count();
        let created = apply_to(&profile, fresh.path()).unwrap();
        assert_eq!(
            created.deferred.len(),
            expected_keys,
            "{} first launch",
            component.name()
        );
        let created_path = if component == Component::Jei {
            "config/jei/client/jei-client.ini"
        } else {
            config
        };
        let imported = settings.import(&fresh.path().join(created_path)).unwrap();
        for (key, value) in &profile.values {
            if !created.deferred.contains(key) {
                assert_eq!(
                    imported.values.get(key),
                    Some(value),
                    "{} new configuration: {key}",
                    component.name()
                );
            }
        }
        assert_eq!(
            Sha256::digest(fs::read(source.join(config)).unwrap()),
            hash,
            "reference modified"
        );
        println!(
            "{}: {} preferences round-tripped; reference unchanged",
            component.name(),
            result.applied.len()
        );
    }
}

#[test]
#[ignore = "opt-in, copies explicitly listed REI instances to temporary folders"]
fn rei_modifier_bindings_apply_to_real_instances() {
    use sha2::{Digest, Sha256};
    let config = "config/roughlyenoughitems/config.json5";
    let list = std::env::var_os("NOXMERA_REI_KEY_INSTANCES").expect("NOXMERA_REI_KEY_INSTANCES");
    let p = profile(
        Component::Rei,
        &[
            (
                "basics.keyBindings.recipeKeybind",
                json!(["ctrl key.keyboard.r"]),
            ),
            (
                "basics.keyBindings.usageKeybind",
                json!(["ctrl key.keyboard.u"]),
            ),
        ],
    );
    for source in std::env::split_paths(&list) {
        let before = fs::read(source.join(config)).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::create_dir(dir.join("mods")).unwrap();
        for entry in fs::read_dir(source.join("mods")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|v| v == "jar") {
                fs::copy(&path, dir.join("mods").join(path.file_name().unwrap())).unwrap();
            }
        }
        write(dir, config, &before);
        let result = apply_to(&p, dir).unwrap();
        assert_eq!(result.deferred.len(), 0, "{}", source.display());
        let value: Value = json5::from_str(&fs::read_to_string(dir.join(config)).unwrap()).unwrap();
        for key in ["recipeKeybind", "usageKeybind"] {
            assert_eq!(value["basics"]["keyBindings"][key]["modifier"], 2);
        }
        assert_eq!(
            Sha256::digest(fs::read(source.join(config)).unwrap()),
            Sha256::digest(&before),
            "reference modified"
        );
        println!(
            "{}: Ctrl bindings applied; reference unchanged",
            source.display()
        );
    }
}

#[test]
fn existing_application_respects_reservations_and_leaves_other_instances_alone() {
    let temp = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(temp.path());
    let instances = InstanceStore::new(paths.clone());
    for name in ["idle", "running", "absent"] {
        instances
            .create(&crate::Instance::new(name.into(), "26.2".into()))
            .unwrap();
    }
    for name in ["idle", "running"] {
        let dir = instances.directory(name).unwrap();
        jar(&dir, "emi");
        write(
            &dir,
            "config/emi.css",
            b"#general {enabled: true; future: false;}\n",
        );
    }
    let p = profile(Component::Emi, &[("general.enabled", json!(false))]);
    let mut last = ApplyProgress::default();
    let progress = std::cell::RefCell::new(&mut last);
    let report = SettingsStore::new(paths, Component::Emi)
        .apply_existing(
            &p,
            |name| {
                if name == "running" {
                    Err("busy".into())
                } else {
                    Ok(())
                }
            },
            |p| **progress.borrow_mut() = p,
        )
        .unwrap();
    assert_eq!((report.applied, report.skipped, report.failed), (1, 1, 1));
    assert_eq!(last.completed, last.total);
    assert!(
        fs::read_to_string(instances.directory("idle").unwrap().join("config/emi.css"))
            .unwrap()
            .contains("enabled: false")
    );
    assert!(
        fs::read_to_string(
            instances
                .directory("running")
                .unwrap()
                .join("config/emi.css")
        )
        .unwrap()
        .contains("enabled: true")
    );
    assert!(
        !instances
            .directory("absent")
            .unwrap()
            .join("config")
            .exists()
    );
}

#[cfg(feature = "network")]
#[test]
fn modpack_and_global_personal_sync_accept_recipe_only_profiles() {
    let temp = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(temp.path());
    let instances = InstanceStore::new(paths.clone());
    let p = profile(Component::Emi, &[("general.enabled", json!(false))]);
    SettingsStore::new(paths, Component::Emi).save(&p).unwrap();
    instances
        .create(&crate::Instance::new("pack".into(), "26.2".into()))
        .unwrap();
    let dir = instances.directory("pack").unwrap();
    jar(&dir, "emi");
    write(&dir, "config/emi.css", b"#general {enabled: true;}\n");
    crate::mod_catalog::modpack::stage_sync(&instances, &dir, "26.2").unwrap();
    assert!(
        fs::read_to_string(dir.join("config/emi.css"))
            .unwrap()
            .contains("enabled: false")
    );
    write(&dir, "config/emi.css", b"#general {enabled: true;}\n");
    crate::global::reapply_personal_sync(&instances, "pack", &Default::default()).unwrap();
    assert!(
        fs::read_to_string(dir.join("config/emi.css"))
            .unwrap()
            .contains("enabled: false")
    );
    // A damaged adapter does not prevent processing the next viewer before launch.
    write(&dir, Component::Jei.pending(), b"broken");
    write(
        &dir,
        Component::Emi.pending(),
        &serde_json::to_vec(&p).unwrap(),
    );
    write(&dir, "config/emi.css", b"#general {enabled: true;}\n");
    let messages = crate::mod_settings::prepare_pending(&dir, "26.2");
    assert!(
        messages
            .iter()
            .any(|m| m.contains("JEI:") && m.contains("retry"))
    );
    assert!(
        fs::read_to_string(dir.join("config/emi.css"))
            .unwrap()
            .contains("enabled: false")
    );
    assert_eq!(
        fs::read(dir.join(Component::Jei.pending())).unwrap(),
        b"broken"
    );
}
#[test]
fn rei_without_local_recipes_neither_creates_nor_templates_the_missing_setting() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let p = profile(
        Component::Rei,
        &[
            ("advanced.miscellaneous.forceLocalRecipes", json!("ALWAYS")),
            ("advanced.miscellaneous.cachingDisplayLookup", json!(false)),
        ],
    );
    let variant = codecs::Variant {
        absent: &["advanced.miscellaneous.forceLocalRecipes"],
        ..Default::default()
    };
    let result = codecs::apply_with(&p, dir, true, true, variant).unwrap();
    assert!(
        result
            .applied
            .contains("advanced.miscellaneous.cachingDisplayLookup")
    );
    assert!(
        result
            .deferred
            .contains("advanced.miscellaneous.forceLocalRecipes")
    );
    let path = "config/roughlyenoughitems/config.json5";
    let value: Value = json5::from_str(&fs::read_to_string(dir.join(path)).unwrap()).unwrap();
    let misc = &value["advanced"]["miscellaneous"];
    assert_eq!(misc["cachingDisplayLookup"], false);
    assert!(misc.get("forceLocalRecipes").is_none());
    // The rest of the audited template is kept.
    assert!(misc.get("clickableRecipeArrows").is_some());
}
#[test]
fn jei_19_writes_and_imports_the_resource_location_name() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = "config/jei/client/jei-client.ini";
    let p = profile(
        Component::Jei,
        &[
            ("search.identifierSearchMode", json!("ENABLED")),
            ("search.colorSearchMode", json!("ENABLED")),
        ],
    );
    let variant = codecs::Variant {
        renamed: codecs::JEI_RESOURCE_LOCATION,
        ..Default::default()
    };
    // First launch: no file yet, the audited build creates both under its own names.
    let result = codecs::apply_with(&p, dir, true, true, variant).unwrap();
    assert_eq!(result.applied.len(), 2);
    let text = fs::read_to_string(dir.join(path)).unwrap();
    assert!(text.contains("resourceLocationSearchMode = ENABLED"));
    assert!(!text.contains("identifierSearchMode"));
    // Importing that instance reads the old name back as the Noxmera key.
    let imported = codecs::import(Component::Jei, &dir.join(path), text.as_bytes()).unwrap();
    assert_eq!(
        imported.values["search.identifierSearchMode"],
        json!("ENABLED")
    );
}
