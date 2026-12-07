use super::*;
use crate::{InstanceStore, LauncherPaths};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn prism(root: &Path, name: &str, components: Value) -> PathBuf {
    let directory = root.join(name);
    write(
        directory.join("instance.cfg"),
        format!(
            "[General]\nInstanceType=OneSix\nname={name}\nOverrideMemory=true\nMinMemAlloc=768\nMaxMemAlloc=4096\nJavaPath=C:/old-java.exe\nPreLaunchCommand=do-not-run\n"
        ),
    );
    write(
        directory.join("mmc-pack.json"),
        serde_json::to_vec(&json!({"formatVersion":1,"components":components})).unwrap(),
    );
    write(directory.join(".minecraft/options.txt"), b"fov:0.5\n");
    directory
}
fn vanilla(root: &Path, name: &str) -> PathBuf {
    prism(
        root,
        name,
        json!([{"uid":"net.minecraft","version":"1.21.1"},{"uid":"org.lwjgl3","version":"3.3.3"}]),
    )
}
fn curse(root: &Path, name: &str, loader: Value) -> PathBuf {
    let directory = root.join(name);
    write(directory.join("minecraftinstance.json"), serde_json::to_vec(&json!({"name":name,"gameVersion":"1.20.1","installPath":"C:/do-not-follow","baseModLoader":loader,"installedAddons":[]})).unwrap());
    write(directory.join("mods/example.jar"), b"fixture mod");
    directory
}
fn store(root: &Path) -> InstanceStore {
    InstanceStore::new(LauncherPaths::new(root.join("Noxmera")))
}

#[test]
fn progress_keeps_bytes_separate_from_file_counts_and_handles_empty_files() {
    let mut progress = ImportProgress {
        copied_bytes: 25,
        total_bytes: 100,
        copied_files: 11000,
        total_files: 18000,
        ..Default::default()
    };
    assert_eq!(progress.fraction(), 0.25);
    progress.copied_bytes = 200;
    assert_eq!(progress.fraction(), 1.);
    progress.total_bytes = 0;
    assert!((progress.fraction() - 11000. / 18000.).abs() < 0.0001);
    assert_eq!(ImportProgress::default().fraction(), 0.);
}

#[test]
fn large_and_empty_files_copy_exactly_without_linking_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Large");
    let bytes = vec![42; 1024 * 1024 + 17];
    write(source.join(".minecraft/saves/test/large.bin"), &bytes);
    write(source.join(".minecraft/saves/test/empty.bin"), []);
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let destination = store(tmp.path());
    let cancel = AtomicBool::new(false);
    let progress = std::cell::RefCell::new(Vec::new());
    let imported = import_instance(&destination, &candidate, &cancel, |state| {
        progress.borrow_mut().push(state);
    })
    .unwrap();
    let copied = destination.directory(&imported.name).unwrap();
    assert_eq!(
        fs::read(copied.join("saves/test/large.bin")).unwrap(),
        bytes
    );
    assert_eq!(
        fs::metadata(copied.join("saves/test/empty.bin"))
            .unwrap()
            .len(),
        0
    );
    let progress = progress.borrow();
    assert!(
        progress
            .windows(2)
            .all(|pair| pair[0].copied_bytes <= pair[1].copied_bytes)
    );
    let final_state = progress.last().unwrap();
    assert_eq!(final_state.copied_bytes, final_state.total_bytes);
    assert_eq!(final_state.copied_files, final_state.total_files);
    assert_eq!(
        fs::read(source.join(".minecraft/saves/test/large.bin")).unwrap(),
        bytes
    );
    fs::write(
        source.join(".minecraft/saves/test/large.bin"),
        "changed source",
    )
    .unwrap();
    assert_eq!(
        fs::read(copied.join("saves/test/large.bin")).unwrap(),
        bytes
    );
}

