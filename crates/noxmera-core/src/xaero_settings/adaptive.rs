use super::*;
use crate::mod_settings::compatibility::{Selection, fingerprint};

pub(super) fn format(
    directory: &Path,
    component: Component,
    version: &str,
) -> Result<Option<(bool, bool)>, String> {
    if let Ok(modern) = modern(component, version) {
        return Ok(Some((modern, true)));
    }
    let installed = crate::mod_settings::installed_mod(directory, component.id())?
        .ok_or("Xaero not installed")?;
    format_installed(directory, component, &installed)
}
pub(super) fn format_installed(
    directory: &Path,
    component: Component,
    installed: &crate::mod_settings::InstalledMod,
) -> Result<Option<(bool, bool)>, String> {
    if let Ok(modern) = modern(component, &installed.version) {
        return Ok(Some((modern, true)));
    }
    if fingerprint(installed, component.id())?.as_deref() == Some("modern") {
        return Ok(Some((true, true)));
    }
    let client = safe_relative(
        directory,
        &format!("config/xaero/{}/client.cfg", component.folder()),
    )?;
    let modern_exists =
        read(&client)?.is_some() && read(&target(directory, component, true)?)?.is_some();
    let legacy_exists = read(&target(directory, component, false)?)?.is_some();
    match (modern_exists, legacy_exists) {
        (true, false) => Ok(Some((true, false))),
        (false, true) => Ok(Some((false, false))),
        _ => Ok(None), // Missing or conflicting formats wait for explicit support.
    }
}

pub(super) fn filter(
    profile: &Profile,
    component: Component,
    previous: &[u8],
    modern: bool,
    verified: bool,
) -> Result<(Profile, Selection), String> {
    profile.validate()?;
    let text = text(previous)?;
    let mut selected = profile.clone();
    selected.values.clear();
    let keys = profile.values.keys().filter(|key| {
        DEFINITIONS
            .iter()
            .any(|d| d.key == key.as_str() && d.component == component)
    });
    let mut selection = Selection::waiting(keys);
    for d in DEFINITIONS
        .iter()
        .filter(|d| d.component == component && !matches!(d.kind, Kind::Key))
    {
        let Some(desired) = profile.values.get(d.key) else {
            continue;
        };
        let Some((name, codec)) = key(d, modern) else {
            continue;
        };
        if encode(desired, codec).is_none() {
            continue;
        }
        let values: Vec<_> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once(if modern { '=' } else { ':' }))
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .collect();
        if verified || (values.len() == 1 && decode(d, values[0], codec).is_ok()) {
            selected.values.insert(d.key.into(), desired.clone());
            selection.accept(d.key);
        }
    }
    Ok((selected, selection))
}

pub(super) fn filter_bindings(
    edits: &mut BTreeMap<String, String>,
    previous: &[u8],
    selection: &mut Selection,
    profile: &Profile,
    component: Component,
    modern: bool,
    verified_version: bool,
) -> Result<(), String> {
    let text = text(previous)?;
    edits.retain(|key, _| {
        verified_version || {
            let values: Vec<_> = text
                .lines()
                .filter_map(|l| l.split_once(':'))
                .filter(|(k, _)| k == key)
                .map(|(_, v)| v)
                .collect();
            values.len() == 1 && crate::minecraft_settings::valid_key(values[0])
        }
    });
    for d in DEFINITIONS
        .iter()
        .filter(|d| d.component == component && matches!(d.kind, Kind::Key))
    {
        let name = if modern {
            Some(d.modern)
        } else {
            d.legacy.map(|v| v.0)
        };
        if profile.values.contains_key(d.key)
            && name.is_some_and(|n| edits.contains_key(&format!("key_{n}")))
        {
            selection.accept(d.key);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn future_maps_use_active_profile_keep_new_fields_and_retry_only_unresolved_preferences() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        super::super::tests::jar(dir, Component::Minimap, "27.0.0");
        let client = dir.join("config/xaero/minimap/client.cfg");
        fs::create_dir_all(client.parent().unwrap().join("profiles")).unwrap();
        fs::write(&client, "current_profile = Personal\n").unwrap();
        let config = dir.join("config/xaero/minimap/profiles/Personal.cfg");
        let default = dir.join("config/xaero/minimap/profiles/default.cfg");
        fs::write(&default, "display_minimap = true\n").unwrap();
        fs::write(
            &config,
            "# keep\ndisplay_minimap = true\nminimap_ui_scale = new_mode\nnew_feature = local\n",
        )
        .unwrap();
        fs::write(
            dir.join("options.txt"),
            "key_gui.xaero_new_waypoint:key.keyboard.b\nkey_other.mod:key.keyboard.p\n",
        )
        .unwrap();
        let profile = Profile {
            values: BTreeMap::from([
                ("minimap.display_minimap".into(), "false".into()),
                ("minimap.minimap_ui_scale".into(), "2".into()),
                (
                    "minimap.gui.xaero_new_waypoint".into(),
                    "key.keyboard.n".into(),
                ),
            ]),
            ..Default::default()
        };
        fs::write(
            dir.join(Component::Minimap.pending()),
            serde_json::to_vec(&profile).unwrap(),
        )
        .unwrap();
        let report = apply_pending_report(dir).unwrap();
        assert_eq!((report.applied.len(), report.deferred.len()), (2, 1));
        let after = fs::read_to_string(&config).unwrap();
        assert!(after.contains("display_minimap = false\n"));
        assert!(after.contains("minimap_ui_scale = new_mode\nnew_feature = local\n"));
        assert_eq!(
            fs::read_to_string(default).unwrap(),
            "display_minimap = true\n"
        );
        assert!(
            fs::read_to_string(dir.join("options.txt"))
                .unwrap()
                .contains("key_gui.xaero_new_waypoint:key.keyboard.n\n")
        );
        fs::write(
            &config,
            after
                .replace("display_minimap = false", "display_minimap = true")
                .replace("minimap_ui_scale = new_mode", "minimap_ui_scale = 1"),
        )
        .unwrap();
        let report = apply_pending_report(dir).unwrap();
        assert_eq!((report.applied.len(), report.deferred.len()), (1, 0));
        assert!(!dir.join(Component::Minimap.pending()).exists());
        let after = fs::read_to_string(&config).unwrap();
        assert!(after.contains("display_minimap = true\n"));
        assert!(after.contains("minimap_ui_scale = 2\n"));
    }
    #[test]
    fn unknown_legacy_uses_explicit_codec_and_never_adds_missing_options() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        super::super::tests::jar(dir, Component::Minimap, "24.0.0");
        fs::create_dir(dir.join("config")).unwrap();
        fs::write(
            dir.join(Component::Minimap.legacy_path()),
            "minimap:true\nuiScale:0\nnew:preserved\n",
        )
        .unwrap();
        let profile = Profile {
            values: BTreeMap::from([
                ("minimap.display_minimap".into(), "false".into()),
                ("minimap.minimap_ui_scale".into(), "3".into()),
                ("minimap.display_radar".into(), "false".into()),
            ]),
            ..Default::default()
        };
        let selection = apply_component_report(dir, Component::Minimap, &profile)
            .unwrap()
            .unwrap();
        assert_eq!((selection.applied.len(), selection.deferred.len()), (2, 1));
        let after = fs::read_to_string(dir.join(Component::Minimap.legacy_path())).unwrap();
        assert!(
            after.contains("minimap:false\n")
                && after.contains("uiScale:3\n")
                && after.contains("new:preserved\n")
        );
        assert!(!after.contains("entityRadar"));
        assert!(!dir.join("options.txt").exists());
    }
}
