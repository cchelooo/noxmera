use super::*;
use crate::LauncherPaths;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use sha2::Sha512;
use std::{
    fs,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
};
use zip::{ZipWriter, write::SimpleFileOptions as FileOptions};

fn manifest() -> Value {
    json!({"formatVersion":1,"game":"minecraft","versionId":"fixture-1", "name":"Pack: Test?",
        "files":[],"dependencies":{"minecraft":"1.21.1","fabric-loader":"0.16.10"}})
}
fn pack(path: &Path, manifest: &Value, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = path.join("fixture.mrpack");
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file("modrinth.index.json", FileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(manifest).unwrap())
        .unwrap();
    for (name, body) in entries {
        zip.start_file(*name, FileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap();
    path
}
fn choice() -> ChosenMod {
    ChosenMod {
        provider: Provider::Modrinth,
        project: "fixture".into(),
        version: "version1".into(),
        title: "Pack: Test?".into(),
        icon: None,
    }
}
fn file(path: &str, body: &[u8]) -> Value {
    json!({"path":path,"fileSize":body.len(),"hashes":{"sha1":hex::encode(Sha1::digest(body)),
        "sha512":hex::encode(Sha512::digest(body))},"downloads":["https://cdn.modrinth.com/unrequested-fixture.jar"]})
}
fn cache(store: &InstanceStore, bytes: &[u8]) {
    let hash = hex::encode(Sha1::digest(bytes));
    let path = store
        .paths()
        .root()
        .join(format!("cache/content/{}/{}", &hash[..2], hash));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn assert_no_staging(root: &Path) {
    assert!(fs::read_dir(root).unwrap().flatten().all(|entry| {
        !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".noxmera-modpack-")
    }));
}

#[test]
fn actual_pack_byte_limit_cannot_be_bypassed_by_incorrect_declared_sizes() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let bytes = AtomicU64::new(archive::MAX_BYTES - 1);
    assert!(record_actual_bytes(&bytes, 2).is_err());
    assert_eq!(bytes.load(Ordering::Relaxed), archive::MAX_BYTES - 1);
    record_actual_bytes(&bytes, 1).unwrap();
    assert!(record_actual_bytes(&bytes, 1).is_err());
}

#[tokio::test]
async fn incorrect_manifest_size_installs_from_verified_cache_with_actual_progress() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let body = b"verified bytes with incorrect manifest fileSize";
    cache(&store, body);
    let mut index = manifest();
    let mut item = file("mods/structory.jar", body);
    item["fileSize"] = json!(body.len() - 2);
    index["files"] = json!([item]);
    let archive = pack(root.path(), &index, &[]);
    let progress = Arc::new(Mutex::new(None));
    let captured = progress.clone();
    let instance = install_archive(
        store.clone(),
        choice(),
        archive,
        true,
        DownloadControl::default(),
        Arc::new(move |value| *captured.lock().unwrap() = Some(value)),
    )
    .await
    .unwrap();
    assert_eq!(
        fs::read(
            store
                .directory(&instance.name)
                .unwrap()
                .join("mods/structory.jar")
        )
        .unwrap(),
        body
    );
    let progress = progress.lock().unwrap();
    let progress = progress.as_ref().unwrap();
    assert_eq!(progress.reused_bytes, body.len() as u64);
    assert_eq!(progress.total_bytes, body.len() as u64);
    assert_no_staging(root.path());
}