#[test]
fn prism_loaders_and_dependencies_translate_without_executing_launcher_settings() {
    let tmp = tempfile::tempdir().unwrap();
    for (uid, loader, version) in [
        ("net.fabricmc.fabric-loader", "fabric", "0.16.9"),
        ("net.minecraftforge", "forge", "52.0.2"),
        ("net.neoforged", "neoforge", "21.1.7"),
        ("org.quiltmc.quilt-loader", "quilt", "0.27.0"),
    ] {
        let path = prism(
            tmp.path(),
            loader,
            json!([{"uid":"net.minecraft","version":"1.21.1"},{"uid":"net.fabricmc.intermediary","version":"1.21.1"},{"uid":uid,"version":version}]),
        );
        let report = scan(Source::Prism, &path).unwrap();
        let instance = &report.instances[0].instance;
        assert_eq!(instance.version, "1.21.1");
        assert_eq!(instance.loader.as_deref(), Some(loader));
        assert_eq!(instance.loader_version.as_deref(), Some(version));
        assert_eq!(
            (instance.min_memory, instance.max_memory),
            (Some(768), Some(4096))
        );
        assert!(instance.java_bin.is_none());
        assert!(instance.extra.is_empty());
    }
}
#[test]
fn prism_prefers_minecraft_folder_and_accepts_a_launcher_root() {
    let tmp = tempfile::tempdir().unwrap();
    let path = vanilla(&tmp.path().join("instances"), "Test");
    write(path.join("minecraft/options.txt"), b"preferred");
    let report = scan(Source::Prism, tmp.path()).unwrap();
    assert_eq!(report.instances.len(), 1);
    assert_eq!(
        report.instances[0].game_dir,
        fs::canonicalize(path).unwrap().join("minecraft")
    );
}
#[test]
fn multimc_respects_selected_installation_and_custom_instance_directory() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path().join("multimc.cfg"),
        b"[General]\nInstanceDir=Custom Instances\n",
    );
    vanilla(&tmp.path().join("Custom Instances"), "Multi");
    let report = scan(Source::MultiMC, tmp.path()).unwrap();
    assert_eq!(report.instances.len(), 1);
    assert_eq!(report.instances[0].source, Source::MultiMC);
}
#[test]
fn curseforge_versions_use_maven_or_loader_name_and_ignore_install_path() {
    let tmp = tempfile::tempdir().unwrap();
    for (index, loader, expected, version) in [
        (
            0,
            json!({"name":"forge-47.2.0","mavenVersionString":"net.minecraftforge:forge:1.20.1-47.2.0"}),
            "forge",
            "47.2.0",
        ),
        (
            1,
            json!({"name":"fabric-0.15.11-1.20.1"}),
            "fabric",
            "0.15.11",
        ),
        (2, json!({"name":"neoforge-21.1.9"}), "neoforge", "21.1.9"),
        (
            3,
            json!({"mavenVersionString":"org.quiltmc:quilt-loader:0.27.0"}),
            "quilt",
            "0.27.0",
        ),
        (
            4,
            json!({"name":"forge-47.1.106","mavenVersionString":"net.neoforged:forge:1.20.1-47.1.106"}),
            "neoforge",
            "47.1.106",
        ),
    ] {
        let path = curse(tmp.path(), &format!("CF{index}"), loader);
        let result = scan(Source::CurseForge, &path).unwrap();
        let found = &result.instances[0];
        assert_eq!(found.instance.loader.as_deref(), Some(expected));
        assert_eq!(found.instance.loader_version.as_deref(), Some(version));
        assert_eq!(found.game_dir, fs::canonicalize(path).unwrap());
        assert!(found.instance.modpack_version.is_none());
    }
    let path = curse(tmp.path(), "Vanilla", Value::Null);
    assert!(
        scan(Source::CurseForge, &path).unwrap().instances[0]
            .instance
            .loader
            .is_none()
    );
}
#[test]
fn curseforge_root_and_duplicate_discovery_merge_without_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    curse(&tmp.path().join("minecraft/Instances"), "Pack", Value::Null);
    let mut result = scan(Source::CurseForge, tmp.path()).unwrap();
    result.merge(scan(Source::CurseForge, &tmp.path().join("minecraft/Instances")).unwrap());
    assert_eq!(result.instances.len(), 1);
}
#[test]
fn malformed_or_custom_profiles_warn_without_hiding_valid_instances() {
    let tmp = tempfile::tempdir().unwrap();
    vanilla(tmp.path(), "Good");
    let bad = vanilla(tmp.path(), "Custom");
    write(bad.join("patches/net.minecraft.json"), b"{}");
    write(tmp.path().join("Corrupt/mmc-pack.json"), b"not json");
    let report = scan(Source::Prism, tmp.path()).unwrap();
    assert_eq!(report.instances.len(), 1);
    assert_eq!(report.warnings.len(), 2);
    assert_eq!(report.instances[0].instance.name, "Good");
}
#[test]
fn independent_copy_keeps_game_data_options_and_existing_instances() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Pack");
    for path in [
        "mods/test.jar",
        "config/a.toml",
        "saves/World/level.dat",
        "resourcepacks/pack.zip",
        "shaderpacks/shader.zip",
        "kubejs/server_scripts/test.js",
        "servers.dat",
    ] {
        write(source.join(".minecraft").join(path), path.as_bytes());
    }
    for path in [
        "logs/latest.log",
        "assets/objects/aa/fixture",
        "libraries/library.jar",
        "launcher_accounts.json",
        "instance.json",
    ] {
        write(source.join(".minecraft").join(path), b"excluded");
    }
    let destination = store(tmp.path());
    let shared = crate::minecraft_settings::SettingsStore::new(destination.paths().clone());
    shared
        .save(&crate::minecraft_settings::SharedSettings::default())
        .unwrap();
    destination
        .create(&Instance::new("Pack".into(), "1.20.1".into()))
        .unwrap();
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let cancel = AtomicBool::new(false);
    let imported = import_instance(&destination, &candidate, &cancel, |_| {}).unwrap();
    assert_eq!(imported.name, "Pack(2)");
    assert_eq!(destination.load("Pack").unwrap().instance.version, "1.20.1");
    let dir = destination.directory(&imported.name).unwrap();
    assert_eq!(fs::read(dir.join("options.txt")).unwrap(), b"fov:0.5\n");
    assert_eq!(
        fs::read(dir.join("saves/World/level.dat")).unwrap(),
        b"saves/World/level.dat"
    );
    assert!(dir.join("mods/test.jar").is_file());
    assert!(dir.join("kubejs/server_scripts/test.js").is_file());
    assert!(!dir.join("logs").exists());
    assert!(!dir.join("assets").exists());
    assert!(!dir.join("launcher_accounts.json").exists());
    assert_eq!(
        destination.load(&imported.name).unwrap().instance.version,
        "1.21.1"
    );
    write(dir.join("mods/test.jar"), b"changed destination");
    assert_eq!(
        fs::read(source.join(".minecraft/mods/test.jar")).unwrap(),
        b"mods/test.jar"
    );
}

