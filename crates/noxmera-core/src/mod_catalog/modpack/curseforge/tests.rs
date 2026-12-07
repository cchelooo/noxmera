use super::*;
use crate::{LauncherPaths, mod_catalog::tests::Server};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs, io::Write, sync::Arc};
use zip::{ZipWriter, write::SimpleFileOptions as FileOptions};

fn manifest() -> Value {
    json!({"manifestType":"minecraftModpack","manifestVersion":1,"name":"Fixture pack","version":"1.0",
        "minecraft":{"version":"1.21.1","modLoaders":[{"id":"fabric-0.16.10","primary":true}]},
        "files":[{"projectID":100,"fileID":200,"required":true}],"overrides":"overrides"})
}
fn archive(root: &Path, index: &Value, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = root.join("fixture.zip");
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file("manifest.json", FileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(index).unwrap()).unwrap();
    for (name, body) in entries {
        zip.start_file(*name, FileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap();
    path
}
fn choice() -> ChosenMod {
    ChosenMod {
        provider: Provider::CurseForge,
        project: "300".into(),
        version: "400".into(),
        title: "Fixture pack".into(),
        icon: None,
    }
}
fn descriptor(id: u32, project: u32, name: &str, body: &[u8], automatic: bool) -> Value {
    json!({"id":id,"modId":project,"displayName":name,"fileName":name,"fileDate":"2026-10-31T00:00:00Z","fileLength":body.len(),
        "downloadUrl":if automatic { json!(format!("https://edge.forgecdn.net/{name}")) } else { Value::Null },
        "gameVersions":["1.21.1","Fabric"],"hashes":[{"algo":1,"value":hex::encode(Sha1::digest(body))}],"releaseType":1,"isAvailable":true})
}
fn project(id: u32, class: u32) -> Value {
    json!({"id":id,"gameId":432,"classId":class,"links":{"websiteUrl":format!("https://www.curseforge.com/minecraft/mc-mods/fixture-{id}")}})
}
fn server(files: Vec<Value>, projects: Vec<Value>) -> Server {
    Server::new(HashMap::from([
        ("/mods/files".into(), json!({"data":files})),
        ("/mods".into(), json!({"data":projects})),
        (
            "/categories".into(),
            json!({"data":[{"id":12,"name":"Resource Packs","slug":"texture-packs"},{"id":6552,"name":"Shaders","slug":"shaders"},{"id":6945,"name":"Data Packs","slug":"data-packs"}]}),
        ),
    ]))
}
fn cache(store: &InstanceStore, body: &[u8]) {
    let hash = hex::encode(Sha1::digest(body));
    let path = store
        .paths()
        .root()
        .join(format!("cache/content/{}/{hash}", &hash[..2]));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}
fn no_staging(root: &Path) {
    assert!(!fs::read_dir(root).unwrap().flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .starts_with(".noxmera-modpack-")
    }));
}

#[test]
fn curseforge_overrides_omit_tutorial_world_locks_without_discarding_the_world() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let path = archive(
        root.path(),
        &manifest(),
        &[
            (
                "overrides/config/yosbr/saves/Tutorial World v4 (1.8)/session.lock",
                b"stale",
            ),
            (
                "overrides/config/yosbr/saves/Tutorial World v4 (1.8)/level.dat",
                b"world",
            ),
        ],
    );
    let control = DownloadControl::default();
    let (mut pack, staging, _, _) = read_archive(&store, &path, true, &control).unwrap();
    assert_eq!(pack.override_count(), 1);
    assert_eq!(pack.override_bytes, 5);
    let mut reporter = Reporter::new(&[], Arc::new(|_| {}));
    let target = staging.path().join("data");
    archive::extract(&mut pack, &target, &control, &mut reporter).unwrap();
    assert_eq!(
        fs::read(target.join("config/yosbr/saves/Tutorial World v4 (1.8)/level.dat")).unwrap(),
        b"world"
    );
    assert!(
        !target
            .join("config/yosbr/saves/Tutorial World v4 (1.8)/session.lock")
            .exists()
    );
}

