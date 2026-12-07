use super::*;
use crate::LauncherPaths;

fn fixture(root: &Path, loader: Option<&str>) -> InstanceStore {
    let store = InstanceStore::new(LauncherPaths::new(root.join("Noxmera")));
    let mut instance = Instance::new("Test ñ".into(), "26.3".into());
    instance.loader = loader.map(str::to_owned);
    instance.loader_version = loader.map(|_| "0.19.5".into());
    store.create(&instance).unwrap();
    let directory = store.directory(&instance.name).unwrap();
    for (path, bytes) in [
        ("mods/example.jar", b"mod".as_slice()),
        ("config/test.toml", b"setting=true"),
        ("saves/World/level.dat", b"world"),
        ("options.txt", b"fov:0.5\n"),
        ("noxmera-launch.log", b"private log"),
        ("noxmera-playtime.json", b"{}"),
        ("noxmera-activity.json", b"{}"),
        (".noxmera-fullscreen-settings", b"1\n"),
        (".noxmera-sodium-settings.json", b"{}"),
        (".noxmera-sodium-extra-settings.json", b"{}"),
        (".noxmera-litematica-settings.json", b"{}"),
        (".noxmera-xaero-minimap-settings.json", b"{}"),
        (".noxmera-xaero-worldmap-settings.json", b"{}"),
    ] {
        let path = directory.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    store
}
fn cancel() -> AtomicBool {
    AtomicBool::new(false)
}
fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    for (name, data) in entries {
        zip.start_file(*name, FileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}
fn pack() -> Vec<u8> {
    serde_json::to_vec(&json!({"formatVersion":1,"components":[{"uid":"net.minecraft","version":"26.3"},{"uid":"net.fabricmc.intermediary","version":"26.3","dependencyOnly":true},{"uid":"net.fabricmc.fabric-loader","version":"0.19.5"}]})).unwrap()
}

#[test]
fn zip_icon_is_a_bounded_reference_not_a_temporary_extracted_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Art.zip");
    make_zip(
        &path,
        &[
            (
                "Profile/instance.cfg",
                b"InstanceType=OneSix\nname=Art\niconKey=Portrait\n",
            ),
            ("Profile/mmc-pack.json", &pack()),
            ("Profile/Portrait.png", b"picture fixture"),
        ],
    );
    let candidate = inspect_zip(&path).unwrap();
    let icon = candidate.icon.unwrap();
    assert!(
        matches!(&icon, super::super::SourceIcon::Archive { entry, .. } if entry == "Profile/Portrait.png")
    );
    assert_eq!(
        super::super::source_icon_bytes(&icon).unwrap(),
        (b"picture fixture".to_vec(), "png".into())
    );
    assert!(!root.path().join("Profile").try_exists().unwrap());
}

#[test]
fn export_and_import_roundtrip_uses_prism_layout_and_keeps_data_independent() {
    let root = tempfile::tempdir().unwrap();
    let store = fixture(root.path(), Some("fabric"));
    store.record_play_time("Test ñ", 7200).unwrap();
    store.record_play_time("Test ñ", 45).unwrap();
    let target = root.path().join("Export.zip");
    export_zip(&store, "Test ñ", &target, &cancel(), |_| {}).unwrap();
    let mut zip = ZipArchive::new(File::open(&target).unwrap()).unwrap();
    for name in [
        "instance.cfg",
        "mmc-pack.json",
        "noxmera-playtime.json",
        "minecraft/mods/example.jar",
        "minecraft/saves/World/level.dat",
        "minecraft/options.txt",
    ] {
        assert!(zip.by_name(name).is_ok(), "{name}");
    }
    assert!(zip.by_name("minecraft/instance.json").is_err());
    assert!(zip.by_name("minecraft/noxmera-launch.log").is_err());
    assert!(zip.by_name("minecraft/noxmera-playtime.json").is_err());
    assert!(
        zip.by_name("minecraft/.noxmera-fullscreen-settings")
            .is_err()
    );
    assert!(
        zip.by_name("minecraft/.noxmera-sodium-settings.json")
            .is_err()
    );
    assert!(
        zip.by_name("minecraft/.noxmera-xaero-minimap-settings.json")
            .is_err()
    );
    assert!(
        zip.by_name("minecraft/.noxmera-xaero-worldmap-settings.json")
            .is_err()
    );
    assert!(
        zip.by_name("minecraft/.noxmera-sodium-extra-settings.json")
            .is_err()
    );
    assert!(
        zip.by_name("minecraft/.noxmera-litematica-settings.json")
            .is_err()
    );
    assert!(zip.by_name("minecraft/noxmera-activity.json").is_err());
    drop(zip);
    let candidate = inspect_zip(&target).unwrap();
    assert_eq!(candidate.instance.name, "Test ñ");
    assert_eq!(candidate.instance.loader.as_deref(), Some("fabric"));
    assert_eq!(candidate.instance.loader_version.as_deref(), Some("0.19.5"));
    let imported =
        crate::instance_import::import_instance(&store, &candidate, &cancel(), |_| {}).unwrap();
    assert_eq!(imported.name, "Test ñ(2)");
    assert_eq!(
        store.play_time(&imported.name).unwrap(),
        crate::playtime::PlayTime {
            total_seconds: 7245,
            last_seconds: 45,
            sessions: 2,
        }
    );
    store.record_play_time(&imported.name, 15).unwrap();
    assert_eq!(store.play_time("Test ñ").unwrap().total_seconds, 7245);
    let second_zip = root.path().join("Second.zip");
    export_zip(&store, &imported.name, &second_zip, &cancel(), |_| {}).unwrap();
    let second = inspect_zip(&second_zip).unwrap();
    let restored =
        crate::instance_import::import_instance(&store, &second, &cancel(), |_| {}).unwrap();
    assert_eq!(store.play_time(&restored.name).unwrap().total_seconds, 7260);
    assert_eq!(store.play_time(&restored.name).unwrap().sessions, 3);
    let directory = store.directory(&imported.name).unwrap();
    let activity = store.activity(&imported.name).unwrap();
    assert!(activity.created_at > 0);
    assert_eq!(activity.last_started_at, 0);
    assert_eq!(
        fs::read(directory.join("options.txt")).unwrap(),
        b"fov:0.5\n"
    );
    assert_eq!(
        fs::read(directory.join("mods/example.jar")).unwrap(),
        b"mod"
    );
    fs::write(directory.join("mods/example.jar"), b"other").unwrap();
    assert_eq!(
        fs::read(store.directory("Test ñ").unwrap().join("mods/example.jar")).unwrap(),
        b"mod"
    );
}
#[test]
fn imports_prism_fixture_with_minecraft_root_and_optional_enclosing_folder() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("Prism.zip");
    for prefix in ["", "26.3/"] {
        let pack = pack();
        let names: Vec<String> = [
            "instance.cfg",
            "mmc-pack.json",
            "minecraft/mods/fixture.jar",
            "minecraft/options.txt",
        ]
        .into_iter()
        .map(|s| format!("{prefix}{s}"))
        .collect();
        make_zip(
            &target,
            &[
                (
                    names[0].as_str(),
                    b"[General]\nInstanceType=OneSix\nname=26.3\nJavaPath=C:/old/java.exe\n",
                ),
                (names[1].as_str(), &pack),
                (names[2].as_str(), b"jar"),
                (names[3].as_str(), b"options"),
            ],
        );
        let candidate = inspect_zip(&target).unwrap();
        let store =
            InstanceStore::new(LauncherPaths::new(root.path().join(if prefix.is_empty() {
                "A"
            } else {
                "B"
            })));
        crate::instance_import::import_instance(&store, &candidate, &cancel(), |_| {}).unwrap();
        assert_eq!(
            fs::read(store.directory("26.3").unwrap().join("mods/fixture.jar")).unwrap(),
            b"jar"
        );
        assert!(store.load("26.3").unwrap().instance.java_bin.is_none());
        assert_eq!(store.play_time("26.3").unwrap(), Default::default());
    }
}

