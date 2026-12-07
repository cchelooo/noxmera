use super::{tests::fixture, *};

fn explorer_copy(store: &InstanceStore, source: &Path, name: &str) -> PathBuf {
    let destination = store.paths().instances().join(name);
    copy_tree(source, &destination, &Default::default()).unwrap();
    destination
}

#[test]
fn explorer_copies_are_local_even_with_matching_config_names_in_another_library() {
    let (_temp, store, root, bound) = fixture();
    let before = fs::read(root.join(RECEIPT)).unwrap();
    let copied = explorer_copy(&store, &root, "Pack - Copy");
    assert!(binding(&store, "Pack - Copy").unwrap().is_none());
    assert!(
        snapshot(&store, "Pack - Copy", &Default::default())
            .unwrap()
            .binding
            .is_none()
    );
    assert_eq!(binding(&store, "Pack").unwrap(), Some(bound.clone()));
    // Editing the copy's display name cannot adopt the original's publication.
    let doc = store.load("Pack - Copy").unwrap();
    fs::write(
        copied.join("instance.json"),
        serde_json::to_vec(&doc.instance).unwrap(),
    )
    .unwrap();
    assert!(binding(&store, "Pack - Copy").unwrap().is_none());
    let other_temp = tempfile::tempdir().unwrap();
    let other = InstanceStore::new(crate::LauncherPaths::new(other_temp.path()));
    fs::create_dir_all(other.paths().instances()).unwrap();
    explorer_copy(&other, &root, "Pack");
    assert!(binding(&other, "Pack").unwrap().is_none());
    assert_eq!(fs::read(root.join(RECEIPT)).unwrap(), before);
    assert_eq!(
        fs::read(copied.join("saves/world/level.dat")).unwrap(),
        b"world"
    );
    assert_eq!(fs::read(copied.join(RECEIPT)).unwrap(), before);
}

#[test]
fn legacy_copies_do_not_adopt_identity_and_original_receipts_upgrade_once() {
    let (_temp, store, root, bound) = fixture();
    let legacy = serde_json::to_vec(&bound).unwrap();
    fs::write(root.join(RECEIPT), &legacy).unwrap();
    let copied = explorer_copy(&store, &root, "Pack - Copy");
    // Read the copy first, before the original has been migrated.
    assert!(binding(&store, "Pack - Copy").unwrap().is_none());
    assert_eq!(fs::read(copied.join(RECEIPT)).unwrap(), legacy);
    assert_eq!(binding(&store, "Pack").unwrap(), Some(bound.clone()));
    let upgraded = fs::read(root.join(RECEIPT)).unwrap();
    assert_ne!(upgraded, legacy);
    assert_eq!(binding(&store, "Pack").unwrap(), Some(bound));
    assert_eq!(fs::read(root.join(RECEIPT)).unwrap(), upgraded);
    assert!(binding(&store, "Pack - Copy").unwrap().is_none());
}

#[test]
fn launcher_rename_preserves_the_original_link_without_adopting_a_copy() {
    let (_temp, store, root, bound) = fixture();
    explorer_copy(&store, &root, "Pack - Copy");
    store.rename("Pack", "Renamed").unwrap();
    assert_eq!(binding(&store, "Renamed").unwrap(), Some(bound));
    store.rename("Pack - Copy", "Copy renamed").unwrap();
    assert!(binding(&store, "Copy renamed").unwrap().is_none());
    assert!(
        store
            .directory("Renamed")
            .unwrap()
            .join("mods/old.jar")
            .exists()
    );
}

#[test]
fn staged_global_install_keeps_its_link_after_unique_destination_is_chosen() {
    let (_temp, store, root, bound) = fixture();
    let staging = tempfile::tempdir_in(store.paths().root()).unwrap();
    let staged = staging.path().join("data");
    copy_tree(&root, &staged, &Default::default()).unwrap();
    save_binding(&staged, &bound).unwrap();
    let instance = store.load("Pack").unwrap().instance;
    let saved = store.publish_import(&staged, &instance).unwrap();
    assert_ne!(saved.name, "Pack");
    assert_eq!(binding(&store, &saved.name).unwrap(), Some(bound.clone()));
    assert_eq!(binding(&store, "Pack").unwrap(), Some(bound));
}

#[test]
fn retirement_unlinks_matching_local_bindings_and_keeps_other_identities_and_files() {
    let (_temp, store, root, bound) = fixture();
    for name in ["Same", "Other id", "Other owner", "Other endpoint"] {
        let target = explorer_copy(&store, &root, name);
        let mut next = bound.clone();
        match name {
            "Other id" => next.instance_id = "b".repeat(32),
            "Other owner" => next.owner.uuid = "2".repeat(32),
            "Other endpoint" => next.endpoint = "https://other.test/".into(),
            _ => {}
        }
        save_binding(&target, &next).unwrap();
    }
    let unrelated = explorer_copy(&store, &root, "Unrelated broken copy");
    fs::write(unrelated.join(RECEIPT), b"invalid receipt").unwrap();
    fs::write(unrelated.join(JOURNAL), b"invalid journal").unwrap();
    assert!(unlink_publication(&store, &bound).unwrap());
    for name in ["Pack", "Same"] {
        assert!(binding(&store, name).unwrap().is_none());
        assert!(store.directory(name).unwrap().join("mods/old.jar").exists());
        assert_eq!(
            fs::read(store.directory(name).unwrap().join("saves/world/level.dat")).unwrap(),
            b"world"
        );
    }
    for name in ["Other id", "Other owner", "Other endpoint"] {
        assert!(binding(&store, name).unwrap().is_some());
    }
    assert!(!unlink_publication(&store, &bound).unwrap());
    assert_eq!(
        fs::read(unrelated.join(JOURNAL)).unwrap(),
        b"invalid journal"
    );
    assert_eq!(
        fs::read(unrelated.join(RECEIPT)).unwrap(),
        b"invalid receipt"
    );
}
