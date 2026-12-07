use super::*;
use crate::{Instance, LauncherPaths};
use std::io::Write;
use zip::{ZipWriter, write::SimpleFileOptions as FileOptions};

fn jar(path: &Path, id: &str, payload: &[u8]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let options = FileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("fabric.mod.json", options).unwrap();
    write!(zip, "{{\"id\":\"{id}\",\"version\":\"1\"}}").unwrap();
    zip.start_file("payload", options).unwrap();
    zip.write_all(payload).unwrap();
    zip.finish().unwrap();
}
pub(crate) fn fixture() -> (tempfile::TempDir, InstanceStore, PathBuf, Binding) {
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    store
        .create(&Instance::new("Pack".into(), "1.21.1".into()))
        .unwrap();
    let root = store.directory("Pack").unwrap();
    fs::create_dir_all(root.join("mods/notes")).unwrap();
    fs::create_dir_all(root.join("config")).unwrap();
    fs::create_dir_all(root.join("saves/world")).unwrap();
    jar(&root.join("mods/old.jar"), "old", b"old");
    fs::write(root.join("mods/notes/readme.txt"), b"keep mod notes").unwrap();
    fs::write(root.join("options.txt"), b"key_forward:key.keyboard.r").unwrap();
    fs::write(root.join("config/client.json"), b"personal").unwrap();
    fs::write(root.join("saves/world/level.dat"), b"world").unwrap();
    let source = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    let bound = Binding {
        schema: 1,
        endpoint: "https://global.test/".into(),
        instance_id: "a".repeat(32),
        owner: Identity {
            uuid: "1".repeat(32),
            name: "Owner".into(),
        },
        revision: 1,
        mods: source.manifest.mods,
        content: Default::default(),
    };
    save_binding(&root, &bound).unwrap();
    (temp, store, root, bound)
}
fn candidate(root: &Path) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(".noxmera-global-stage-")
        .tempdir_in(root)
        .unwrap()
}
/// Legacy whole-folder journals (interrupted 0.1.27 updates) still recover.
fn copied_candidate(root: &Path) -> tempfile::TempDir {
    let stage = candidate(root);
    copy_tree(
        &root.join("mods"),
        &stage.path().join("mods"),
        &DownloadControl::default(),
    )
    .unwrap();
    stage
}

