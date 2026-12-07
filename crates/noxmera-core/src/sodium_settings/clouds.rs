//! One cloud preference, translated to the two incompatible Sodium/vanilla formats.
use super::*;

pub(super) fn migrate(values: &mut BTreeMap<String, String>) -> Result<(), String> {
    let enabled = values.remove("quality.enable_clouds");
    let quality = values.remove("quality.cloud_quality");
    if enabled
        .as_deref()
        .is_some_and(|v| !matches!(v, "true" | "false"))
        || quality
            .as_deref()
            .is_some_and(|v| !matches!(v, "DEFAULT" | "FAST" | "FANCY"))
    {
        return Err("Invalid legacy Sodium clouds preference".into());
    }
    if enabled.is_some() || quality.is_some() {
        let mode = if enabled.as_deref() == Some("false") {
            "OFF"
        } else {
            quality.as_deref().unwrap_or("DEFAULT")
        };
        values
            .entry("quality.clouds".into())
            .or_insert_with(|| mode.into());
    }
    Ok(())
}

pub(super) fn import(
    document: &Value,
    values: &mut BTreeMap<String, String>,
) -> Result<usize, String> {
    let mut legacy = BTreeMap::new();
    for key in ["enable_clouds", "cloud_quality"] {
        if let Some(raw) = document.get("quality").and_then(|v| v.get(key)) {
            let value = raw
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| raw.to_string());
            legacy.insert(format!("quality.{key}"), value);
        }
    }
    let count = legacy.len();
    migrate(&mut legacy)?;
    values.extend(legacy);
    Ok(count)
}

pub(super) fn encode_legacy(document: &mut Value, mode: Option<&str>) -> Result<(), String> {
    let Some(mode @ ("OFF" | "FAST" | "FANCY")) = mode else {
        return Ok(());
    };
    let quality = document
        .as_object_mut()
        .expect("validated object")
        .entry("quality")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Sodium quality must be an object")?;
    quality.insert("enable_clouds".into(), json!(mode != "OFF"));
    // OFF is not a member of Sodium 0.2's GraphicsQuality enum.
    quality.insert(
        "cloud_quality".into(),
        json!(if mode == "OFF" { "DEFAULT" } else { mode }),
    );
    Ok(())
}