#[tokio::test]
#[ignore = "Downloads Cobblemon 1.8.4 mods into a temporary library; requires NOXMERA_COBBLEMON_ARCHIVE"]
async fn real_cobblemon_184_installs_tutorial_world_without_stale_lock() {
    let archive = std::env::var_os("NOXMERA_COBBLEMON_ARCHIVE")
        .map(PathBuf::from)
        .expect("Set NOXMERA_COBBLEMON_ARCHIVE to the verified official 1.8.4 mrpack");
    let root = tempfile::Builder::new()
        .prefix("noxmera-cobblemon-regression-")
        .tempdir()
        .unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let stats = Arc::new(Mutex::new(None));
    let captured = stats.clone();
    let saved = install_archive(
        store.clone(),
        ChosenMod {
            provider: Provider::Modrinth,
            project: "5FFgwNNP".into(),
            version: "YQpPe5Iu".into(),
            title: "Cobblemon Official Modpack [Fabric]".into(),
            icon: None,
        },
        archive,
        true,
        DownloadControl::default(),
        Arc::new(move |value| *captured.lock().unwrap() = Some(value)),
    )
    .await
    .unwrap();
    assert_eq!(saved.version, "1.21.1");
    assert_eq!(saved.loader.as_deref(), Some("fabric"));
    assert!(is_installed(&store.load(&saved.name).unwrap().instance));
    let directory = store.directory(&saved.name).unwrap();
    let world = directory.join("config/yosbr/saves/Tutorial World v4 (1.8)");
    assert!(world.join("level.dat").is_file());
    assert!(!world.join("session.lock").exists());
    let mods = fs::read_dir(directory.join("mods"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|item| item.path().extension().is_some_and(|ext| ext == "jar"))
        .count();
    assert!(mods > 0);
    let stats = stats.lock().unwrap();
    let last = stats.as_ref().unwrap();
    assert_eq!(last.fraction(), 1.);
    println!(
        "Cobblemon 1.8.4: {mods} mods installed; {} files, {} bytes; tutorial world kept, session.lock omitted; Minecraft not launched.",
        last.file_count, last.downloaded_bytes
    );
    assert_no_staging(root.path());
}

#[tokio::test]
async fn instance_uses_project_title_even_when_manifest_name_is_a_release_number() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mut index = manifest();
    index["name"] = json!("2.3.7");
    index["versionId"] = json!("2.3.7");
    let archive = pack(root.path(), &index, &[]);
    let mut choice = choice();
    choice.title = "Sodium Plus".into();
    let instance = install_archive(
        store,
        choice,
        archive,
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(instance.name, "Sodium Plus");
    assert_eq!(instance.extra["noxmeraModpack"]["packVersion"], "2.3.7");
    assert!(update::eligible(&instance));
    assert_eq!(
        instance.extra["noxmeraModpack"]["projectName"],
        "Sodium Plus"
    );
}

#[tokio::test]
async fn creates_complete_unique_instance_reuses_mods_and_applies_client_layers() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    store
        .create(&Instance::new("Source".into(), "1.21.1".into()))
        .unwrap();
    let source = store.directory("Source").unwrap().join("mods");
    fs::create_dir(&source).unwrap();
    let body = b"mod bytes from another instance";
    fs::write(source.join("old-name.jar"), body).unwrap();
    let mut index = manifest();
    let optional_body = b"optional file";
    let mut optional = file("mods/optional.jar", optional_body);
    optional["env"] = json!({"client":"optional","server":"required"});
    let mut server = file("mods/server.jar", b"do not request this");
    server["env"] = json!({"client":"unsupported","server":"required"});
    index["files"] = json!([file("mods/new-name.jar", body), optional, server]);
    cache(&store, optional_body);
    let archive = pack(
        root.path(),
        &index,
        &[
            ("overrides/options.txt", b"base"),
            ("overrides/config/test.json", b"base config"),
            ("client-overrides/options.txt", b"client"),
            ("server-overrides/options.txt", b"server"),
        ],
    );
    let values = Arc::new(Mutex::new(vec![]));
    let captured = values.clone();
    let saved = install_archive(
        store.clone(),
        choice(),
        archive.clone(),
        true,
        DownloadControl::default(),
        Arc::new(move |v| captured.lock().unwrap().push(v)),
    )
    .await
    .unwrap();
    assert_eq!(saved.name, "Pack_ Test_");
    assert_eq!(saved.version, "1.21.1");
    assert_eq!(saved.loader.as_deref(), Some("fabric"));
    assert_eq!(saved.loader_version.as_deref(), Some("0.16.10"));
    assert!(is_installed(&saved));
    assert!(is_installed(&store.load(&saved.name).unwrap().instance));
    let folder = store.directory(&saved.name).unwrap();
    assert_eq!(fs::read(folder.join("mods/new-name.jar")).unwrap(), body);
    assert_eq!(fs::read(folder.join("options.txt")).unwrap(), b"client");
    assert_eq!(
        fs::read(folder.join("config/test.json")).unwrap(),
        b"base config"
    );
    assert!(folder.join("mods/optional.jar").exists());
    assert!(!folder.join("mods/server.jar").exists());
    {
        let values = values.lock().unwrap();
        let last = values.last().unwrap();
        assert_eq!(last.fraction(), 1.);
        assert_eq!(last.reused_bytes, (body.len() + optional_body.len()) as u64);
        assert!(values.iter().any(|v| v.phase == DownloadPhase::Reusing));
    }
    let second = install_archive(
        store.clone(),
        choice(),
        archive,
        false,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(second.name, "Pack_ Test_(2)");
    assert!(
        !store
            .directory(&second.name)
            .unwrap()
            .join("mods/optional.jar")
            .exists()
    );
    assert_eq!(fs::read(source.join("old-name.jar")).unwrap(), body);
    assert_no_staging(root.path());
}

#[tokio::test]
async fn minecraft_sync_is_applied_after_pack_overrides_only_when_enabled() {
    use crate::minecraft_settings::{SettingsStore, SharedSettings};
    for enabled in [false, true] {
        for has_options in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let paths = LauncherPaths::new(root.path());
            let store = InstanceStore::new(paths.clone());
            let mut profile = SharedSettings {
                enabled,
                ..Default::default()
            };
            profile.values.insert("renderDistance".into(), "22".into());
            SettingsStore::new(paths).save(&profile).unwrap();
            let options = b"version:3955\nrenderDistance:3\nkey_key.pack.action:key.keyboard.h\npackCustomOption:kept\n";
            let mut entries: Vec<(&str, &[u8])> =
                vec![("overrides/config/pack.json", b"pack config")];
            if has_options {
                entries.push(("overrides/options.txt", b"base options"));
                entries.push(("client-overrides/options.txt", options));
            }
            let archive = pack(root.path(), &manifest(), &entries);
            let saved = install_archive(
                store.clone(),
                choice(),
                archive,
                true,
                DownloadControl::default(),
                Arc::new(|_| {}),
            )
            .await
            .unwrap();
            let directory = store.directory(&saved.name).unwrap();
            assert_eq!(
                fs::read(directory.join("config/pack.json")).unwrap(),
                b"pack config"
            );
            if enabled {
                let text = fs::read_to_string(directory.join("options.txt")).unwrap();
                assert!(text.contains("renderDistance:22\n"));
                assert!(!text.contains("renderDistance:3\n"));
                if has_options {
                    assert!(text.contains("packCustomOption:kept\n"));
                    assert!(text.contains("key_key.pack.action:key.keyboard.h\n"));
                }
            } else if has_options {
                assert_eq!(fs::read(directory.join("options.txt")).unwrap(), options);
            } else {
                assert!(!directory.join("options.txt").exists());
            }
            assert_no_staging(root.path());
        }
    }
}

