use super::*;
use crate::mod_settings::compatibility::{Candidates, Selection, json_patch};

pub(super) fn merge(profile: &Profile, previous: &[u8]) -> Result<(Vec<u8>, Selection), String> {
    profile.validate()?;
    let mut selection = Selection::waiting(profile.values.keys());
    if previous.is_empty() {
        return Ok((Vec::new(), selection));
    }
    let mut document = parse(previous)?;
    let mut candidates = Candidates::default();
    for (key, value) in &profile.values {
        // Clouds also touch vanilla options; unknown Sodium must not select a vanilla codec.
        if key == "quality.clouds" {
            continue;
        }
        let one = Profile {
            values: BTreeMap::from([(key.clone(), value.clone())]),
            ..profile.clone()
        };
        for minor in [2, 4, 5, 7, 8, 9] {
            let encoded: Value =
                serde_json::from_slice(&one.merge(b"", minor)?).map_err(|e| e.to_string())?;
            candidates.offer_document(key, &encoded);
        }
    }
    json_patch(
        &mut document,
        candidates,
        &mut selection,
        |key, path, raw| {
            let mut one = json!({});
            let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
            if parts.len() != 2 {
                return false;
            }
            one[parts[0]] = json!({parts[1]:raw});
            Profile::from_config(&serde_json::to_vec(&one).expect("JSON"))
                .is_ok_and(|p| p.values.contains_key(key))
        },
    );
    let output = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    Ok((output, selection))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn future_sodium_applies_existing_valid_fields_once_and_retries_only_changed_fields() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        super::super::tests::jar(dir, "sodium.jar", "0.9.99+mc26.4");
        assert_eq!(installed_minor(dir).unwrap(), Some(9));
        assert_eq!(installed_sync_minor(dir).unwrap(), Some(u32::MAX));
        fs::create_dir(dir.join("config")).unwrap();
        let config = json!({"performance":{"use_entity_culling":true,"chunk_build_defer_mode":"NEW_MODE","chunk_builder_threads":"auto"},"new":{"local":19}});
        fs::write(dir.join(CONFIG), serde_json::to_vec(&config).unwrap()).unwrap();
        let profile = Profile {
            values: BTreeMap::from([
                ("performance.use_entity_culling".into(), "false".into()),
                ("performance.chunk_build_defer_mode".into(), "ALWAYS".into()),
                ("performance.chunk_builder_threads".into(), "4".into()),
                ("quality.clouds".into(), "OFF".into()),
            ]),
            ..Default::default()
        };
        fs::write(dir.join(PENDING), serde_json::to_vec(&profile).unwrap()).unwrap();
        let report = apply_pending_report(dir, "26.3").unwrap();
        assert_eq!((report.applied.len(), report.deferred.len()), (1, 3));
        let mut after: Value =
            serde_json::from_slice(&fs::read(dir.join(CONFIG)).unwrap()).unwrap();
        assert_eq!(after["performance"]["use_entity_culling"], false);
        assert_eq!(after["performance"]["chunk_build_defer_mode"], "NEW_MODE");
        assert_eq!(after["new"]["local"], 19);
        assert!(!dir.join("options.txt").exists());
        let remainder: Profile =
            serde_json::from_slice(&fs::read(dir.join(PENDING)).unwrap()).unwrap();
        assert!(
            !remainder
                .values
                .contains_key("performance.use_entity_culling")
        );
        // Mod generates a compatible field later, while the user changes an already-synced field.
        after["performance"]["chunk_builder_threads"] = json!(0);
        after["performance"]["use_entity_culling"] = json!(true);
        fs::write(dir.join(CONFIG), serde_json::to_vec(&after).unwrap()).unwrap();
        let report = apply_pending_report(dir, "26.3").unwrap();
        assert_eq!((report.applied.len(), report.deferred.len()), (1, 2));
        let after: Value = serde_json::from_slice(&fs::read(dir.join(CONFIG)).unwrap()).unwrap();
        assert_eq!(after["performance"]["use_entity_culling"], true);
        assert_eq!(after["performance"]["chunk_builder_threads"], 4);
        let original = fs::read(dir.join(CONFIG)).unwrap();
        assert!(!apply_pending(dir, "26.3").unwrap());
        assert_eq!(fs::read(dir.join(CONFIG)).unwrap(), original);
    }
    #[test]
    fn old_alias_and_new_family_do_not_guess_between_two_formats() {
        let profile = Profile {
            values: BTreeMap::from([(
                "performance.chunk_build_defer_mode".into(),
                "ALWAYS".into(),
            )]),
            ..Default::default()
        };
        let (bytes, selection) = merge(
            &profile,
            br#"{"performance":{"always_defer_chunk_updates":false}}"#,
        )
        .unwrap();
        assert_eq!(selection.applied.len(), 1);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["performance"]["always_defer_chunk_updates"],
            true
        );
        let (bytes,selection) = merge(&profile,br#"{"performance":{"always_defer_chunk_updates":false,"chunk_build_defer_mode":"ZERO_FRAMES"}}"#).unwrap();
        assert!(selection.applied.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["performance"]["always_defer_chunk_updates"],
            false
        );
    }
}