pub(super) fn resolve(
    profile: &Profile,
    previous: Option<&[u8]>,
    minecraft: &str,
    minor: u32,
) -> Result<(Profile, Option<Vec<u8>>), String> {
    let mut resolved = profile.clone();
    let mode = profile
        .values
        .get("quality.clouds")
        .map(String::as_str)
        .unwrap_or("DEFAULT");
    if mode == "DEFAULT" && minor != 2 {
        return Ok((resolved, None));
    }
    let text = std::str::from_utf8(previous.unwrap_or_default())
        .map_err(|_| "options.txt is not UTF-8")?;
    let current = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| *key == "renderClouds")
        .map(|(_, value)| value)
        .next_back();
    if mode == "DEFAULT" {
        if let Some(current) = current {
            let decoded = current.trim_matches('"');
            let inherited = match decoded {
                "false" => "OFF",
                "fast" => "FAST",
                "true" => "FANCY",
                _ => return Err("Invalid Minecraft clouds preference".into()),
            };
            resolved
                .values
                .insert("quality.clouds".into(), inherited.into());
        }
        return Ok((resolved, None));
    }
    // Use the Minecraft codec itself so quoting and supported versions cannot diverge.
    let raw = match mode {
        "OFF" => "false",
        "FAST" => "fast",
        "FANCY" => "true",
        _ => return Err("Invalid Sodium clouds preference".into()),
    };
    let mc = crate::minecraft_settings::SharedSettings {
        values: BTreeMap::from([("renderClouds".into(), raw.into())]),
        ..Default::default()
    };
    let exported = mc.options_for(minecraft)?;
    let line = exported
        .lines()
        .find(|line| line.starts_with("renderClouds:"))
        .ok_or("Minecraft version has no verified clouds format; configuration kept")?;
    let mut output = String::new();
    for old in text.lines().filter(|old| !old.starts_with("renderClouds:")) {
        output.push_str(old);
        output.push('\n');
    }
    output.push_str(line);
    output.push('\n');
    if output.len() as u64 > LIMIT {
        return Err("options.txt exceeds 256 KiB".into());
    }
    Ok((resolved, Some(output.into_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_disabled_checkbox_wins_and_pending_snapshots_migrate() {
        let mut old = serde_json::to_value(Profile::default()).unwrap();
        let values = old["values"].as_object_mut().unwrap();
        values.remove("quality.clouds");
        values.insert("quality.enable_clouds".into(), json!("false"));
        values.insert("quality.cloud_quality".into(), json!("FAST"));
        let profile: Profile = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(profile.values["quality.clouds"], "OFF");
        let saved = serde_json::to_string(&profile).unwrap();
        assert!(!saved.contains("enable_clouds"));
        assert!(!saved.contains("cloud_quality"));
        old["values"]["quality.enable_clouds"] = json!("true");
        assert_eq!(
            serde_json::from_value::<Profile>(old.clone())
                .unwrap()
                .values["quality.clouds"],
            "FAST"
        );
        old["values"]["quality.enable_clouds"] = json!("invalid");
        assert!(serde_json::from_value::<Profile>(old).is_err());
        let imported =
            Profile::from_config(br#"{"quality":{"enable_clouds":false,"cloud_quality":"FANCY"}}"#)
                .unwrap();
        assert_eq!(imported.values["quality.clouds"], "OFF");
    }
    #[test]
    fn clouds_use_real_target_codecs_and_preserve_all_other_options() {
        for (version, quoted) in [
            ("1.16.5", false),
            ("1.18.2", false),
            ("1.19", true),
            ("26.3", true),
        ] {
            for (mode, raw) in [("OFF", "false"), ("FAST", "fast"), ("FANCY", "true")] {
                let mut profile = Profile::default();
                profile.values.insert("quality.clouds".into(), mode.into());
                let (_, output) = resolve(
                    &profile,
                    Some(b"version:1234\nfullscreen:true\nrenderClouds:fast\nmod_option:custom\n"),
                    version,
                    9,
                )
                .unwrap();
                let text = String::from_utf8(output.unwrap()).unwrap();
                let encoded = if quoted {
                    format!("\"{raw}\"")
                } else {
                    raw.into()
                };
                assert!(
                    text.contains(&format!("renderClouds:{encoded}\n")),
                    "{version}: {text}"
                );
                assert!(text.starts_with("version:1234\nfullscreen:true\nmod_option:custom\n"));
                assert_eq!(text.matches("renderClouds:").count(), 1);
                let legacy: Value =
                    serde_json::from_slice(&profile.merge(b"{}", 2).unwrap()).unwrap();
                assert_eq!(legacy["quality"]["enable_clouds"], mode != "OFF");
                assert_ne!(legacy["quality"]["cloud_quality"], "OFF");
            }
        }
    }
    #[test]
    fn default_inherits_minecraft_instead_of_overriding_it() {
        let profile = Profile::default();
        let (legacy, output) =
            resolve(&profile, Some(b"renderClouds:false\n"), "1.16.5", 2).unwrap();
        assert!(output.is_none());
        let config: Value = serde_json::from_slice(&legacy.merge(b"{}", 2).unwrap()).unwrap();
        assert_eq!(config["quality"]["enable_clouds"], false);
        assert!(
            resolve(&profile, Some(b"renderClouds:\"false\"\n"), "26.3", 9)
                .unwrap()
                .1
                .is_none()
        );
    }
    #[test]
    fn migrated_snapshot_disables_clouds_in_old_and_modern_instances() {
        for (version, minor, raw) in [("1.16.5", 2, "false"), ("26.3", 9, "\"false\"")] {
            let root = tempfile::tempdir().unwrap();
            let directory = root.path();
            super::super::tests::jar(
                directory,
                "sodium.jar",
                if minor == 2 { "0.2.0" } else { "0.9.2" },
            );
            fs::write(
                directory.join("options.txt"),
                b"version:5023\nrenderClouds:fast\nfullscreen:true\ncustom:value\n",
            )
            .unwrap();
            let mut snapshot = serde_json::to_value(Profile::default()).unwrap();
            let values = snapshot["values"].as_object_mut().unwrap();
            values.remove("quality.clouds");
            values.insert("quality.enable_clouds".into(), json!("false"));
            values.insert("quality.cloud_quality".into(), json!("FAST"));
            fs::write(
                directory.join(PENDING),
                serde_json::to_vec(&snapshot).unwrap(),
            )
            .unwrap();
            assert!(apply_pending(directory, version).unwrap());
            let text = fs::read_to_string(directory.join("options.txt")).unwrap();
            assert!(text.contains(&format!("renderClouds:{raw}\n")));
            assert!(text.contains("fullscreen:true\ncustom:value\n"));
            assert!(text.starts_with("version:5023\n"));
            let config: Value =
                serde_json::from_slice(&fs::read(directory.join(CONFIG)).unwrap()).unwrap();
            if minor == 2 {
                assert_eq!(config["quality"]["enable_clouds"], false);
                assert_eq!(config["quality"]["cloud_quality"], "DEFAULT");
            } else {
                assert!(config["quality"].get("enable_clouds").is_none());
            }
            assert!(!directory.join(PENDING).exists());
        }
    }
    #[test]
    fn unknown_minecraft_format_or_bad_options_does_not_partially_apply_json() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path();
        fs::create_dir(directory.join("config")).unwrap();
        let original = b"{\"quality\":{\"custom\":42}}";
        fs::write(directory.join(CONFIG), original).unwrap();
        let mut profile = Profile::default();
        profile.values.insert("quality.clouds".into(), "OFF".into());
        assert!(apply_to(&profile, directory, 9, "26w42a").is_err());
        assert_eq!(fs::read(directory.join(CONFIG)).unwrap(), original);
        fs::write(directory.join("options.txt"), [255, 254]).unwrap();
        assert!(apply_to(&profile, directory, 9, "26.3").is_err());
        assert_eq!(fs::read(directory.join(CONFIG)).unwrap(), original);
    }
}