#[test]
fn shared_content_commit_and_interruption_restore_all_components_without_losing_personal_files() {
    let (_temp, store, root, mut next) = fixture();
    fs::create_dir_all(root.join("resourcepacks")).unwrap();
    fs::write(root.join("resourcepacks/personal.txt"), b"before").unwrap();
    let expected = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    let staged = candidate(&root);
    fs::write(staged.path().join("servers.dat"), b"new servers").unwrap();
    fs::create_dir_all(staged.path().join("kubejs/server_scripts")).unwrap();
    fs::write(
        staged.path().join("kubejs/server_scripts/main.js"),
        b"// shared script",
    )
    .unwrap();
    next.content.pack_files = super::super::pack::scan(staged.path(), &Default::default()).unwrap();
    fs::write(
        staged.path().join("options.txt"),
        b"key_forward:key.keyboard.r\nresourcePacks:[]\n",
    )
    .unwrap();
    next.revision = 2;
    let changes = [
        "servers.dat",
        "options.txt",
        "kubejs/server_scripts/main.js",
    ]
    .map(|path| Change::put(path.into()))
    .to_vec();
    commit(
        &store,
        "Pack",
        &expected,
        staged,
        changes,
        next.clone(),
        &DownloadControl::default(),
    )
    .unwrap();
    assert_eq!(fs::read(root.join("servers.dat")).unwrap(), b"new servers");
    assert_eq!(
        fs::read(root.join("resourcepacks/personal.txt")).unwrap(),
        b"before"
    );
    assert_eq!(binding(&store, "Pack").unwrap().unwrap().revision, 2);
    assert!(!root.join(JOURNAL).exists());
    // Model a crash after options and servers have moved, before the receipt.
    let stage = tempfile::Builder::new()
        .prefix(".noxmera-global-stage-")
        .tempdir_in(&root)
        .unwrap()
        .keep();
    let backup_name = ".noxmera-global-backup-content";
    fs::create_dir(root.join(backup_name)).unwrap();
    for name in ["options.txt", "servers.dat"] {
        fs::rename(root.join(name), root.join(backup_name).join(name)).unwrap();
        fs::write(root.join(name), b"interrupted replacement").unwrap();
    }
    for name in ["config", "kubejs"] {
        fs::rename(root.join(name), root.join(backup_name).join(name)).unwrap();
        fs::create_dir(root.join(name)).unwrap();
        fs::write(
            root.join(name).join("interrupted.txt"),
            b"interrupted configuration",
        )
        .unwrap();
    }
    next.revision = 3;
    let journal = Journal {
        schema: 1,
        stage: stage.file_name().unwrap().to_str().unwrap().into(),
        backup: backup_name.into(),
        had_mods: false,
        new_binding: next,
        components: vec![
            ("options.txt".into(), true),
            ("servers.dat".into(), true),
            ("config".into(), true),
            ("kubejs".into(), true),
        ],
        files: vec![],
    };
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    recover_instance(&store, "Pack").unwrap();
    recover_instance(&store, "Pack").unwrap();
    assert_eq!(fs::read(root.join("servers.dat")).unwrap(), b"new servers");
    assert_eq!(
        fs::read(stage.join("interrupted-servers.dat")).unwrap(),
        b"interrupted replacement"
    );
    assert!(
        fs::read_to_string(root.join("options.txt"))
            .unwrap()
            .contains("key_forward:key.keyboard.r")
    );
    assert_eq!(binding(&store, "Pack").unwrap().unwrap().revision, 2);
    assert_eq!(
        fs::read(root.join("config/client.json")).unwrap(),
        b"personal"
    );
    assert_eq!(
        fs::read(root.join("kubejs/server_scripts/main.js")).unwrap(),
        b"// shared script"
    );
    assert_eq!(
        fs::read(stage.join("interrupted-config/interrupted.txt")).unwrap(),
        b"interrupted configuration"
    );
}
fn personal(root: &Path) {
    assert_eq!(
        fs::read(root.join("options.txt")).unwrap(),
        b"key_forward:key.keyboard.r"
    );
    assert_eq!(
        fs::read(root.join("config/client.json")).unwrap(),
        b"personal"
    );
    assert_eq!(
        fs::read(root.join("saves/world/level.dat")).unwrap(),
        b"world"
    );
    assert_eq!(
        fs::read(root.join("mods/notes/readme.txt")).unwrap(),
        b"keep mod notes"
    );
}

#[test]
fn snapshot_contains_only_mods_and_chunk_hashes_reassemble_the_file() {
    let (_temp, store, root, _) = fixture();
    jar(
        &root.join("mods/large.jar.disabled"),
        "disabled",
        &vec![42; CHUNK_BYTES as usize + 131],
    );
    let source = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_eq!(source.manifest.mods.len(), 2);
    let file = &source.manifest.mods[0];
    assert_eq!(file.name, "large.jar.disabled");
    let bytes = fs::read(root.join("mods").join(&file.name)).unwrap();
    assert_eq!(file.chunks.len(), 2);
    for (chunk, body) in file.chunks.iter().zip(bytes.chunks(CHUNK_BYTES as usize)) {
        assert_eq!(chunk.sha256, hex::encode(Sha256::digest(body)));
        assert_eq!(chunk.size, body.len() as u64);
    }
    let json = serde_json::to_string(&source.manifest).unwrap();
    assert!(
        !json.contains("key_forward") && !json.contains("personal") && !json.contains("level.dat")
    );
    personal(&root);
}

#[test]
fn directory_commit_preserves_settings_worlds_and_unmanaged_files() {
    let (_temp, store, root, mut next) = fixture();
    let source = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    let stage = candidate(&root);
    fs::create_dir(stage.path().join("mods")).unwrap();
    jar(&stage.path().join("mods/new.jar"), "new", b"new");
    next.revision = 2;
    next.mods = scan(
        stage.path(),
        &DownloadControl::default(),
        &mut HashIndex::empty(),
    )
    .unwrap();
    let changes = vec![
        Change::remove("mods/old.jar".into()),
        Change::put("mods/new.jar".into()),
    ];
    commit(
        &store,
        "Pack",
        &source,
        stage,
        changes,
        next.clone(),
        &DownloadControl::default(),
    )
    .unwrap();
    assert_eq!(binding(&store, "Pack").unwrap(), Some(next));
    assert!(root.join("mods/new.jar").exists());
    assert!(!root.join("mods/old.jar").exists());
    assert!(!root.join(JOURNAL).exists());
    personal(&root);
}

