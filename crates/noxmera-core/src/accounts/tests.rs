use super::*;

fn profile(uuid: &str) -> MinecraftProfile {
    MinecraftProfile {
        uuid: uuid.into(),
        name: format!("Player {uuid}"),
        skin_url: String::new(),
        access_token: "FAKE-TOKEN".into(),
        refresh_token: Some("FAKE-REFRESH".into()),
    }
}
fn add(store: &AccountStore, uuid: &str) {
    store
        .save(&profile(uuid), &store.load().unwrap().revision)
        .unwrap();
}
#[test]
fn accounts_from_the_previous_client_id_read_signed_out_until_the_next_sign_in() {
    // Both formats saved before 1.1.0 hold tokens of another app's client ID.
    let legacy = serde_json::to_vec_pretty(&profile("ABC-123")).unwrap();
    let schema_two = serde_json::to_vec(
        &serde_json::json!({"schema":2,"active":"abc123","accounts":[profile("ABC-123"),profile("other")]}),
    )
    .unwrap();
    for original in [legacy, schema_two] {
        let root = tempfile::tempdir().unwrap();
        let store = AccountStore::new(LauncherPaths::new(root.path()));
        fs::write(store.path(), &original).unwrap();
        let snapshot = store.load().unwrap();
        assert!(snapshot.profile.is_none());
        assert!(snapshot.accounts.is_empty());
        // Reading never rewrites the file.
        assert_eq!(fs::read(store.path()).unwrap(), original);
        store.save(&profile("ABC-123"), &snapshot.revision).unwrap();
        let reopened = AccountStore::new(LauncherPaths::new(root.path()));
        let snapshot = reopened.load().unwrap();
        assert_eq!(snapshot.accounts.len(), 1);
        assert_eq!(snapshot.profile.unwrap().uuid, "ABC-123");
        assert_ne!(fs::read(store.path()).unwrap(), original);
    }
}
#[cfg(windows)]
#[test]
fn sessions_are_encrypted_and_older_plain_ones_are_converted_without_signing_out() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    let leaks = || {
        let file = String::from_utf8(fs::read(store.path()).unwrap()).unwrap();
        ["FAKE-", "Player", "first", "schema"].map(|text| file.contains(text))
    };
    // As 1.1.0 to 1.3.2 saved them.
    let plain = serde_json::to_vec_pretty(
        &serde_json::json!({"schema":3,"active":"first","accounts":[profile("first"),profile("second")]}),
    )
    .unwrap();
    fs::write(store.path(), &plain).unwrap();
    let converted = store.load().unwrap();
    assert_eq!(converted.profile.as_ref().unwrap().uuid, "first");
    assert_eq!(converted.accounts.len(), 2);
    assert_eq!(leaks(), [false; 4]);
    // Reading again changes nothing, and the first read's revision is still good to save with.
    let bytes = fs::read(store.path()).unwrap();
    assert!(converted.revision == store.load().unwrap().revision);
    assert_eq!(fs::read(store.path()).unwrap(), bytes);
    store.save(&profile("third"), &converted.revision).unwrap();
    assert_eq!(leaks(), [false; 4]);
    let saved = store.load().unwrap();
    assert_eq!(saved.accounts.len(), 3);
    assert_eq!(saved.accounts[1].access_token, "FAKE-TOKEN");
    assert_eq!(
        saved.accounts[1].refresh_token.as_deref(),
        Some("FAKE-REFRESH")
    );
    assert_eq!(
        fs::read_dir(root.path()).unwrap().count(),
        2,
        "only the accounts and their lock: no copy is left behind"
    );
}
#[test]
fn accounts_encrypted_elsewhere_read_signed_out_and_allow_signing_in_again() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    for original in [
        br#"{"windows_protected":"AQAAANCMnd8BFdERjHoAwE/Cl+s="}"#.as_slice(),
        br#"{"windows_protected":"not base64"}"#,
    ] {
        fs::write(store.path(), original).unwrap();
        let snapshot = store.load().unwrap();
        assert!(snapshot.profile.is_none() && snapshot.accounts.is_empty());
        assert_eq!(fs::read(store.path()).unwrap(), original);
        store.save(&profile("first"), &snapshot.revision).unwrap();
        assert_eq!(store.load().unwrap().profile.unwrap().uuid, "first");
    }
}
#[test]
fn switching_relogin_and_selective_logout_keep_other_sessions() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    add(&store, "ABC-123");
    add(&store, "second");
    let snapshot = store.load().unwrap();
    store.set_active("abc123", &snapshot.revision).unwrap();
    let snapshot = store.load().unwrap();
    assert_eq!(snapshot.profile.unwrap().uuid, "ABC-123");
    assert_eq!(snapshot.accounts.len(), 2);
    let mut replacement = profile("abc123");
    replacement.name = "New name".into();
    store.save(&replacement, &snapshot.revision).unwrap();
    let snapshot = store.load().unwrap();
    assert_eq!(snapshot.accounts.len(), 2);
    assert_eq!(snapshot.profile.unwrap().name, "New name");
    store.logout_account("second", &snapshot.revision).unwrap();
    assert_eq!(store.load().unwrap().profile.unwrap().uuid, "abc123");
    add(&store, "second");
    store.logout(&store.load().unwrap().revision).unwrap();
    let snapshot = store.load().unwrap();
    assert!(snapshot.profile.is_none());
    assert_eq!(snapshot.accounts.len(), 1);
    store.set_active("abc123", &snapshot.revision).unwrap();
    store.logout(&store.load().unwrap().revision).unwrap();
    assert!(!store.path().exists());
}
#[test]
fn inactive_validation_preserves_active_and_stale_work_cannot_restore_accounts() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    add(&store, "first");
    add(&store, "second");
    let before = store.load().unwrap();
    let mut updated = profile("first");
    updated.access_token = "FAKE-NEW".into();
    store.update_profile(&updated, &before.revision).unwrap();
    let after = store.load().unwrap();
    assert_eq!(after.profile.unwrap().uuid, "second");
    assert_eq!(after.accounts[0].access_token, "FAKE-NEW");
    assert!(store.save(&profile("third"), &before.revision).is_err());
    store.set_active("first", &after.revision).unwrap();
    assert!(
        store
            .update_profile(&profile("second"), &after.revision)
            .is_err()
    );
    let current = store.load().unwrap();
    store.logout_account("second", &current.revision).unwrap();
    assert!(store.save(&profile("second"), &current.revision).is_err());
    let current = store.load().unwrap();
    assert!(
        store
            .update_profile(&profile("second"), &current.revision)
            .is_err()
    );
    assert_eq!(store.load().unwrap().accounts.len(), 1);
    assert!(store.set_active("missing", &current.revision).is_err());
}
#[test]
fn future_duplicate_or_oversized_vault_is_preserved_and_errors_hide_tokens() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    let empty = store.load().unwrap();
    for value in [
        serde_json::json!({"schema":4,"active":"first","accounts":[profile("first")]}),
        serde_json::json!({"schema":3,"active":"abc123","accounts":[profile("ABC-123"),profile("abc123")]}),
        serde_json::json!({"schema":3,"active":"missing","accounts":[profile("first")]}),
        serde_json::json!({"schema":3,"active":null,"accounts":[profile("---")]}),
        serde_json::json!({"schema":3,"active":null,"accounts":[],"future":"FAKE-TOKEN"}),
    ] {
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(store.path(), &bytes).unwrap();
        assert!(!store.load().err().unwrap().contains("FAKE-"));
        assert!(store.save(&profile("new"), &empty.revision).is_err());
        assert_eq!(fs::read(store.path()).unwrap(), bytes);
    }
    fs::remove_file(store.path()).unwrap();
    for index in 0..32 {
        add(&store, &format!("account{index}"));
    }
    let snapshot = store.load().unwrap();
    assert!(
        store
            .save(&profile("overflow"), &snapshot.revision)
            .is_err()
    );
    let mut large = profile("large");
    store
        .logout_account("account0", &snapshot.revision)
        .unwrap();
    large.access_token = "x".repeat(MAX_ACCOUNT_BYTES as usize);
    assert!(store.save(&large, &store.load().unwrap().revision).is_err());
    assert_eq!(store.load().unwrap().accounts.len(), 31);
}
#[test]
fn per_account_time_survives_logout_and_does_not_change_auth_revision() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    add(&store, "ABC-123");
    let snapshot = store.load().unwrap();
    assert_eq!(store.played_time("abc123").unwrap(), None);
    store.record_play_time("ABC-123", 125).unwrap();
    store.record_play_time("abc123", 5).unwrap();
    store.record_play_time("other", 9).unwrap();
    assert!(snapshot.revision == store.load().unwrap().revision);
    store.logout(&snapshot.revision).unwrap();
    assert_eq!(store.played_time("ABC-123").unwrap(), Some(130));
    assert_eq!(store.played_time("other").unwrap(), Some(9));
    add(&store, "abc123");
    assert_eq!(store.played_time("abc123").unwrap(), Some(130));
    store.record_play_time("other", u64::MAX).unwrap();
    assert_eq!(store.played_time("other").unwrap(), Some(u64::MAX));
}
#[test]
fn corrupt_future_and_noncanonical_time_data_is_never_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let store = AccountStore::new(LauncherPaths::new(root.path()));
    add(&store, "first");
    let path = root.path().join("account-playtime.json");
    for bytes in [
        b"broken".as_slice(),
        br#"{"schema":3,"seconds":{"first":10}}"#,
        br#"{"schema":1,"seconds":{"ABC-123":10}}"#,
        br#"{"schema":1,"seconds":{"first":-1}}"#,
    ] {
        fs::write(&path, bytes).unwrap();
        assert!(store.played_times().is_err());
        assert!(store.record_play_time("first", 1).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(store.load().unwrap().profile.unwrap().uuid, "first");
    }
    assert!(store.record_play_time("../outside", 10).is_err());
}