#[test]
fn export_keeps_builtin_and_automatic_loader_icons() {
    let root = tempfile::tempdir().unwrap();
    let store = fixture(root.path(), Some("fabric"));
    let target = root.path().join("Icon.zip");
    for (key, _) in crate::icons::BUILTINS {
        let id = format!("builtin:{key}");
        store.set_icon("Test ñ", Some(&id)).unwrap();
        export_zip(&store, "Test ñ", &target, &cancel(), |_| {}).unwrap();
        assert_eq!(
            inspect_zip(&target).unwrap().icon,
            Some(super::super::SourceIcon::Builtin(id))
        );
    }
    store.set_icon("Test ñ", None).unwrap();
    export_zip(&store, "Test ñ", &target, &cancel(), |_| {}).unwrap();
    assert_eq!(
        inspect_zip(&target).unwrap().icon,
        Some(super::super::SourceIcon::Builtin("builtin:fabric".into()))
    );
}

#[test]
fn custom_icon_is_embedded_and_missing_art_does_not_replace_the_previous_export() {
    let root = tempfile::tempdir().unwrap();
    let store = fixture(root.path(), None);
    let id = "a".repeat(64);
    let icon_root = store.paths().icons();
    fs::create_dir_all(&icon_root).unwrap();
    let picture = icon_root.join(format!("{id}.png"));
    fs::write(&picture, b"portable artwork").unwrap();
    store
        .set_icon("Test ñ", Some(&format!("custom:{id}")))
        .unwrap();
    let target = root.path().join("Icon.zip");
    export_zip(&store, "Test ñ", &target, &cancel(), |_| {}).unwrap();
    let candidate = inspect_zip(&target).unwrap();
    let before = fs::read(&target).unwrap();
    fs::remove_file(&picture).unwrap();
    assert_eq!(
        super::super::source_icon_bytes(&candidate.icon.unwrap()).unwrap(),
        (b"portable artwork".to_vec(), "png".into())
    );
    assert!(export_zip(&store, "Test ñ", &target, &cancel(), |_| {}).is_err());
    assert_eq!(fs::read(&target).unwrap(), before);
}

