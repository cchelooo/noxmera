//! Sodium 0.8/0.9 reset their fullscreen default on a new fingerprint, even with an explicit
//! vanilla preference. Prepare the authentic local fingerprint only for pending Sync writes.
use super::*;
use sha2::{Digest, Sha512};
use std::time::{SystemTime, UNIX_EPOCH};

const FINGERPRINT: &str = "config/sodium-fingerprint.json";

fn uuid(value: &str) -> Result<String, String> {
    let compact = value.replace('-', "");
    if compact.len() != 32
        || !compact.bytes().all(|b| b.is_ascii_hexdigit())
        || (value.len() != 32
            && (value.len() != 36 || ![8, 13, 18, 23].iter().all(|&i| value.as_bytes()[i] == b'-')))
    {
        return Err("Invalid profile UUID for Sodium fullscreen preparation".into());
    }
    let id = compact.to_ascii_lowercase();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    ))
}
fn hash(salt: &[u8], value: &str) -> String {
    let mut digest = Sha512::new();
    digest.update(salt);
    digest.update(value.as_bytes());
    hex::encode(digest.finalize())
}
fn matches(bytes: &[u8], uuid: &str, path: &str) -> bool {
    let Ok(document) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    if document.get("v").and_then(Value::as_u64) != Some(1) {
        return false;
    }
    let Some(salt) = document
        .get("s")
        .and_then(Value::as_str)
        .and_then(|s| hex::decode(s).ok())
    else {
        return false;
    };
    // A valid cache can survive either a move of the instance or a change of account.
    document.get("u").and_then(Value::as_str) == Some(hash(&salt, uuid).as_str())
        || document.get("p").and_then(Value::as_str) == Some(hash(&salt, path).as_str())
}