#[tokio::test]
async fn integrity_failure_and_abort_never_publish_partial_instances() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let body = b"cached fixture";
    cache(&store, body);
    let mut index = manifest();
    let mut wrong = file("mods/test.jar", body);
    wrong["hashes"]["sha512"] = json!("0".repeat(128));
    index["files"] = json!([wrong]);
    let archive = pack(root.path(), &index, &[]);
    assert!(
        install_archive(
            store.clone(),
            choice(),
            archive,
            true,
            DownloadControl::default(),
            Arc::new(|_| {})
        )
        .await
        .unwrap_err()
        .contains("SHA-512")
    );
    assert!(store.list_summaries().unwrap().instances.is_empty());
    assert_no_staging(root.path());

    index["files"] = json!([file("mods/test.jar", body)]);
    let archive = pack(
        root.path(),
        &index,
        &[("overrides/options.txt", b"settings")],
    );
    for phase in [DownloadPhase::CheckingLocal, DownloadPhase::Installing] {
        let control = DownloadControl::default();
        let abort = control.clone();
        let result = install_archive(
            store.clone(),
            choice(),
            archive.clone(),
            true,
            control,
            Arc::new(move |value| {
                if value.phase == phase {
                    abort.abort();
                }
            }),
        )
        .await;
        assert_eq!(result.unwrap_err(), super::super::DOWNLOAD_ABORTED);
        assert!(store.list_summaries().unwrap().instances.is_empty());
        assert_no_staging(root.path());
    }
}

