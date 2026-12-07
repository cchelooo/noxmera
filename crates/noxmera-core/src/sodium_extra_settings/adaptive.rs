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
        // Same spelling has different ranges across old/new builds. Use their intersection.
        if key == "extra_settings.cloud_height"
            && !(0..=255).contains(&value.parse::<i32>().expect("validated"))
        {
            continue;
        }
        let one = Profile {
            values: BTreeMap::from([(key.clone(), value.clone())]),
            ..profile.clone()
        };
        for release in RELEASES {
            let encoded: Value =
                serde_json::from_slice(&one.merge(b"", release)?).map_err(|e| e.to_string())?;
            candidates.offer_document(key, &encoded);
        }
    }
    json_patch(&mut document, candidates, &mut selection, |key, _, raw| {
        let value = raw
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| raw.to_string());
        validate_value(key, &value).is_ok()
            && (key != "extra_settings.cloud_height"
                || value.parse::<i32>().is_ok_and(|v| (0..=255).contains(&v)))
    });
    let output = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    Ok((output, selection))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn future_extra_preserves_new_fields_types_and_ranges_and_consumes_only_successes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        super::super::tests::jar(dir, "extra.jar", "0.10.0+mc27.1");
        fs::create_dir(dir.join("config")).unwrap();
        let original = json!({"animation_settings":{"water":true,"lava":"new-format"},"extra_settings":{"cloud_height":200,"show_fps":false},"new":{"per_world":[1,2]}});
        fs::write(dir.join(CONFIG), serde_json::to_vec(&original).unwrap()).unwrap();
        let profile = Profile {
            values: BTreeMap::from([
                ("animation_settings.water".into(), "false".into()),
                ("animation_settings.lava".into(), "false".into()),
                ("extra_settings.cloud_height".into(), "-64".into()),
                ("extra_settings.show_fps".into(), "true".into()),
            ]),
            ..Default::default()
        };
        fs::write(dir.join(PENDING), serde_json::to_vec(&profile).unwrap()).unwrap();
        let report = apply_pending_report(dir).unwrap();
        assert_eq!((report.applied.len(), report.deferred.len()), (2, 2));
        let after: Value = serde_json::from_slice(&fs::read(dir.join(CONFIG)).unwrap()).unwrap();
        assert_eq!(after["animation_settings"]["water"], false);
        assert_eq!(after["animation_settings"]["lava"], "new-format");
        assert_eq!(after["extra_settings"]["cloud_height"], 200);
        assert_eq!(after["extra_settings"]["show_fps"], true);
        assert_eq!(after["new"], original["new"]);
        let original = fs::read(dir.join(CONFIG)).unwrap();
        assert!(!apply_pending(dir).unwrap());
        assert_eq!(fs::read(dir.join(CONFIG)).unwrap(), original);
        let remainder: Profile =
            serde_json::from_slice(&fs::read(dir.join(PENDING)).unwrap()).unwrap();
        assert_eq!(remainder.values.len(), 2);
    }
}