/// Called under the launch reservation after authentication. Does not change options.txt.
/// No raw account ID is stored, and no ongoing profile synchronization happens here.
pub fn prepare(directory: &Path, profile_uuid: &str) -> Result<bool, String> {
    let pending = safe_relative(directory, crate::minecraft_settings::FULLSCREEN_PENDING)?;
    let Some(marker) = read(&pending)? else {
        return Ok(false);
    };
    if marker != b"1\n" {
        return Err("Unsupported fullscreen preference marker".into());
    }
    if !matches!(installed_sync_minor(directory)?, Some(8 | 9)) {
        return Ok(false);
    }
    let options_path = safe_relative(directory, "options.txt")?;
    let options = read(&options_path)?;
    let text = std::str::from_utf8(options.as_deref().unwrap_or_default())
        .map_err(|_| "options.txt is not UTF-8")?;
    if !text.lines().any(|line| {
        matches!(
            line,
            "exclusiveFullscreen:false" | "exclusiveFullscreen:true"
        )
    }) {
        return Ok(false);
    }
    let uuid = uuid(profile_uuid)?;
    let path = std::path::absolute(directory)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .into_owned();
    let config_path = safe_relative(directory, CONFIG)?;
    let previous = read(&config_path)?;
    let mut config = if let Some(bytes) = &previous {
        parse(bytes)?
    } else {
        json!({})
    };
    let fingerprint_path = safe_relative(directory, FINGERPRINT)?;
    let old_fingerprint = read(&fingerprint_path)?;
    let changed = !old_fingerprint
        .as_deref()
        .is_some_and(|bytes| matches(bytes, &uuid, &path));
    let notifications = config
        .as_object_mut()
        .expect("validated object")
        .entry("notifications")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Sodium notifications must be an object")?;
    if changed {
        // Preserve Sodium's normal first-run donation behavior when seeding its cache.
        notifications.insert("has_seen_donation_prompt".into(), json!(false));
        notifications.insert("has_cleared_donation_button".into(), json!(false));
    }
    notifications.insert("has_edited_fullscreen_option".into(), json!(true));
    let fingerprint = if changed {
        let mut salt = [0u8; 64];
        getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
        Some(serde_json::to_vec(&json!({
            "v":1, "s":hex::encode(salt), "u":hash(&salt, &uuid), "p":hash(&salt, &path),
            "t":SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs()
        })).map_err(|e| e.to_string())?)
    } else {
        None
    };
    // Validate everything before the first write. Keep the marker on failure for retry.
    if read(&options_path)? != options || read(&pending)?.as_deref() != Some(marker.as_slice()) {
        return Err("Minecraft preferences changed during fullscreen preparation".into());
    }
    let output = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
    if output.len() as u64 > LIMIT {
        return Err("Sodium config exceeds 256 KiB".into());
    }
    atomic(&config_path, &output, previous.as_deref())?;
    if let Some(bytes) = fingerprint {
        atomic(&fingerprint_path, &bytes, old_fingerprint.as_deref())?;
    }
    if read(&pending)?.as_deref() != Some(marker.as_slice()) {
        return Err("Fullscreen preference marker changed during preparation".into());
    }
    fs::remove_file(pending).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, minecraft_settings};
    const ID: &str = "0123456789abcdef0123456789abcdef";
    #[test]
    fn cold_sodium_start_respects_both_modes_without_rewriting_vanilla_preferences() {
        for (version, exclusive) in [
            ("0.8.9", false),
            ("0.8.9", true),
            ("0.9.2", false),
            ("0.9.2", true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let paths = LauncherPaths::new(root.path());
            let mut profile = minecraft_settings::SharedSettings::default();
            profile.values.insert("fullscreen".into(), "true".into());
            profile
                .values
                .insert("exclusiveFullscreen".into(), exclusive.to_string());
            let settings = minecraft_settings::SettingsStore::new(paths.clone());
            settings.save(&profile).unwrap();
            let store = InstanceStore::new(paths);
            store
                .create(&Instance::new("new".into(), "26.3".into()))
                .unwrap();
            let directory = store.directory("new").unwrap();
            assert!(!prepare(&directory, ID).unwrap()); // A vanilla launch leaves the marker pending.
            super::super::tests::jar(&directory, "sodium.jar", version);
            let original = fs::read(directory.join("options.txt")).unwrap();
            assert!(prepare(&directory, ID).unwrap());
            assert_eq!(original, fs::read(directory.join("options.txt")).unwrap());
            let fingerprint = fs::read(directory.join(FINGERPRINT)).unwrap();
            let id = uuid(ID).unwrap();
            assert!(matches(&fingerprint, &id, "different-path"));
            assert!(
                !String::from_utf8(fingerprint.clone())
                    .unwrap()
                    .contains(&id)
            );
            let config: Value =
                serde_json::from_slice(&fs::read(directory.join(CONFIG)).unwrap()).unwrap();
            // Model Sodium's fingerprint gate followed by its fullscreen initialization.
            let would_reset = !matches(&fingerprint, &id, "different-path");
            let would_override =
                would_reset || config["notifications"]["has_edited_fullscreen_option"] != true;
            assert!(!would_override);
            assert!(!prepare(&directory, ID).unwrap()); // One shot; subsequent in-game changes survive.
            let report = settings
                .apply_existing(&profile, |_| Ok(()), |_| {})
                .unwrap();
            assert_eq!(report.applied, 1);
            assert!(prepare(&directory, ID).unwrap()); // Explicit Minecraft reapplication stages it too.
            assert_eq!(fingerprint, fs::read(directory.join(FINGERPRINT)).unwrap());
        }
    }
    #[test]
    fn explicit_reapply_preserves_matching_fingerprint_notifications_and_manual_mode() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path();
        super::super::tests::jar(directory, "sodium.jar", "0.9.2");
        fs::write(
            directory.join("options.txt"),
            b"fullscreen:true\nexclusiveFullscreen:false\n",
        )
        .unwrap();
        minecraft_settings::stage_fullscreen(directory, "exclusiveFullscreen:false").unwrap();
        prepare(directory, ID).unwrap();
        let fingerprint = fs::read(directory.join(FINGERPRINT)).unwrap();
        let config = br#"{"notifications":{"has_seen_donation_prompt":true,"has_cleared_donation_button":true,"custom":23},"quality":{"custom":42}}"#;
        fs::write(directory.join(CONFIG), config).unwrap();
        minecraft_settings::stage_fullscreen(directory, "exclusiveFullscreen:false").unwrap();
        let manually_changed = b"fullscreen:true\nexclusiveFullscreen:true\n";
        fs::write(directory.join("options.txt"), manually_changed).unwrap();
        prepare(directory, ID).unwrap();
        assert_eq!(fs::read(directory.join(FINGERPRINT)).unwrap(), fingerprint);
        assert_eq!(
            fs::read(directory.join("options.txt")).unwrap(),
            manually_changed
        );
        let config: Value =
            serde_json::from_slice(&fs::read(directory.join(CONFIG)).unwrap()).unwrap();
        assert_eq!(config["notifications"]["has_seen_donation_prompt"], true);
        assert_eq!(config["notifications"]["has_cleared_donation_button"], true);
        assert_eq!(config["notifications"]["custom"], 23);
        assert_eq!(config["quality"]["custom"], 42);
    }
    #[test]
    fn malformed_config_or_uuid_keeps_files_and_pending_marker() {
        let root = tempfile::tempdir().unwrap();
        super::super::tests::jar(root.path(), "sodium.jar", "0.9.2");
        fs::write(
            root.path().join("options.txt"),
            b"exclusiveFullscreen:false\n",
        )
        .unwrap();
        minecraft_settings::stage_fullscreen(root.path(), "exclusiveFullscreen:false").unwrap();
        assert!(prepare(root.path(), "not-a-uuid").is_err());
        fs::create_dir(root.path().join("config")).unwrap();
        fs::write(root.path().join(CONFIG), b"{broken").unwrap();
        assert!(prepare(root.path(), ID).is_err());
        assert_eq!(fs::read(root.path().join(CONFIG)).unwrap(), b"{broken");
        assert!(
            root.path()
                .join(minecraft_settings::FULLSCREEN_PENDING)
                .exists()
        );
        assert!(!root.path().join(FINGERPRINT).exists());
    }
}