#[cfg(feature = "mods")]
#[test]
#[ignore = "Measures folder/ZIP imports with a synthetic 64 MiB world and 1000 small files"]
fn world_pack_import_benchmark() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Pack");
    let game = source.join(".minecraft");
    let world = game.join("saves/World/region/r.0.0.mca");
    fs::create_dir_all(world.parent().unwrap()).unwrap();
    let block = vec![19; 256 * 1024];
    let mut file = fs::File::create(&world).unwrap();
    for _ in 0..256 {
        file.write_all(&block).unwrap();
    }
    drop(file);
    for i in 0..1000 {
        write(
            game.join(format!("config/fixture-{i}.json")),
            b"{\"value\":true}",
        );
    }
    let archive = tmp.path().join("pack.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    for name in ["instance.cfg", "mmc-pack.json"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&fs::read(source.join(name)).unwrap())
            .unwrap();
    }
    zip.start_file(
        ".minecraft/options.txt",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(&fs::read(game.join("options.txt")).unwrap())
        .unwrap();
    zip.start_file(
        ".minecraft/saves/World/region/r.0.0.mca",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    for _ in 0..256 {
        zip.write_all(&block).unwrap();
    }
    for i in 0..1000 {
        zip.start_file(
            format!(".minecraft/config/fixture-{i}.json"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"{\"value\":true}").unwrap();
    }
    zip.finish().unwrap();
    let destination = store(tmp.path());
    for kind in ["folder", "zip"] {
        let started = std::time::Instant::now();
        let candidate = if kind == "folder" {
            scan(Source::Prism, &source).unwrap().instances.remove(0)
        } else {
            inspect_zip(&archive).unwrap()
        };
        let inspected = started.elapsed().as_millis();
        let imported =
            import_instance(&destination, &candidate, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(
            fs::metadata(
                destination
                    .directory(&imported.name)
                    .unwrap()
                    .join("saves/World/region/r.0.0.mca")
            )
            .unwrap()
            .len(),
            64 * 1024 * 1024
        );
        println!(
            "Import benchmark: kind={kind} world_mib=64 small_files=1000 inspect_ms={inspected} total_ms={}",
            started.elapsed().as_millis()
        );
    }
}
#[test]
fn cancel_discards_staging_without_exposing_an_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Pack");
    write(
        source.join(".minecraft/mods/large.jar"),
        vec![7; 1024 * 1024],
    );
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let store = store(tmp.path());
    let cancel = AtomicBool::new(false);
    let result = import_instance(&store, &candidate, &cancel, |state| {
        if state.copied_files > 0 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(result.unwrap_err().contains("cancelada"));
    assert!(store.list_summaries().unwrap().instances.is_empty());
    assert!(!fs::read_dir(store.paths().root()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".noxmera-import-")
    }));
}
#[test]
fn changed_metadata_and_destination_inside_source_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Pack");
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    write(
        source.join("instance.cfg"),
        b"name=Changed\nInstanceType=OneSix",
    );
    assert!(
        import_instance(
            &store(tmp.path()),
            &candidate,
            &AtomicBool::new(false),
            |_| {}
        )
        .unwrap_err()
        .contains("cambió")
    );
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let store = store(&source.join(".minecraft"));
    assert!(
        import_instance(&store, &candidate, &AtomicBool::new(false), |_| {})
            .unwrap_err()
            .contains("contenerse")
    );
    assert!(!store.paths().root().exists());
}
#[test]
fn unlaunched_prism_profile_imports_without_creating_a_source_game_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Fresh");
    fs::remove_dir_all(source.join(".minecraft")).unwrap();
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let store = store(tmp.path());
    let saved = import_instance(&store, &candidate, &AtomicBool::new(false), |_| {}).unwrap();
    assert!(store.load(&saved.name).is_ok());
    assert!(!source.join(".minecraft").exists());
}
#[test]
fn import_origin_survives_rename_and_restart_but_not_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let path = vanilla(tmp.path(), "Origin");
    let candidate = scan(Source::Prism, &path).unwrap().instances.remove(0);
    let destination = store(tmp.path());
    import_instance(&destination, &candidate, &AtomicBool::new(false), |_| {}).unwrap();
    destination.rename("Origin", "Renamed").unwrap();
    let reloaded = InstanceStore::new(destination.paths().clone());
    assert_eq!(
        imported_statuses(&reloaded, std::slice::from_ref(&candidate)).unwrap()
            [&candidate.directory],
        ImportStatus::Recorded
    );
    let mut updated = candidate.clone();
    updated.instance.version = "26.4".into();
    assert!(imported_statuses(&reloaded, &[updated]).unwrap().is_empty());
    reloaded.delete("Renamed").unwrap();
    assert!(
        imported_statuses(&reloaded, &[candidate])
            .unwrap()
            .is_empty()
    );
}
#[test]
fn legacy_import_is_advisory_and_requires_matching_game_data() {
    let tmp = tempfile::tempdir().unwrap();
    let path = vanilla(tmp.path(), "Legacy");
    let candidate = scan(Source::Prism, &path).unwrap().instances.remove(0);
    let destination = store(tmp.path());
    destination.create(&candidate.instance).unwrap();
    assert!(
        imported_statuses(&destination, std::slice::from_ref(&candidate))
            .unwrap()
            .is_empty()
    );
    write(
        destination.directory("Legacy").unwrap().join("options.txt"),
        b"fov:0.5\n",
    );
    assert_eq!(
        imported_statuses(&destination, std::slice::from_ref(&candidate)).unwrap()
            [&candidate.directory],
        ImportStatus::LegacyMatch
    );
    write(
        destination.directory("Legacy").unwrap().join("options.txt"),
        b"changed",
    );
    assert!(
        imported_statuses(&destination, &[candidate])
            .unwrap()
            .is_empty()
    );
}
#[test]
fn legacy_modded_copy_requires_matching_mod_names_and_sizes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = curse(
        tmp.path(),
        "Pack",
        serde_json::json!({"name":"fabric-0.15.11-1.20.1"}),
    );
    let candidate = scan(Source::CurseForge, &path).unwrap().instances.remove(0);
    let destination = store(tmp.path());
    let mut old = candidate.instance.clone();
    old.name.push_str("(2)");
    destination.create(&old).unwrap();
    let game = destination.directory(&old.name).unwrap();
    write(game.join("mods/example.jar"), b"fixture mod");
    assert_eq!(
        imported_statuses(&destination, std::slice::from_ref(&candidate)).unwrap()
            [&candidate.directory],
        ImportStatus::LegacyMatch
    );
    write(game.join("mods/example.jar"), b"different size");
    assert!(
        imported_statuses(&destination, &[candidate])
            .unwrap()
            .is_empty()
    );
}
#[test]
fn import_locations_are_backward_compatible_and_persisted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut settings: crate::launcher_settings::LauncherSettings =
        serde_json::from_str("{}").unwrap();
    assert_eq!(settings.imports, Default::default());
    settings
        .imports
        .set(Source::Prism, Some(tmp.path().join("Prism")));
    settings
        .imports
        .set(Source::CurseForge, Some(tmp.path().join("CF")));
    settings
        .imports
        .set(Source::MultiMC, Some(tmp.path().join("MultiMC")));
    settings.save(tmp.path()).unwrap();
    assert_eq!(
        crate::launcher_settings::LauncherSettings::load(tmp.path()).unwrap(),
        settings
    );
    settings.imports.prism = Some("relative/not-allowed".into());
    assert!(settings.save(tmp.path()).is_err());
    assert_ne!(
        crate::launcher_settings::LauncherSettings::load(tmp.path()).unwrap(),
        settings
    );
}
#[test]
fn names_are_portable_and_unknown_loaders_are_not_silently_imported_as_vanilla() {
    assert_eq!(portable_name("CON"), "Imported CON");
    assert_eq!(portable_name("My: Pack? "), "My_ Pack_");
    let tmp = tempfile::tempdir().unwrap();
    let path = curse(tmp.path(), "Custom", json!({"name":"unknown-2.0"}));
    assert!(
        scan(Source::CurseForge, &path)
            .unwrap_err()
            .contains("Loader no compatible")
    );
}
#[test]
fn locked_world_is_rejected_and_unlocked_session_file_is_not_copied() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Pack");
    let path = source.join(".minecraft/saves/World/session.lock");
    write(&path, b"lock");
    let lock = fs::File::open(&path).unwrap();
    lock.lock().unwrap();
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let store = store(tmp.path());
    assert!(
        import_instance(&store, &candidate, &AtomicBool::new(false), |_| {})
            .unwrap_err()
            .contains("Cierra Minecraft")
    );
    drop(lock);
    let saved = import_instance(&store, &candidate, &AtomicBool::new(false), |_| {}).unwrap();
    assert!(
        store
            .directory(&saved.name)
            .unwrap()
            .join("saves/World")
            .is_dir()
    );
    assert!(
        !store
            .directory(&saved.name)
            .unwrap()
            .join("saves/World/session.lock")
            .exists()
    );
}
#[cfg(unix)]
#[test]
fn symlink_in_game_data_cannot_copy_files_from_outside() {
    let tmp = tempfile::tempdir().unwrap();
    let source = vanilla(tmp.path(), "Pack");
    let outside = tmp.path().join("secret");
    write(&outside, b"private");
    std::os::unix::fs::symlink(&outside, source.join(".minecraft/secret")).unwrap();
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    assert!(
        import_instance(
            &store(tmp.path()),
            &candidate,
            &AtomicBool::new(false),
            |_| {}
        )
        .unwrap_err()
        .contains("enlaces")
    );
}

