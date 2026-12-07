use super::*;
use std::{fs, io::Write};

fn setup(cx: &mut gpui::TestAppContext) -> (tempfile::TempDir, LauncherPaths, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        crate::ui::input::init(cx);
    });
    let store = noxmera_core::InstanceStore::new(paths.clone());
    store
        .create(&noxmera_core::Instance::new(
            "existing".into(),
            "26.3".into(),
        ))
        .unwrap();
    let directory = store.directory("existing").unwrap();
    fs::create_dir(directory.join("mods")).unwrap();
    for (file, id, version) in [
        ("sodium.jar", "sodium", "0.9.2+mc26.3"),
        ("renamed.jar", "sodium-extra", "0.9.4+mc26.3"),
    ] {
        let mut jar =
            zip::ZipWriter::new(fs::File::create(directory.join("mods").join(file)).unwrap());
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(jar, r#"{{"id":"{id}","version":"{version}"}}"#).unwrap();
        jar.finish().unwrap();
    }
    (root, paths, directory)
}

fn open(
    cx: &mut gpui::TestAppContext,
    paths: &LauncherPaths,
) -> gpui::WindowHandle<SodiumModsSettings> {
    let paths = paths.clone();
    let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
        SodiumModsSettings::new(paths, Default::default(), cx)
    });
    cx.run_until_parked();
    view
}

