use super::*;
use serde_json::json;
use std::{fs, io::Write};

/// 1.16.1 shape: hotkeys carry their activation settings.
const LEGACY: &str = r##"{
  "Generic": {"easyPlaceMode": false, "customSchematicBaseDirectory": "C:/Users/me/schematics",
              "customSchematicBaseDirectoryEnabled": true, "pasteNbtRestoreBehavior": "none",
              "pickBlockableSlots": "1,2,3", "list": ["a"]},
  "Hotkeys": {"addSelectionBox": {"keys": "M,A", "settings": {"activate_on": "PRESS", "context": "INGAME",
              "allow_empty": false, "allow_extra_keys": false, "order_sensitive": true, "exclusive": false, "cancel": true}},
              "openGuiMainMenu": {"keys": "M"}, "broken": {"keys": "NOT_A_KEY"}},
  "Visuals": {"enableRendering": true, "ghostBlockAlpha": 0.5},
  "Colors": {"areaSelectionBoxSideColor": "#30FFFFFF"},
  "Unknown": {"x": 1}
}"##;
/// 26.x shape: toggles with their own hotkey; settings omitted when default.
const MODERN: &str = r##"{
  "Generic": {"easyPlaceMode": {"enabled": true, "hotkey": {"keys": "LEFT_CONTROL,RETURN"}}},
  "Hotkeys": {"addSelectionBox": {"keys": "KP_MINUS"}, "toolPlaceCorner1": {"keys": "BUTTON_1"}}
}"##;

fn store(root: &Path) -> (InstanceStore, SettingsStore) {
    let paths = LauncherPaths::new(root);
    (InstanceStore::new(paths.clone()), SettingsStore::new(paths))
}
fn jar(path: &Path, id: &str, modern: bool) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    write!(zip, r#"{{"id":"{id}","version":"1"}}"#).unwrap();
    if modern {
        zip.start_file(
            "fi/dy/masa/malilib/util/input/KeyCodes.class",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    }
    zip.finish().unwrap();
}
fn litematica(directory: &Path, modern: bool) {
    fs::create_dir_all(directory.join("mods")).unwrap();
    jar(
        &directory.join("mods/litematica-fabric.jar"),
        "litematica",
        false,
    );
    jar(
        &directory.join("mods/malilib-fabric.jar"),
        "malilib",
        modern,
    );
}
fn config(directory: &Path) -> Value {
    serde_json::from_slice(&fs::read(directory.join(CONFIG)).unwrap()).unwrap()
}

#[test]
fn import_keeps_shareable_options_and_normalizes_key_names() {
    let legacy = Profile::from_config(LEGACY.as_bytes()).unwrap();
    // Folders, lists, invalid keys and unknown categories never enter the profile.
    let generic = &legacy.values["Generic"];
    assert!(!generic.contains_key("customSchematicBaseDirectory"));
    assert!(!generic.contains_key("customSchematicBaseDirectoryEnabled"));
    assert!(!generic.contains_key("list"));
    assert!(generic.contains_key("pickBlockableSlots"));
    assert!(!legacy.values["Hotkeys"].contains_key("broken"));
    assert!(!legacy.values.contains_key("Unknown"));
    assert_eq!(legacy.hotkey("addSelectionBox"), Some("M,A"));
    assert_eq!(legacy.values["Colors"].len(), 1);
    let modern = Profile::from_config(MODERN.as_bytes()).unwrap();
    // Stored in the spelling every malilib reads.
    assert_eq!(modern.hotkey("addSelectionBox"), Some("KP_SUBTRACT"));
    assert_eq!(
        modern.values["Generic"]["easyPlaceMode"]["hotkey"]["keys"],
        "LEFT_CONTROL,ENTER"
    );
    assert!(Profile::from_config(b"{\"Generic\":{}}").is_err());
    assert!(Profile::from_config(b"[]").is_err());
}

fn target(version: &str, modern_keys: bool) -> Target {
    Target {
        modern_keys,
        version: Some(version.into()),
    }
}

#[test]
fn merge_updates_only_shared_options_and_waits_on_incompatible_ones() {
    let mut profile = Profile::from_config(MODERN.as_bytes()).unwrap();
    profile
        .set_hotkey("executeOperation", Some("MEDIA_PLAY"))
        .unwrap();
    // Existing 1.16 file: activation settings stay, other options stay.
    let (output, selection) = profile
        .merge(
            Some(LEGACY.as_bytes()),
            &target("0.0.0-dev.20200720", false),
        )
        .unwrap();
    let output: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(output["Hotkeys"]["addSelectionBox"]["keys"], "KP_SUBTRACT");
    assert_eq!(
        output["Hotkeys"]["addSelectionBox"]["settings"]["context"],
        "INGAME"
    );
    assert_eq!(output["Hotkeys"]["toolPlaceCorner1"]["keys"], "BUTTON_1");
    assert_eq!(
        output["Generic"]["customSchematicBaseDirectory"],
        "C:/Users/me/schematics"
    );
    assert_eq!(output["Visuals"]["ghostBlockAlpha"], 0.5);
    // A toggle saved from 26.x sets the older plain boolean; media keys do
    // not exist before malilib 26.3.
    assert_eq!(output["Generic"]["easyPlaceMode"], true);
    assert!(selection.applied.contains("Generic.easyPlaceMode"));
    assert!(selection.deferred.contains("Hotkeys.executeOperation"));
    assert!(selection.applied.contains("Hotkeys.addSelectionBox"));
    // 26.3: current spelling, and a new file holds only the shared options.
    let (output, selection) = profile.merge(None, &target("0.29.1", true)).unwrap();
    let output: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        output["Hotkeys"]["addSelectionBox"],
        json!({"keys": "KP_MINUS"})
    );
    assert_eq!(output["Hotkeys"]["executeOperation"]["keys"], "MEDIA_PLAY");
    assert!(selection.deferred.is_empty());
    // Profiles saved with the removed per-tab switch still load.
    let saved =
        serde_json::json!({"schema": 1, "enabled": true, "categories": ["Hotkeys"], "values": {}});
    assert_eq!(
        read_profile(&serde_json::to_vec(&saved).unwrap()).unwrap(),
        Profile::default()
    );
    assert!(
        profile
            .merge(Some(b"not json"), &target("0.29.1", true))
            .is_err()
    );
}