#[test]
fn recovery_rolls_back_interrupted_swap_and_keeps_the_replacement_for_inspection() {
    let (_temp, store, root, mut next) = fixture();
    let stage = copied_candidate(&root).keep();
    jar(&stage.join("mods/new.jar"), "new", b"new");
    next.revision = 2;
    next.mods = scan(&stage, &DownloadControl::default(), &mut HashIndex::empty()).unwrap();
    let journal = Journal {
        schema: 1,
        stage: stage.file_name().unwrap().to_str().unwrap().into(),
        backup: ".noxmera-global-backup-test".into(),
        had_mods: true,
        new_binding: next,
        components: vec![],
        files: vec![],
    };
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::rename(root.join("mods"), root.join(&journal.backup)).unwrap();
    fs::rename(stage.join("mods"), root.join("mods")).unwrap();
    recover_instance(&store, "Pack").unwrap();
    recover_instance(&store, "Pack").unwrap();
    assert!(root.join("mods/old.jar").exists());
    assert!(!root.join("mods/new.jar").exists());
    assert!(stage.join("interrupted-mods/new.jar").exists());
    assert_eq!(binding(&store, "Pack").unwrap().unwrap().revision, 1);
    personal(&root);
}

#[test]
fn recovery_of_committed_receipt_only_cleans_backup_and_rejects_wrong_paths() {
    let (_temp, store, root, mut next) = fixture();
    let stage = candidate(&root).keep();
    next.revision = 2;
    let mut journal = Journal {
        schema: 1,
        stage: stage.file_name().unwrap().to_str().unwrap().into(),
        backup: ".noxmera-global-backup-test".into(),
        had_mods: true,
        new_binding: next.clone(),
        components: vec![],
        files: vec![],
    };
    fs::create_dir(root.join(&journal.backup)).unwrap();
    save_binding(&root, &next).unwrap();
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    recover_instance(&store, "Pack").unwrap();
    assert!(!stage.exists());
    assert!(!root.join(&journal.backup).exists());
    journal.backup = journal.stage.clone();
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    assert!(recover_instance(&store, "Pack").is_err());
    personal(&root);
}

#[test]
fn concurrent_unmanaged_edits_and_cancellation_cannot_replace_mods() {
    let (_temp, store, root, mut next) = fixture();
    let source = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    let stage = candidate(&root);
    next.revision = 2;
    fs::write(root.join("mods/new-notes.txt"), b"concurrent edit").unwrap();
    fs::create_dir(stage.path().join("mods")).unwrap();
    jar(&stage.path().join("mods/new.jar"), "new", b"new");
    let changes = vec![Change::put("mods/new.jar".into())];
    assert!(
        commit(
            &store,
            "Pack",
            &source,
            stage,
            changes.clone(),
            next.clone(),
            &DownloadControl::default()
        )
        .is_err()
    );
    assert!(!root.join("mods/new.jar").exists());
    assert_eq!(
        fs::read(root.join("mods/new-notes.txt")).unwrap(),
        b"concurrent edit"
    );
    let source = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    let stage = candidate(&root);
    let cancel = DownloadControl::default();
    cancel.abort();
    assert!(commit(&store, "Pack", &source, stage, changes, next, &cancel).is_err());
    assert_eq!(binding(&store, "Pack").unwrap().unwrap().revision, 1);
    stop_following(&store, "Pack").unwrap();
    assert!(binding(&store, "Pack").unwrap().is_none());
    assert!(root.join("mods/old.jar").exists());
    personal(&root);
}

fn modified(path: &Path) -> std::time::SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