#[gpui::test]
fn sodium_drafts_save_inheritance_and_existing_application_are_explicit(
    cx: &mut gpui::TestAppContext,
) {
    let (_root, paths, directory) = setup(cx);
    let view = open(cx, &paths);
    view.update(cx, |this, _, cx| {
        let section = this.section_mut(Mod::Sodium);
        assert!(!section.apply_existing);
        section.inputs["performance.chunk_builder_threads"]
            .update(cx, |input, cx| input.set_value("2", cx));
        let values = &mut section.draft.values;
        values.insert("quality.hidden_fluid_culling".into(), "false".into());
        values.insert("quality.clouds".into(), "OFF".into());
        this.save(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!directory.join("config/sodium-options.json").exists());
    let saved = sodium::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(saved.values["performance.chunk_builder_threads"], "2");
    assert_eq!(saved.values["quality.clouds"], "OFF");
    // Sodium Extra was not touched, so its profile is not written.
    assert!(
        extra::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .is_none()
    );
    cx.update_window(view.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    view.update(cx, |this, _, cx| {
        this.section_mut(Mod::Sodium).apply_existing = true;
        this.save(cx);
        assert!(this.busy && this.progress.is_some());
    })
    .unwrap();
    cx.run_until_parked();
    let config: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("config/sodium-options.json")).unwrap())
            .unwrap();
    assert_eq!(config["performance"]["chunk_builder_threads"], 2);
    assert_eq!(config["quality"]["hidden_fluid_culling"], false);
    let options = fs::read_to_string(directory.join("options.txt")).unwrap();
    assert!(options.contains("renderClouds:\"false\"\n"));
    assert!(
        !config["quality"]
            .as_object()
            .unwrap()
            .contains_key("clouds")
    );
    assert!(!directory.join("config/sodium-extra-options.json").exists());
    view.update(cx, |this, _, _| {
        assert!(!this.section(Mod::Sodium).apply_existing && !this.busy);
        assert!(this.progress.is_none());
        assert!(this.message.as_ref().unwrap().contains("Applied: 1"));
    })
    .unwrap();
    let store = noxmera_core::InstanceStore::new(paths.clone());
    store
        .create(&noxmera_core::Instance::new("future".into(), "26.3".into()))
        .unwrap();
    assert!(
        store
            .directory("future")
            .unwrap()
            .join(sodium::PENDING)
            .exists()
    );
}

#[gpui::test]
fn sodium_extra_applies_only_on_save_and_every_page_draws(cx: &mut gpui::TestAppContext) {
    let (_root, paths, directory) = setup(cx);
    let view = open(cx, &paths);
    view.update(cx, |this, _, cx| {
        this.select(Mod::Extra, cx);
        let section = this.section_mut(Mod::Extra);
        section
            .draft
            .values
            .insert("animation_settings.water".into(), "false".into());
        section.inputs["extra_settings.cloud_height"]
            .update(cx, |input, cx| input.set_value("224", cx));
        this.save(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!directory.join("config/sodium-extra-options.json").exists());
    let saved = extra::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(saved.values["extra_settings.cloud_height"], "224");
    assert!(
        sodium::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .is_none()
    );
    // Every page of both mods draws at the minimum size, in both interface languages.
    for english in [true, false] {
        cx.update(|cx| {
            cx.global_mut::<theme::Theme>().language = if english {
                theme::Language::English
            } else {
                theme::Language::Spanish
            }
        });
        for kind in Mod::ALL {
            for tab in 0..kind.tabs().len() {
                view.update(cx, |this, _, cx| {
                    this.select(kind, cx);
                    this.section_mut(kind).tab = tab;
                    this.scroll = UniformListScrollHandle::new();
                })
                .unwrap();
                cx.update_window(view.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            }
        }
    }
    cx.simulate_window_resize(view.into(), gpui::size(px(1000.), px(720.)));
    cx.run_until_parked();
    cx.update_window(view.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    view.update(cx, |this, _, cx| {
        this.section_mut(Mod::Extra).apply_existing = true;
        this.save(cx);
        assert!(this.busy && this.progress.is_some());
    })
    .unwrap();
    cx.run_until_parked();
    let config: serde_json::Value = serde_json::from_slice(
        &fs::read(directory.join("config/sodium-extra-options.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(config["extra_settings"]["cloud_height"], 224);
    assert_eq!(config["animation_settings"]["water"], false);
    view.update(cx, |this, _, _| {
        assert!(!this.section(Mod::Extra).apply_existing && !this.busy);
        assert!(this.progress.is_none());
    })
    .unwrap();
    let instances = noxmera_core::InstanceStore::new(paths.clone());
    instances
        .create(&noxmera_core::Instance::new("future".into(), "26.3".into()))
        .unwrap();
    assert!(
        instances
            .directory("future")
            .unwrap()
            .join(extra::PENDING)
            .is_file()
    );
}

#[gpui::test]
fn save_writes_only_changed_mods_and_reports_each(cx: &mut gpui::TestAppContext) {
    let (_root, paths, _directory) = setup(cx);
    let view = open(cx, &paths);
    view.update(cx, |this, _, cx| this.save(cx)).unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, _| {
        assert_eq!(this.message.as_deref(), Some("No changes to save."));
    })
    .unwrap();
    assert!(
        sodium::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .is_none()
    );
    assert!(
        extra::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .is_none()
    );
    // An invalid value selects its mod and saves nothing.
    view.update(cx, |this, _, cx| {
        this.section_mut(Mod::Extra).inputs["extra_settings.cloud_height"]
            .update(cx, |input, cx| input.set_value("9999", cx));
        this.section_mut(Mod::Sodium).draft.enabled = false;
        this.save(cx);
        assert_eq!(this.selected, Mod::Extra);
        assert!(!this.busy);
    })
    .unwrap();
    assert!(
        sodium::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .is_none()
    );
    // Both changed: both written, one line each.
    view.update(cx, |this, _, cx| {
        this.section_mut(Mod::Extra).inputs["extra_settings.cloud_height"]
            .update(cx, |input, cx| input.set_value("200", cx));
        this.save(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        !sodium::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_eq!(
        extra::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .unwrap()
            .values["extra_settings.cloud_height"],
        "200"
    );
    view.update(cx, |this, _, cx| {
        let message = this.message.clone().unwrap();
        assert!(message.starts_with("Sodium: "), "{message}");
        assert!(message.contains("\nSodium Extra: "), "{message}");
        // Reopened drafts now match the disk again.
        this.save(cx);
        assert_eq!(this.message.as_deref(), Some("No changes to save."));
    })
    .unwrap();
}