#[test]
fn validates_manifests_paths_domains_dependencies_and_windows_collisions() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let reject = |index: &Value, entries: &[(&str, &[u8])]| {
        let archive = pack(root.path(), index, entries);
        assert!(
            archive::prepare(&store, &archive, true, &DownloadControl::default()).is_err(),
            "{index}"
        );
    };
    for path in [
        "../bad",
        "/bad",
        "C:/bad",
        "mods\\bad.jar",
        "mods/CON.jar",
        "instance.json",
        ".noxmera-natives/a",
        "saves/world/session.lock/child",
        "../session.lock",
    ] {
        let mut index = manifest();
        index["files"] = json!([file(path, b"a")]);
        reject(&index, &[]);
    }
    for paths in [
        ["mods/a.jar", "mods/A.jar"],
        ["mods/a", "mods/a/b.jar"],
        ["mods/a/b.jar", "mods/a"],
    ] {
        let mut index = manifest();
        index["files"] = json!([file(paths[0], b"a"), file(paths[1], b"a")]);
        reject(&index, &[]);
    }
    for url in [
        "http://cdn.modrinth.com/a",
        "https://cdn.modrinth.com.evil.test/a",
        "https://user@github.com/a",
        "https://127.0.0.1/a",
        "https://github.com:444/a",
        "https://example.com/a",
    ] {
        let mut index = manifest();
        let mut item = file("mods/a.jar", b"a");
        item["downloads"] = json!([url]);
        index["files"] = json!([item]);
        reject(&index, &[]);
    }
    for dependencies in [
        json!({"minecraft":"../bad"}),
        json!({"minecraft":"1.21.1","unknown-loader":"1"}),
        json!({"minecraft":"1.21.1","forge":"1","fabric-loader":"1"}),
        json!({"forge":"1"}),
    ] {
        let mut index = manifest();
        index["dependencies"] = dependencies;
        reject(&index, &[]);
    }
    reject(&manifest(), &[("overrides/../bad", b"x")]);
    reject(&manifest(), &[("overrides/../session.lock", b"x")]);
    reject(&manifest(), &[("overrides/instance.json", b"x")]);
    reject(
        &manifest(),
        &[
            ("overrides/mods/A.jar", b"x"),
            ("client-overrides/mods/a.jar", b"x"),
        ],
    );
    reject(
        &manifest(),
        &[
            ("overrides/mods/a", b"x"),
            ("client-overrides/mods/a/b", b"x"),
        ],
    );
    let mut index = manifest();
    index["formatVersion"] = json!(2);
    reject(&index, &[]);
    let mut index = manifest();
    index["game"] = json!("other");
    reject(&index, &[]);
    let mut index = manifest();
    let mut item = file("mods/a.jar", b"x");
    item["env"] = json!({"client":"unknown","server":"required"});
    index["files"] = json!([item]);
    reject(&index, &[]);
}

#[tokio::test]
async fn tutorial_worlds_install_without_exported_session_locks() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mut index = manifest();
    // A transient entry must not be downloaded, even when present in the index.
    index["files"] = json!([file("saves/Indexed world/SESSION.LOCK", b"stale")]);
    let archive = pack(
        root.path(),
        &index,
        &[
            (
                "overrides/config/yosbr/saves/Tutorial World v4 (1.8)/session.lock",
                b"stale",
            ),
            (
                "overrides/config/yosbr/saves/Tutorial World v4 (1.8)/level.dat",
                b"tutorial world",
            ),
            ("overrides/saves/World/session.lock", b"stale"),
            ("client-overrides/saves/World/SESSION.LOCK", b"stale client"),
            ("overrides/saves/World/region/r.0.0.mca", b"region"),
            ("overrides/config/example.json", b"config"),
        ],
    );
    let progress = Arc::new(Mutex::new(None));
    let captured = progress.clone();
    let saved = install_archive(
        store.clone(),
        choice(),
        archive,
        true,
        DownloadControl::default(),
        Arc::new(move |value| *captured.lock().unwrap() = Some(value)),
    )
    .await
    .unwrap();
    let directory = store.directory(&saved.name).unwrap();
    assert_eq!(
        fs::read(directory.join("config/yosbr/saves/Tutorial World v4 (1.8)/level.dat")).unwrap(),
        b"tutorial world"
    );
    assert_eq!(
        fs::read(directory.join("saves/World/region/r.0.0.mca")).unwrap(),
        b"region"
    );
    assert_eq!(
        fs::read(directory.join("config/example.json")).unwrap(),
        b"config"
    );
    for path in [
        "config/yosbr/saves/Tutorial World v4 (1.8)/session.lock",
        "saves/World/session.lock",
        "saves/World/SESSION.LOCK",
        "saves/Indexed world/SESSION.LOCK",
    ] {
        assert!(!directory.join(path).exists(), "{path}");
    }
    let progress = progress.lock().unwrap();
    let last = progress.as_ref().unwrap();
    assert_eq!(last.fraction(), 1.);
    assert_eq!(last.file_count, 3);
    assert_no_staging(root.path());
}

