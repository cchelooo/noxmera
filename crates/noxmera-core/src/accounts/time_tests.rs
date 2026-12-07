use super::*;
use crate::{Instance, InstanceStore};

fn login(store: &AccountStore, uuid: &str) {
    store
        .save(
            &MinecraftProfile {
                name: uuid.into(),
                uuid: uuid.into(),
                skin_url: String::new(),
                access_token: "FAKE-TOKEN".into(),
                refresh_token: None,
            },
            &store.load().unwrap().revision,
        )
        .unwrap();
}
#[test]
fn restores_legacy_hours_once_without_double_counting_or_subtracting_deleted_instances() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path()).with_folders(crate::launcher_settings::Folders {
        instances: "custom/instances".into(),
        ..Default::default()
    });
    let instances = InstanceStore::new(paths.clone());
    for name in ["A", "B"] {
        instances
            .create(&Instance::new(name.into(), "26.2".into()))
            .unwrap();
    }
    instances.record_play_time("A", 3600).unwrap();
    instances.record_play_time("B", 7200).unwrap();
    let accounts = AccountStore::new(paths);
    login(&accounts, "first");
    instances.record_play_time("B", 600).unwrap();
    // Schema 1 is the account time file written by the previous build.
    fs::write(
        root.path().join("account-playtime.json"),
        br#"{"schema":1,"seconds":{"first":600}}"#,
    )
    .unwrap();
    let before = accounts.load().unwrap().revision;
    let instance_before = fs::read(
        instances
            .directory("B")
            .unwrap()
            .join("noxmera-playtime.json"),
    )
    .unwrap();
    accounts.restore_instance_history().unwrap();
    assert_eq!(accounts.played_time("first").unwrap(), Some(11400));
    assert!(before == accounts.load().unwrap().revision);
    assert_eq!(
        fs::read(
            instances
                .directory("B")
                .unwrap()
                .join("noxmera-playtime.json")
        )
        .unwrap(),
        instance_before
    );
    accounts.restore_instance_history().unwrap();
    instances.rename("A", "Renamed").unwrap();
    instances.delete("Renamed").unwrap();
    instances.delete("B").unwrap();
    accounts.restore_instance_history().unwrap();
    assert_eq!(accounts.played_time("first").unwrap(), Some(11400));
    login(&accounts, "second");
    accounts.restore_instance_history().unwrap();
    assert_eq!(accounts.played_time("second").unwrap(), None);
    assert_eq!(accounts.played_time("first").unwrap(), Some(11400));
    instances
        .create(&Instance::new("New".into(), "26.2".into()))
        .unwrap();
    assert!(
        accounts
            .record_instance_session("New", "second", 120)
            .is_empty()
    );
    instances.delete("New").unwrap();
    assert_eq!(accounts.played_time("second").unwrap(), Some(120));
}
#[test]
fn recovery_waits_for_login_and_keeps_unreadable_history_for_retry() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let instances = InstanceStore::new(paths.clone());
    instances
        .create(&Instance::new("A".into(), "26.2".into()))
        .unwrap();
    instances.record_play_time("A", 90).unwrap();
    let accounts = AccountStore::new(paths);
    accounts.restore_instance_history().unwrap();
    assert!(!root.path().join("account-playtime.json").exists());
    login(&accounts, "first");
    let path = instances
        .directory("A")
        .unwrap()
        .join("noxmera-playtime.json");
    let original = fs::read(&path).unwrap();
    fs::write(&path, b"broken").unwrap();
    assert!(accounts.restore_instance_history().is_err());
    assert!(!root.path().join("account-playtime.json").exists());
    fs::write(&path, original).unwrap();
    accounts.restore_instance_history().unwrap();
    assert_eq!(accounts.played_time("first").unwrap(), Some(90));
    // A broken instance cannot prevent future account durations from being saved.
    fs::write(&path, b"broken").unwrap();
    assert_eq!(accounts.record_instance_session("A", "first", 10).len(), 1);
    assert_eq!(accounts.played_time("first").unwrap(), Some(100));
}
#[test]
fn concurrent_exits_and_history_recovery_are_not_counted_twice() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let instances = InstanceStore::new(paths.clone());
    instances
        .create(&Instance::new("A".into(), "26.2".into()))
        .unwrap();
    instances.record_play_time("A", 28800).unwrap();
    let accounts = AccountStore::new(paths);
    login(&accounts, "first");
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let accounts = accounts.clone();
            std::thread::spawn(move || {
                for _ in 0..5 {
                    accounts.restore_instance_history().unwrap();
                    assert!(accounts.record_instance_session("A", "first", 3).is_empty());
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(accounts.played_time("first").unwrap(), Some(28920));
    assert_eq!(instances.play_time("A").unwrap().total_seconds, 28920);
}