#[test]
fn booleans_take_the_shape_of_each_litematica_version() {
    // A plain boolean in 1.21, a toggle with its own hotkey since 26.1.
    let d = definitions()
        .iter()
        .find(|d| d.toggle_since.as_deref() == Some("0.27.14"))
        .unwrap();
    assert_eq!(d.kind, Kind::Toggle);
    let mut profile = Profile::default();
    profile
        .set(&d.category, &d.name, Some(json!(false)))
        .unwrap();
    let written = |profile: &Profile, previous: Option<&str>, version: &str| {
        let (output, selection) = profile
            .merge(
                previous.map(str::as_bytes),
                &target(version, version.starts_with("0.2")),
            )
            .unwrap();
        assert!(selection.deferred.is_empty());
        let output: Value = serde_json::from_slice(&output).unwrap();
        output[&d.category][&d.name].clone()
    };
    assert_eq!(written(&profile, None, "0.19.61"), json!(false));
    assert_eq!(written(&profile, None, "0.29.1")["enabled"], false);
    assert!(written(&profile, None, "0.29.1")["hotkey"]["keys"].is_string());
    // An existing toggle keeps its hotkey; an existing boolean stays boolean.
    let toggle = format!(
        r#"{{"{}":{{"{}":{{"enabled":true,"hotkey":{{"keys":"LEFT_ALT,T"}}}}}}}}"#,
        d.category, d.name
    );
    assert_eq!(
        written(&profile, Some(&toggle), "0.29.1"),
        json!({"enabled": false, "hotkey": {"keys": "LEFT_ALT,T"}})
    );
    let boolean = format!(r#"{{"{}":{{"{}":true}}}}"#, d.category, d.name);
    assert_eq!(written(&profile, Some(&boolean), "0.19.61"), json!(false));
    // A toggle edited here (with keys) still writes a boolean where needed.
    profile
        .set(
            &d.category,
            &d.name,
            Some(json!({"enabled": true, "hotkey": {"keys": "LEFT_ALT,T"}})),
        )
        .unwrap();
    assert_eq!(written(&profile, None, "0.19.61"), json!(true));
    assert_eq!(
        written(&profile, None, "0.29.1")["hotkey"]["keys"],
        "LEFT_ALT,T"
    );
    // Values follow each definition's type, range and choices.
    assert!(
        profile
            .set("Visuals", "renderFakeLightingLevel", Some(json!(99)))
            .is_err()
    );
    profile
        .set("Visuals", "renderFakeLightingLevel", Some(json!(7)))
        .unwrap();
    assert!(
        profile
            .set("InfoOverlays", "defaultSelectionMode", Some(json!("other")))
            .is_err()
    );
    profile
        .set(
            "InfoOverlays",
            "defaultSelectionMode",
            Some(json!("normal")),
        )
        .unwrap();
    assert!(
        profile
            .set("Colors", "areaSelectionBoxSideColor", Some(json!("red")))
            .is_err()
    );
    profile
        .set(
            "Colors",
            "areaSelectionBoxSideColor",
            Some(json!("#80FF0000")),
        )
        .unwrap();
}

#[test]
fn hotkey_edits_are_validated_and_can_return_to_the_instance_default() {
    let mut profile = Profile::default();
    profile
        .set_hotkey("addSelectionBox", Some("LEFT_CONTROL,M"))
        .unwrap();
    profile.set_hotkey("openGuiMainMenu", Some("")).unwrap();
    assert_eq!(profile.hotkey("openGuiMainMenu"), Some(""));
    assert!(profile.set_hotkey("addSelectionBox", Some("M,M")).is_err());
    assert!(profile.set_hotkey("addSelectionBox", Some("NOPE")).is_err());
    assert!(
        profile
            .set_hotkey("addSelectionBox", Some("A,B,C,D,E,F,G,H,I"))
            .is_err()
    );
    profile.set_hotkey("addSelectionBox", None).unwrap();
    profile.set_hotkey("openGuiMainMenu", None).unwrap();
    assert!(profile.values.is_empty());
    profile.validate().unwrap();
    let mut private = Profile::default();
    private
        .values
        .entry("Generic".into())
        .or_default()
        .insert("customSchematicBaseDirectory".into(), json!("C:/x"));
    assert!(private.validate().is_err());
    let hotkeys = definitions()
        .iter()
        .filter(|d| d.kind == Kind::Hotkey)
        .count();
    assert_eq!(hotkeys, 78);
    assert!(
        definitions()
            .iter()
            .all(|d| !d.english.is_empty() && d.accepts(&d.default_value()))
    );
    assert!(definition("Generic", "customSchematicBaseDirectoryEnabled").is_none());
    assert_eq!(label("addSelectionBox"), "Add selection box");
}

#[test]
fn captured_minecraft_keys_map_to_malilib_names() {
    for (minecraft, malilib) in [
        ("key.keyboard.m", "M"),
        ("key.keyboard.left.control", "LEFT_CONTROL"),
        ("key.keyboard.right.shift", "RIGHT_SHIFT"),
        ("key.keyboard.page.up", "PAGE_UP"),
        ("key.keyboard.keypad.subtract", "KP_SUBTRACT"),
        ("key.keyboard.keypad.multiply", "KP_MULTIPLY"),
        ("key.keyboard.grave.accent", "GRAVE_ACCENT"),
        ("key.keyboard.enter", "ENTER"),
        ("key.keyboard.f3", "F3"),
        ("key.keyboard.7", "7"),
        ("key.keyboard.left.win", "LEFT_SUPER"),
        ("key.mouse.left", "BUTTON_1"),
        ("key.mouse.middle", "BUTTON_3"),
        ("key.mouse.5", "BUTTON_5"),
    ] {
        assert_eq!(key_from_minecraft(minecraft).as_deref(), Some(malilib));
    }
    assert!(key_from_minecraft("key.keyboard.unknown").is_none());
    assert!(key_from_minecraft("key.mouse.9").is_none());
    assert_eq!(keys_label("LEFT_CONTROL,M"), "LEFT CONTROL + M");
}

#[test]
fn new_instances_inherit_on_launch_and_apply_existing_updates_files() {
    let temp = tempfile::tempdir().unwrap();
    let (instances, settings) = store(temp.path());
    let mut profile = Profile::from_config(LEGACY.as_bytes()).unwrap();
    profile
        .set_hotkey("addSelectionBox", Some("LEFT_ALT,A"))
        .unwrap();
    settings.save(&profile).unwrap();
    instances
        .create(&crate::Instance::new("New".into(), "26.3".into()))
        .unwrap();
    let directory = instances.directory("New").unwrap();
    // Without Litematica the profile waits; nothing is written.
    assert!(directory.join(PENDING).is_file());
    assert!(!apply_pending(&directory).unwrap());
    assert!(!directory.join(CONFIG).exists());
    litematica(&directory, true);
    assert!(apply_pending(&directory).unwrap());
    assert!(!directory.join(PENDING).exists());
    let written = config(&directory);
    assert_eq!(written["Hotkeys"]["addSelectionBox"]["keys"], "LEFT_ALT,A");
    assert_eq!(written["Visuals"]["ghostBlockAlpha"], 0.5);
    assert!(
        written["Generic"]
            .get("customSchematicBaseDirectory")
            .is_none()
    );
    // Explicit apply on a played 1.16 instance keeps its own other options.
    instances
        .create(&crate::Instance::new("Old".into(), "1.16.1".into()))
        .unwrap();
    let old = instances.directory("Old").unwrap();
    fs::remove_file(old.join(PENDING)).unwrap();
    litematica(&old, false);
    fs::create_dir_all(old.join("config")).unwrap();
    fs::write(old.join(CONFIG), LEGACY).unwrap();
    profile
        .set_hotkey("toolPlaceCorner1", Some("RETURN"))
        .unwrap();
    let report = settings
        .apply_existing(&profile, |_| Ok(()), |_| {})
        .unwrap();
    assert_eq!((report.applied, report.failed), (2, 0));
    let written = config(&old);
    assert_eq!(written["Hotkeys"]["toolPlaceCorner1"]["keys"], "ENTER");
    assert_eq!(
        written["Hotkeys"]["addSelectionBox"]["settings"]["cancel"],
        true
    );
    assert_eq!(
        written["Generic"]["customSchematicBaseDirectory"],
        "C:/Users/me/schematics"
    );
    assert_eq!(
        config(&directory)["Hotkeys"]["toolPlaceCorner1"]["keys"],
        "RETURN"
    );
    // Disabled or empty profiles are not inherited.
    profile.enabled = false;
    settings.save(&profile).unwrap();
    instances
        .create(&crate::Instance::new("Later".into(), "26.3".into()))
        .unwrap();
    assert!(!instances.directory("Later").unwrap().join(PENDING).exists());
}

/// Real configs, read-only: `NOXMERA_LITEMATICA_PROBE` lists `litematica.json`
/// paths separated by `;`. Each imports and merges into every other.
#[test]
#[ignore = "Reads real Litematica configs"]
fn real_config_probe() {
    let paths: Vec<_> = std::env::var("NOXMERA_LITEMATICA_PROBE")
        .unwrap()
        .split(';')
        .map(std::path::PathBuf::from)
        .collect();
    for source in &paths {
        let profile = Profile::from_config(&fs::read(source).unwrap()).unwrap();
        let counts: Vec<_> = profile
            .values
            .iter()
            .map(|(c, o)| format!("{c}={}", o.len()))
            .collect();
        for target in &paths {
            for modern in [false, true] {
                let (output, selection) = profile
                    .merge(
                        Some(&fs::read(target).unwrap()),
                        &Target {
                            modern_keys: modern,
                            version: None,
                        },
                    )
                    .unwrap();
                let _: Value = serde_json::from_slice(&output).unwrap();
                println!(
                    "Litematica probe: {} -> {} modern={modern}: {} [{}] applied={} deferred={:?}",
                    source.display(),
                    target.display(),
                    counts.join(" "),
                    output.len(),
                    selection.applied.len(),
                    selection.deferred
                );
            }
        }
    }
}