#[test]
fn loader_versions_are_pinned_and_legacy_records_stay_blocked() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    for (key, loader, value, expected) in [
        ("fabric-loader", "fabric", "0.16.10", "0.16.10"),
        ("quilt-loader", "quilt", "0.27.0", "0.27.0"),
        ("forge", "forge", "1.21.1-52.1.0", "52.1.0"),
        ("neoforge", "neoforge", "21.1.0", "21.1.0"),
    ] {
        let mut index = manifest();
        index["dependencies"] = json!({"minecraft":"1.21.1",key:value});
        let archive = pack(root.path(), &index, &[]);
        let (_, _, instance) =
            archive::prepare(&store, &archive, true, &DownloadControl::default()).unwrap();
        assert_eq!(instance.loader.as_deref(), Some(loader));
        assert_eq!(instance.loader_version.as_deref(), Some(expected));
    }
    let mut instance = Instance::new("Legacy".into(), "1.21.1".into());
    instance.modpack_version = Some("old".into());
    assert!(!is_installed(&instance));
    instance.modpack_id = Some("project".into());
    instance.modpack_provider = Some("modrinth".into());
    instance.extra.insert(
        "noxmeraModpack".into(),
        json!({"schema":1,"project":"project","release":"old"}),
    );
    assert!(is_installed(&instance));
    instance.modpack_version = Some("different".into());
    assert!(!is_installed(&instance));
}

/// Import → a `.mrpack` or CurseForge ZIP from disk: recognised by its index and
/// installed under its own name, with no catalog project behind it.
#[tokio::test]
async fn local_modpack_files_are_recognised_and_install_without_a_catalog_project() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mrpack = pack(
        root.path(),
        &manifest(),
        &[("overrides/config/pack.toml", b"a=1")],
    );
    assert_eq!(local_modpack(&mrpack), Some(LocalModpack::Modrinth));
    let zip = |name: &str, entries: &[&str]| {
        let path = root.path().join(name);
        let mut writer = ZipWriter::new(fs::File::create(&path).unwrap());
        for entry in entries {
            writer.start_file(*entry, FileOptions::default()).unwrap();
            writer.write_all(b"{}").unwrap();
        }
        writer.finish().unwrap();
        path
    };
    assert_eq!(
        local_modpack(&zip(
            "cf.zip",
            &["manifest.json", "overrides/config/a.json"]
        )),
        Some(LocalModpack::CurseForge)
    );
    // Instance exports keep the usual ZIP import.
    assert_eq!(
        local_modpack(&zip("prism.zip", &["instance.cfg", "manifest.json"])),
        None
    );
    assert_eq!(local_modpack(&zip("other.zip", &["readme.txt"])), None);
    assert_eq!(local_modpack(&root.path().join("missing.mrpack")), None);
    let instance = install_local(
        store.clone(),
        mrpack,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(instance.name, archive::display_name("Pack: Test?"));
    assert!(instance.modpack_id.is_none() && instance.modpack_provider.is_none());
    assert_eq!(
        fs::read(
            store
                .directory(&instance.name)
                .unwrap()
                .join("config/pack.toml")
        )
        .unwrap(),
        b"a=1"
    );
}