#[test]
fn invalid_or_oversized_play_time_is_rejected_before_import_publication() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("BadTime.zip");
    for (data, expected) in [
        (b"invalid".to_vec(), "inválido"),
        (br#"{"totalSeconds":-1}"#.to_vec(), "inválido"),
        (vec![b' '; 4097], "demasiado grande"),
    ] {
        make_zip(
            &path,
            &[
                ("Profile/instance.cfg", b"name=BadTime"),
                ("Profile/mmc-pack.json", &pack()),
                ("Profile/noxmera-playtime.json", &data),
            ],
        );
        assert!(inspect_zip(&path).unwrap_err().contains(expected));
    }
    let store = fixture(root.path(), None);
    let target = root.path().join("Keep.zip");
    fs::write(&target, b"old export").unwrap();
    fs::write(
        store.directory("Test ñ").unwrap().join(PLAY_TIME_FILE),
        b"invalid",
    )
    .unwrap();
    assert!(export_zip(&store, "Test ñ", &target, &cancel(), |_| {}).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"old export");
}

#[test]
fn wrapped_profiles_restore_root_play_time_and_ignore_game_folder_overrides() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Time.zip");
    let store = InstanceStore::new(LauncherPaths::new(root.path().join("Destination")));
    for prefix in ["", "Profile/"] {
        let names = [
            "instance.cfg",
            "mmc-pack.json",
            PLAY_TIME_FILE,
            "minecraft/noxmera-playtime.json",
        ]
        .map(|name| format!("{prefix}{name}"));
        make_zip(
            &path,
            &[
                (&names[0], b"name=Restored"),
                (&names[1], &pack()),
                (
                    &names[2],
                    br#"{"totalSeconds":900,"lastSeconds":30,"sessions":5}"#,
                ),
                (&names[3], br#"{"totalSeconds":18446744073709551615}"#),
            ],
        );
        let candidate = inspect_zip(&path).unwrap();
        let imported =
            crate::instance_import::import_instance(&store, &candidate, &cancel(), |_| {}).unwrap();
        assert_eq!(
            store.play_time(&imported.name).unwrap(),
            crate::playtime::PlayTime {
                total_seconds: 900,
                last_seconds: 30,
                sessions: 5,
            }
        );
    }
}
#[test]
fn zip_paths_duplicates_and_custom_components_are_rejected_before_import() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Bad.zip");
    let pack = pack();
    for name in [
        "../escape",
        "/absolute",
        "minecraft/../escape",
        "minecraft/C:/escape",
        "minecraft/mods\\escape",
        "minecraft/NUL",
    ] {
        make_zip(
            &path,
            &[
                ("instance.cfg", b"name=Bad"),
                ("mmc-pack.json", &pack),
                (name, b"bad"),
            ],
        );
        assert!(inspect_zip(&path).is_err(), "{name}");
    }
    make_zip(
        &path,
        &[
            ("instance.cfg", b"name=Bad"),
            ("mmc-pack.json", &pack),
            ("minecraft/mods/A.jar", b"a"),
            ("minecraft/mods/a.jar", b"b"),
        ],
    );
    assert!(inspect_zip(&path).unwrap_err().contains("duplicada"));
    make_zip(
        &path,
        &[
            ("instance.cfg", b"name=Bad"),
            ("mmc-pack.json", &pack),
            ("patches/custom.json", b"{}"),
        ],
    );
    assert!(inspect_zip(&path).unwrap_err().contains("patches"));
    assert!(!root.path().join("escape").exists());
}
#[test]
fn failed_or_cancelled_export_preserves_old_zip_and_removes_temporary() {
    let root = tempfile::tempdir().unwrap();
    let store = fixture(root.path(), None);
    let target = root.path().join("Keep.zip");
    fs::write(&target, b"old").unwrap();
    let control = cancel();
    assert!(
        export_zip(&store, "Test ñ", &target, &control, |state| {
            if state.copied_files > 0 {
                control.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        })
        .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    let internal = store.directory("Test ñ").unwrap().join("export.zip");
    assert!(
        export_zip(&store, "Test ñ", &internal, &cancel(), |_| {})
            .unwrap_err()
            .contains("fuera")
    );
    assert!(!internal.exists());
}
#[test]
fn cancelled_zip_import_has_no_published_instance_or_staging() {
    let root = tempfile::tempdir().unwrap();
    let source = fixture(root.path(), None);
    let target = root.path().join("Source.zip");
    export_zip(&source, "Test ñ", &target, &cancel(), |_| {}).unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path().join("Destination")));
    let candidate = inspect_zip(&target).unwrap();
    let control = cancel();
    assert!(
        crate::instance_import::import_instance(&store, &candidate, &control, |state| {
            if state.copied_files > 0 {
                control.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        })
        .is_err()
    );
    assert!(store.list_summaries().unwrap().instances.is_empty());
    assert!(!fs::read_dir(store.paths().root()).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".noxmera-import-")
    }));
}
#[test]
fn exported_metadata_maps_all_loaders_and_vanilla() {
    let root = tempfile::tempdir().unwrap();
    for loader in [
        None,
        Some("fabric"),
        Some("quilt"),
        Some("forge"),
        Some("neoforge"),
    ] {
        let store = InstanceStore::new(LauncherPaths::new(
            root.path().join(loader.unwrap_or("vanilla")),
        ));
        let mut instance = Instance::new("Profile".into(), "1.21.1".into());
        instance.loader = loader.map(str::to_owned);
        instance.loader_version = loader.map(|_| "1.2.3".into());
        store.create(&instance).unwrap();
        let target = root
            .path()
            .join(format!("{}.zip", loader.unwrap_or("vanilla")));
        export_zip(&store, "Profile", &target, &cancel(), |_| {}).unwrap();
        let found = inspect_zip(&target).unwrap();
        assert_eq!(found.instance.loader, instance.loader);
        assert_eq!(found.instance.loader_version, instance.loader_version);
    }
}
/// Review A7: loader names are case-insensitive, as in compatibility and launch.
#[test]
fn export_accepts_loader_names_in_any_case() {
    let root = tempfile::tempdir().unwrap();
    for (index, (loader, expected)) in [
        ("Fabric", Some("fabric")),
        ("NEOFORGE", Some("neoforge")),
        ("Vanilla", None),
    ]
    .into_iter()
    .enumerate()
    {
        let store = InstanceStore::new(LauncherPaths::new(root.path().join(format!("{index}"))));
        let mut instance = Instance::new("Profile".into(), "1.21.1".into());
        instance.loader = Some(loader.into());
        instance.loader_version = Some("1.2.3".into());
        store.create(&instance).unwrap();
        let target = root.path().join(format!("{index}.zip"));
        export_zip(&store, "Profile", &target, &cancel(), |_| {}).unwrap();
        assert_eq!(
            inspect_zip(&target).unwrap().instance.loader.as_deref(),
            expected
        );
    }
}
/// Review A6: a partial memory override survives export with the same effective RAM.
#[test]
fn export_completes_partial_memory_overrides_from_launcher_defaults() {
    for (global, own, expected) in [
        ((512, 8192), (Some(4096), None), (4096, 8192)),
        ((64, 2048), (None, Some(128)), (64, 128)),
        // The inherited end yields when it would make the pair invalid.
        ((512, 2048), (Some(4096), None), (4096, 4096)),
        ((1024, 8192), (None, Some(512)), (512, 512)),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut settings = crate::launcher_settings::LauncherSettings::default();
        (settings.java.minimum_memory, settings.java.maximum_memory) = (64, 16384);
        settings.save(root.path()).unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("Partial".into(), "1.21.1".into());
        (instance.min_memory, instance.max_memory) = own;
        store.create(&instance).unwrap();
        // The launcher defaults may change after the instance was configured.
        (settings.java.minimum_memory, settings.java.maximum_memory) = global;
        settings.save(root.path()).unwrap();
        let target = root.path().join("Export.zip");
        export_zip(&store, "Partial", &target, &cancel(), |_| {}).unwrap();
        let found = inspect_zip(&target).unwrap().instance;
        assert_eq!(
            (found.min_memory, found.max_memory),
            (Some(expected.0), Some(expected.1)),
            "global {global:?}, own {own:?}"
        );
    }
}
#[test]
fn zip_symlinks_and_oversized_metadata_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Bad.zip");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    zip.add_symlink("minecraft/secret", "/outside", FileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    assert!(inspect_zip(&path).unwrap_err().contains("enlace"));
    make_zip(
        &path,
        &[
            ("instance.cfg", &vec![b'A'; 128 * 1024 + 1]),
            ("mmc-pack.json", &pack()),
        ],
    );
    assert!(inspect_zip(&path).unwrap_err().contains("demasiado grande"));
}
// The user's ZIP is read only when explicitly supplied, and is never added to the repo.
#[test]
fn corrupt_game_data_fails_crc_without_publishing_an_instance() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Corrupt.zip");
    make_zip(
        &path,
        &[
            ("instance.cfg", b"name=Corrupt"),
            ("mmc-pack.json", &pack()),
            ("minecraft/mods/example.jar", b"original"),
        ],
    );
    let mut zip = bounded_archive(&path).unwrap();
    let offset = zip
        .by_name("minecraft/mods/example.jar")
        .unwrap()
        .data_start()
        .unwrap();
    drop(zip);
    let mut file = OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(b"X").unwrap();
    drop(file);
    let candidate = inspect_zip(&path).unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path().join("Destination")));
    assert!(
        crate::instance_import::import_instance(&store, &candidate, &cancel(), |_| {}).is_err()
    );
    assert!(store.list_summaries().unwrap().instances.is_empty());
}
#[test]
fn zip64_index_is_bounded_even_with_non_sentinel_classic_counts() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Zip64.zip");
    for count in [0u64, MAX_ENTRIES as u64 + 1] {
        let mut bytes = vec![0u8; 98];
        bytes[..4].copy_from_slice(b"PK\x06\x06");
        bytes[4..12].copy_from_slice(&44u64.to_le_bytes());
        bytes[24..32].copy_from_slice(&count.to_le_bytes());
        bytes[32..40].copy_from_slice(&count.to_le_bytes());
        bytes[56..60].copy_from_slice(b"PK\x06\x07");
        bytes[72..76].copy_from_slice(&1u32.to_le_bytes());
        bytes[76..80].copy_from_slice(b"PK\x05\x06");
        fs::write(&path, bytes).unwrap();
        if count == 0 {
            assert_eq!(bounded_archive(&path).unwrap().len(), 0);
        } else {
            assert!(bounded_archive(&path).err().unwrap().contains("límites"));
        }
    }
}
#[test]
#[ignore = "requires NOXMERA_PRISM_ZIP_FIXTURE pointing to a supplied local export"]
fn supplied_prism_zip_imports_and_reexports() {
    let path = std::env::var_os("NOXMERA_PRISM_ZIP_FIXTURE").expect("fixture path");
    let path = Path::new(&path);
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let candidate = inspect_zip(path).unwrap();
    assert_eq!(candidate.instance.version, "26.3");
    assert_eq!(candidate.instance.loader.as_deref(), Some("fabric"));
    assert_eq!(candidate.instance.loader_version.as_deref(), Some("0.19.5"));
    let saved =
        crate::instance_import::import_instance(&store, &candidate, &cancel(), |_| {}).unwrap();
    let target = root.path().join("Roundtrip.zip");
    export_zip(&store, &saved.name, &target, &cancel(), |_| {}).unwrap();
    let result = inspect_zip(&target).unwrap();
    assert_eq!(result.instance.version, candidate.instance.version);
    assert_eq!(result.instance.loader, candidate.instance.loader);
    let source = bounded_archive(path).unwrap();
    let output = bounded_archive(&target).unwrap();
    let source_mods: HashSet<_> = source
        .file_names()
        .flatten()
        .filter(|n| n.starts_with("minecraft/mods/"))
        .map(|n| n.into_owned())
        .collect();
    let output_mods: HashSet<_> = output
        .file_names()
        .flatten()
        .filter(|n| n.starts_with("minecraft/mods/") && !n.ends_with('/'))
        .map(|n| n.into_owned())
        .collect();
    assert!(!source_mods.is_empty());
    assert_eq!(source_mods, output_mods);
    let mut source = source;
    let mut output = output;
    let game_files: Vec<_> = source
        .file_names()
        .flatten()
        .filter(|n| n.starts_with("minecraft/") && !n.ends_with('/'))
        .map(|n| n.into_owned())
        .collect();
    for name in game_files {
        let original = source.by_name(&name).unwrap();
        let copied = output.by_name(&name).unwrap();
        assert_eq!(
            (original.size(), original.crc32()),
            (copied.size(), copied.crc32()),
            "{name}"
        );
    }
}

#[test]
fn zip_with_a_repeated_entry_name_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Repeated.zip");
    let pack = pack();
    make_zip(
        &path,
        &[
            ("instance.cfg", b"name=Repeated"),
            ("mmc-pack.json", &pack),
            ("minecraft/mods/b.jar", b"checked"),
            ("minecraft/mods/c.jar", b"hidden"),
        ],
    );
    // Writers refuse repeated names; rename the second entry in place (same length).
    let mut bytes = fs::read(&path).unwrap();
    let mut index = 0;
    while let Some(found) = bytes[index..].windows(5).position(|w| w == b"c.jar") {
        bytes[index + found] = b'b';
        index += found + 5;
    }
    fs::write(&path, bytes).unwrap();
    assert!(inspect_zip(&path).unwrap_err().contains("duplicada"));
}