#[test]
fn incremental_commit_moves_only_changed_files_and_handles_case_renames() {
    let (_temp, store, root, mut next) = fixture();
    jar(&root.join("mods/Keep.jar"), "keep", b"keep");
    jar(&root.join("mods/Case.jar"), "case", b"case");
    let kept = modified(&root.join("mods/Keep.jar"));
    let source = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let stage = candidate(&root);
    fs::create_dir(stage.path().join("mods")).unwrap();
    jar(&stage.path().join("mods/case.jar"), "case", b"case v2");
    jar(&stage.path().join("mods/new.jar"), "new", b"new");
    next.revision = 2;
    let changes = vec![
        Change::remove("mods/old.jar".into()),
        Change::remove("mods/Case.jar".into()),
        Change::put("mods/case.jar".into()),
        Change::put("mods/new.jar".into()),
    ];
    commit(
        &store,
        "Pack",
        &source,
        stage,
        changes,
        next.clone(),
        &DownloadControl::default(),
    )
    .unwrap();
    // Untouched mods are neither copied nor rewritten.
    assert_eq!(modified(&root.join("mods/Keep.jar")), kept);
    assert!(!root.join("mods/old.jar").exists());
    let names: Vec<_> = fs::read_dir(root.join("mods"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(names.contains(&"case.jar".to_owned()), "{names:?}");
    assert!(!names.contains(&"Case.jar".to_owned()), "{names:?}");
    assert!(root.join("mods/new.jar").exists());
    assert_eq!(binding(&store, "Pack").unwrap(), Some(next));
    assert!(!root.join(JOURNAL).exists());
    assert!(!fs::read_dir(&root).unwrap().any(|entry| {
        let name = entry.unwrap().file_name().into_string().unwrap();
        name.starts_with(".noxmera-global-backup-") || name.starts_with(".noxmera-global-stage-")
    }));
    personal(&root);
}

#[test]
fn interrupted_incremental_commit_restores_originals_and_keeps_placed_files_for_review() {
    let (_temp, store, root, mut next) = fixture();
    let stage = candidate(&root).keep();
    let backup = ".noxmera-global-backup-files";
    fs::create_dir_all(stage.join("mods")).unwrap();
    fs::create_dir_all(stage.join("config")).unwrap();
    jar(&stage.join("mods/new.jar"), "new", b"new");
    fs::write(stage.join("config/client.json"), b"shared").unwrap();
    fs::write(stage.join("config/added.json"), b"added").unwrap();
    next.revision = 2;
    let journal = Journal {
        schema: 1,
        stage: stage.file_name().unwrap().to_str().unwrap().into(),
        backup: backup.into(),
        had_mods: false,
        new_binding: next.clone(),
        components: vec![],
        files: vec![
            Change::remove("mods/old.jar".into()),
            Change::put("mods/new.jar".into()),
            Change::put("config/client.json".into()),
            Change::put("config/added.json".into()),
        ],
    };
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    // Crash after the removal, the first put and the backup of the second put.
    fs::create_dir_all(root.join(backup).join("mods")).unwrap();
    fs::create_dir_all(root.join(backup).join("config")).unwrap();
    fs::rename(
        root.join("mods/old.jar"),
        root.join(backup).join("mods/old.jar"),
    )
    .unwrap();
    fs::rename(stage.join("mods/new.jar"), root.join("mods/new.jar")).unwrap();
    fs::rename(
        root.join("config/client.json"),
        root.join(backup).join("config/client.json"),
    )
    .unwrap();
    recover_instance(&store, "Pack").unwrap();
    recover_instance(&store, "Pack").unwrap();
    assert!(root.join("mods/old.jar").exists());
    assert!(!root.join("mods/new.jar").exists());
    assert!(stage.join(".interrupted/mods/new.jar").exists());
    assert!(!root.join("config/added.json").exists());
    assert!(!root.join(backup).exists());
    assert!(!root.join(JOURNAL).exists());
    assert_eq!(binding(&store, "Pack").unwrap().unwrap().revision, 1);
    personal(&root);
    // Committed receipt: recovery only cleans up.
    let stage = candidate(&root).keep();
    fs::create_dir(root.join(backup)).unwrap();
    let journal = Journal {
        stage: stage.file_name().unwrap().to_str().unwrap().into(),
        ..journal
    };
    save_binding(&root, &next).unwrap();
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    recover_instance(&store, "Pack").unwrap();
    assert!(!stage.exists() && !root.join(backup).exists());
    assert_eq!(binding(&store, "Pack").unwrap().unwrap().revision, 2);
    // Paths outside shared content are rejected.
    let journal = Journal {
        files: vec![Change::put("saves/world/level.dat".into())],
        ..journal
    };
    fs::write(root.join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    assert!(recover_instance(&store, "Pack").is_err());
    fs::remove_file(root.join(JOURNAL)).unwrap();
    personal(&root);
}

#[test]
fn hash_index_reuses_unchanged_files_and_rereads_modified_ones() {
    let (_temp, store, root, _) = fixture();
    fs::write(root.join("config/shared.toml"), b"value = 1").unwrap();
    let first = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert!(root.join(index::INDEX).exists());
    // Poison the cached hash: a reuse returns it, a fresh read would not.
    let text = fs::read_to_string(root.join(index::INDEX)).unwrap();
    let real = first.manifest.mods[0].sha256.clone();
    fs::write(
        root.join(index::INDEX),
        text.replace(&real, &"f".repeat(64)),
    )
    .unwrap();
    let reused = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_eq!(reused.manifest.mods[0].sha256, "f".repeat(64));
    // Same size, new bytes and modification time: read again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    jar(&root.join("mods/old.jar"), "old", b"OLD");
    let fresh = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_eq!(
        fresh.manifest.mods[0].sha256,
        hex::encode(Sha256::digest(fs::read(root.join("mods/old.jar")).unwrap()))
    );
    // A corrupt index is ignored and rebuilt.
    fs::write(root.join(index::INDEX), b"not json").unwrap();
    let rebuilt = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_eq!(rebuilt.manifest, fresh.manifest);
    assert!(
        fs::read_to_string(root.join(index::INDEX))
            .unwrap()
            .contains("config/shared.toml")
    );
}

#[test]
fn update_validation_checks_the_resulting_mods_folder() {
    let temp = tempfile::tempdir().unwrap();
    let local = temp.path().join("local");
    let staged = temp.path().join("staged");
    fs::create_dir_all(&local).unwrap();
    fs::create_dir_all(&staged).unwrap();
    jar(&local.join("a.jar"), "alpha", b"a");
    jar(&local.join("b.jar"), "beta", b"b");
    jar(&staged.join("b2.jar"), "beta", b"b2");
    let none = std::collections::HashSet::new();
    assert!(
        crate::mods::validate_global_update(Some(&local), &staged, &none)
            .unwrap_err()
            .contains("beta")
    );
    let removed = std::collections::HashSet::from(["b.jar".to_owned()]);
    crate::mods::validate_global_update(Some(&local), &staged, &removed).unwrap();
    // A staged file replaces the local one with the same name (any case).
    jar(&staged.join("A.JAR"), "alpha", b"a2");
    crate::mods::validate_global_update(Some(&local), &staged, &removed).unwrap();
}

/// Real-data timing of the update phases on a copy of an instance:
/// `NOXMERA_UPDATE_PROBE_ROOT` (launcher root) and `NOXMERA_UPDATE_PROBE_NAME`.
/// Writes only inside that copy.
#[test]
#[ignore = "Measures update phases on a copied real instance"]
fn update_phase_probe() {
    use std::time::Instant;
    let root = PathBuf::from(std::env::var("NOXMERA_UPDATE_PROBE_ROOT").unwrap());
    let name = std::env::var("NOXMERA_UPDATE_PROBE_NAME").unwrap();
    let store = InstanceStore::new(LauncherPaths::new(&root));
    let directory = store.directory(&name).unwrap();
    let _ = fs::remove_file(directory.join(index::INDEX));
    let _ = fs::remove_file(directory.join(RECEIPT));
    let control = DownloadControl::default();
    let started = Instant::now();
    let cold = snapshot(&store, &name, &control).unwrap();
    let cold_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let warm = snapshot(&store, &name, &control).unwrap();
    let warm_ms = started.elapsed().as_millis();
    assert_eq!(cold.manifest, warm.manifest);
    // What every update used to copy before staging its changes.
    let copy = tempfile::Builder::new()
        .prefix(".noxmera-global-stage-")
        .tempdir_in(&directory)
        .unwrap();
    let started = Instant::now();
    for folder in ["mods", "resourcepacks"]
        .into_iter()
        .chain(super::super::pack::ROOTS.iter().copied())
    {
        if directory.join(folder).exists() {
            copy_tree(&directory.join(folder), &copy.path().join(folder), &control).unwrap();
        }
    }
    let copy_ms = started.elapsed().as_millis();
    drop(copy);
    let bound = Binding {
        schema: 1,
        endpoint: "https://global.test/".into(),
        instance_id: "a".repeat(32),
        owner: Identity {
            uuid: "1".repeat(32),
            name: "Owner".into(),
        },
        revision: 1,
        mods: warm.manifest.mods.clone(),
        content: warm.manifest.content.clone(),
    };
    save_binding(&directory, &bound).unwrap();
    let source = snapshot(&store, &name, &control).unwrap();
    let stage = candidate(&directory);
    fs::create_dir(stage.path().join("mods")).unwrap();
    jar(
        &stage.path().join("mods/zz-probe.jar"),
        "zz_probe",
        b"probe",
    );
    let next = Binding {
        revision: 2,
        ..bound
    };
    let started = Instant::now();
    commit(
        &store,
        &name,
        &source,
        stage,
        vec![Change::put("mods/zz-probe.jar".into())],
        next,
        &control,
    )
    .unwrap();
    let commit_ms = started.elapsed().as_millis();
    fs::remove_file(directory.join("mods/zz-probe.jar")).unwrap();
    fs::remove_file(directory.join(RECEIPT)).unwrap();
    println!(
        "Update probe: files={}, cold_snapshot_ms={cold_ms}, warm_snapshot_ms={warm_ms}, old_full_copy_ms={copy_ms}, new_one_mod_commit_ms={commit_ms}",
        warm.manifest.mods.len()
            + warm.manifest.content.pack_files.len()
            + warm.manifest.content.resource_packs.len()
    );
}

/// Iris, Packet Fixer and others rewrite `.properties` files with the date on
/// every start; FancyMenu saves world screenshots. Neither is an edit to publish
/// (or a local change that blocks a follower's update).
#[test]
fn redated_configs_and_runtime_files_are_not_local_changes() {
    let (_temp, store, root, mut bound) = fixture();
    let iris = |date: &str, pack: &str| format!("#Iris\n#{date}\nshaderPack={pack}\n");
    fs::write(
        root.join("config/iris.properties"),
        iris("Fri Nov 13 18:30:02 CLST 2026", "a"),
    )
    .unwrap();
    let published = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    bound.content.pack_files = published.manifest.content.pack_files.clone();
    save_binding(&root, &bound).unwrap();
    let pack_file = |source: &Snapshot| {
        source
            .manifest
            .content
            .pack_files
            .iter()
            .find(|f| f.name == "config/iris.properties")
            .cloned()
            .unwrap()
    };
    let original = pack_file(&published);

    // The game starts: same settings, new date (and a new modification time).
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(
        root.join("config/iris.properties"),
        iris("Sat Nov 21 01:03:19 CLST 2026", "a"),
    )
    .unwrap();
    fs::create_dir_all(root.join("fancymenu_data/seamless_world_loading")).unwrap();
    fs::write(
        root.join("fancymenu_data/seamless_world_loading/world_x.png"),
        b"png",
    )
    .unwrap();
    let played = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_eq!(pack_file(&played), original);
    assert!(
        crate::global::publish_changes(&played.manifest, Some(&published.manifest)).is_empty(),
        "re-dated config and world screenshot are not changes"
    );
    // Reused from the index on the next snapshot too.
    let again = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_eq!(pack_file(&again), original);

    // A real edit is still a change.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(
        root.join("config/iris.properties"),
        iris("Sat Nov 21 02:00:00 CLST 2026", "b"),
    )
    .unwrap();
    let edited = snapshot(&store, "Pack", &DownloadControl::default()).unwrap();
    assert_ne!(pack_file(&edited), original);
    let changes = crate::global::publish_changes(&edited.manifest, Some(&published.manifest));
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].key, "config/iris.properties");
}