fn no_staging_left(store: &InstanceStore) -> bool {
    !fs::read_dir(store.paths().root()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".noxmera-import-")
    })
}
/// Many small files plus large ones, as in a modpack with thousands of configs.
fn many_files(root: &Path) -> (PathBuf, Vec<(String, Vec<u8>)>) {
    let source = vanilla(root, "Many");
    let mut files = Vec::new();
    for index in 0..400 {
        let relative = format!("config/group{}/file{index}.json", index % 13);
        files.push((
            relative,
            format!("{{\"value\":{index}}}")
                .repeat(index % 7 + 1)
                .into_bytes(),
        ));
    }
    for index in 0..3 {
        let bytes = (0..9 * 1024 * 1024 + index * 31)
            .map(|byte| (byte % 251) as u8)
            .collect();
        files.push((format!("mods/large{index}.jar"), bytes));
    }
    files.push(("config/empty.txt".into(), Vec::new()));
    for (relative, bytes) in &files {
        write(source.join(".minecraft").join(relative), bytes);
    }
    (source, files)
}

#[test]
fn parallel_copy_keeps_every_file_exact_and_progress_monotonic() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, files) = many_files(tmp.path());
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let destination = store(tmp.path());
    let progress = std::cell::RefCell::new(Vec::new());
    let imported = import_instance(&destination, &candidate, &AtomicBool::new(false), |state| {
        progress.borrow_mut().push(state);
    })
    .unwrap();
    let copied = destination.directory(&imported.name).unwrap();
    for (relative, bytes) in &files {
        assert_eq!(
            &fs::read(copied.join(relative)).unwrap(),
            bytes,
            "{relative}"
        );
    }
    let progress = progress.borrow();
    assert!(progress.windows(2).all(|pair| {
        pair[0].copied_bytes <= pair[1].copied_bytes && pair[0].copied_files <= pair[1].copied_files
    }));
    let last = progress.last().unwrap();
    assert_eq!(last.phase, ImportPhase::Publishing);
    assert_eq!(last.copied_bytes, last.total_bytes);
    // options.txt from the fixture plus the generated files.
    assert_eq!(last.copied_files, files.len() + 1);
    assert_eq!(last.copied_files, last.total_files);
    assert!(no_staging_left(&destination));
}

#[test]
fn parallel_cancel_reports_cancellation_and_discards_staging() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, _) = many_files(tmp.path());
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let store = store(tmp.path());
    let cancel = AtomicBool::new(false);
    let error = import_instance(&store, &candidate, &cancel, |state| {
        if state.copied_files > 20 {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .unwrap_err();
    // Workers stopped by the first error must not replace it.
    assert!(error.contains("cancelada"), "{error}");
    assert!(store.list_summaries().unwrap().instances.is_empty());
    assert!(no_staging_left(&store));
}

#[cfg(windows)]
#[test]
fn parallel_failure_reports_the_failing_file_and_discards_staging() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (source, _) = many_files(tmp.path());
    let locked = source.join(".minecraft/config/group5/file200.json");
    // No sharing: opening it for the copy fails while the metadata still matches.
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let candidate = scan(Source::Prism, &source).unwrap().instances.remove(0);
    let store = store(tmp.path());
    let error = import_instance(&store, &candidate, &AtomicBool::new(false), |_| {}).unwrap_err();
    assert!(error.contains("file200.json"), "{error}");
    assert!(!error.contains("detenida"), "{error}");
    assert!(store.list_summaries().unwrap().instances.is_empty());
    assert!(no_staging_left(&store));
}