#[tokio::test]
async fn exact_files_overrides_resource_packs_sync_and_receipt_publish_together() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let body = b"mod";
    let resource = b"resource pack";
    let server = server(
        vec![
            descriptor(200, 100, "mod.jar", body, true),
            descriptor(201, 101, "pack.zip", resource, false),
        ],
        vec![project(100, 6), project(101, 12)],
    );
    cache(&store, body);
    cache(&store, resource);
    let mut profile = crate::minecraft_settings::SharedSettings {
        enabled: true,
        ..Default::default()
    };
    profile.values.insert("renderDistance".into(), "22".into());
    crate::minecraft_settings::SettingsStore::new(store.paths().clone())
        .save(&profile)
        .unwrap();
    let mut index = manifest();
    index["files"]
        .as_array_mut()
        .unwrap()
        .push(json!({"projectID":101,"fileID":201,"required":true}));
    let path = archive(
        root.path(),
        &index,
        &[
            ("overrides/config/example.txt", b"pack config"),
            (
                "overrides/options.txt",
                b"version:3955\nrenderDistance:3\npackOption:kept\n",
            ),
        ],
    );
    let mut chosen = choice();
    chosen.icon = Some("https://media.forgecdn.net/pack.jpg".into());
    let pack = prepare_archive(
        server.api(),
        store.clone(),
        chosen,
        path,
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert!(pack.missing_files().is_empty());
    assert_eq!(pack.icon_url(), Some("https://media.forgecdn.net/pack.jpg"));
    assert!(store.names().unwrap().is_empty());
    let saved = pack
        .install(DownloadControl::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert!(is_installed(&saved));
    assert!(update::eligible(&saved));
    assert_eq!(saved.modpack_provider.as_deref(), Some("curseforge"));
    assert_eq!(saved.loader.as_deref(), Some("fabric"));
    assert_eq!(saved.loader_version.as_deref(), Some("0.16.10"));
    let directory = store.directory(&saved.name).unwrap();
    assert_eq!(fs::read(directory.join("mods/mod.jar")).unwrap(), body);
    assert_eq!(
        fs::read(directory.join("resourcepacks/pack.zip")).unwrap(),
        resource
    );
    assert_eq!(
        fs::read(directory.join("config/example.txt")).unwrap(),
        b"pack config"
    );
    let options = fs::read_to_string(directory.join("options.txt")).unwrap();
    assert!(options.contains("renderDistance:22"));
    assert!(options.contains("packOption:kept"));
    no_staging(root.path());
}

#[tokio::test]
async fn restricted_files_require_exact_manual_hash_and_preserve_pending_on_bad_selection() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let body = b"correct restricted mod";
    let mut unavailable = descriptor(200, 100, "mod.jar", body, false);
    unavailable["isAvailable"] = json!(false);
    let server = server(vec![unavailable], vec![project(100, 6)]);
    let path = archive(root.path(), &manifest(), &[]);
    let mut pack = prepare_archive(
        server.api(),
        store.clone(),
        choice(),
        path,
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(pack.missing_files().len(), 1);
    assert!(pack.missing_files()[0].url.ends_with("/download/200"));
    // The Downloads watcher only hashes files of these sizes.
    assert_eq!(pack.missing_sizes(), [body.len() as u64]);
    assert!(store.names().unwrap().is_empty());
    let manual = root.path().join("mod (1).jar");
    fs::write(&manual, vec![0; body.len()]).unwrap();
    assert!(
        pack.add_files(
            vec![manual.clone()],
            DownloadControl::default(),
            Arc::new(|_| {})
        )
        .await
        .is_err()
    );
    assert_eq!(pack.missing_files().len(), 1);
    fs::write(&manual, body).unwrap();
    assert_eq!(
        pack.add_files(
            vec![manual.clone()],
            DownloadControl::default(),
            Arc::new(|_| {})
        )
        .await
        .unwrap(),
        1
    );
    let saved = pack
        .install(DownloadControl::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert_eq!(
        fs::read(store.directory(&saved.name).unwrap().join("mods/mod.jar")).unwrap(),
        body
    );
    assert_eq!(fs::read(manual).unwrap(), body);
    no_staging(root.path());
}

#[tokio::test]
async fn dropping_or_aborting_pending_pack_never_publishes_an_instance() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let server = server(
        vec![descriptor(200, 100, "mod.jar", b"mod", false)],
        vec![project(100, 6)],
    );
    let path = archive(root.path(), &manifest(), &[]);
    let pack = prepare_archive(
        server.api(),
        store.clone(),
        choice(),
        path.clone(),
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    drop(pack);
    assert!(store.names().unwrap().is_empty());
    no_staging(root.path());
    let control = DownloadControl::default();
    control.abort();
    assert!(
        prepare_archive(
            server.api(),
            store.clone(),
            choice(),
            path,
            true,
            control,
            Arc::new(|_| {})
        )
        .await
        .is_err()
    );
    assert!(store.names().unwrap().is_empty());
    no_staging(root.path());
}

#[test]
fn manifests_validate_loaders_optional_files_and_archive_paths() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    for (id, kind, version) in [
        ("forge-1.20.1-47.3.0", "forge", "47.3.0"),
        ("neoforge-21.1.1", "neoforge", "21.1.1"),
        ("fabric-0.16.10", "fabric", "0.16.10"),
        ("quilt-0.27.0", "quilt", "0.27.0"),
    ] {
        let mut index = manifest();
        if kind == "forge" {
            index["minecraft"]["version"] = json!("1.20.1");
        }
        index["minecraft"]["modLoaders"][0]["id"] = json!(id);
        index["files"][0]["required"] = json!(false);
        let path = archive(root.path(), &index, &[]);
        let (_, staging, instance, references) =
            read_archive(&store, &path, false, &DownloadControl::default()).unwrap();
        assert_eq!(instance.loader.as_deref(), Some(kind));
        assert_eq!(instance.loader_version.as_deref(), Some(version));
        assert!(references.is_empty());
        drop(staging);
    }
    for (field, value) in [
        ("manifestVersion", json!(2)),
        ("overrides", json!("../outside")),
        (
            "files",
            json!([{"projectID":100,"fileID":200,"required":true},{"projectID":100,"fileID":201,"required":false}]),
        ),
    ] {
        let mut index = manifest();
        index[field] = value;
        let path = archive(root.path(), &index, &[]);
        assert!(read_archive(&store, &path, true, &DownloadControl::default()).is_err());
    }
    for name in [
        "overrides/../outside",
        "overrides/instance.json",
        "overrides/.noxmera-inheritance.json",
        "overrides/noxmera-playtime.json",
    ] {
        let path = archive(root.path(), &manifest(), &[(name, b"bad")]);
        assert!(
            read_archive(&store, &path, true, &DownloadControl::default()).is_err(),
            "{name}"
        );
    }
    no_staging(root.path());
}

#[tokio::test]
async fn missing_mismatched_or_invalid_api_files_fail_without_publication() {
    for mode in 0..5 {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut file = descriptor(200, 100, "mod.jar", b"mod", true);
        match mode {
            0 => file["modId"] = json!(999),
            1 => file["fileName"] = json!("../mod.jar"),
            2 => file["downloadUrl"] = json!("https://example.com/mod.jar"),
            3 => file["hashes"] = json!([]),
            _ => {}
        }
        let server = server(
            if mode == 4 { vec![] } else { vec![file] },
            vec![project(100, 6)],
        );
        let path = archive(root.path(), &manifest(), &[]);
        assert!(
            prepare_archive(
                server.api(),
                store.clone(),
                choice(),
                path,
                true,
                DownloadControl::default(),
                Arc::new(|_| {})
            )
            .await
            .is_err()
        );
        assert!(store.names().unwrap().is_empty());
        no_staging(root.path());
    }
}
