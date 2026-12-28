use super::*;
use crate::runtime::NetworkRuntime;
use gpui::{TestAppContext, VisualTestContext};
use noxmera_core::{InstanceStore, game::GameLauncher};
use std::{io::Write, path::Path};

pub(in crate::editor) fn jar(folder: &Path, file: &str, id: &str, version: &str) {
    let path = folder.join(file);
    let _ = std::fs::remove_file(&path);
    let mut jar = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    let meta =
        format!(r#"{{"schemaVersion":1,"id":"{id}","name":"{id} name","version":"{version}"}}"#);
    jar.write_all(meta.as_bytes()).unwrap();
    jar.finish().unwrap();
}
pub(in crate::editor) fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    let mut names: Vec<_> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.contains(".jar"))
        .collect();
    names.sort();
    names
}
pub(in crate::editor) fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
}
pub(in crate::editor) fn click<T: 'static>(
    window: WindowHandle<T>,
    selector: &'static str,
    cx: &mut TestAppContext,
) {
    let mut view = VisualTestContext::from_window(window.into(), cx);
    view.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = view
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not there"));
    view.simulate_click(bounds.center(), Default::default());
    settle(cx);
}

/// After a crash: one line, a window with a row per change, back in one press and undone
/// in another. Every button is in sight in the smallest window.
#[gpui::test]
fn a_crash_tells_what_changed_and_everything_returns_with_undo(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mut instance = noxmera_core::Instance::new("Fixture".into(), "1.21.1".into());
    instance.loader = Some("fabric".into());
    instance.loader_version = Some("0.16.0".into());
    store.create(&instance).unwrap();
    let folder = store.directory("Fixture").unwrap();
    let mods = folder.join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::create_dir_all(folder.join("config")).unwrap();
    let config = folder.join("config/iris.properties");
    jar(&mods, "iris-1.jar", "iris", "1.8.0+mc1.21.1");
    jar(&mods, "gone.jar", "gone", "1.0.0");
    std::fs::write(&config, "shaders=true\n").unwrap();
    last_good::remember(&store, "Fixture").unwrap();
    let good = names(&mods);

    std::fs::remove_file(mods.join("iris-1.jar")).unwrap();
    std::fs::remove_file(mods.join("gone.jar")).unwrap();
    jar(&mods, "iris-2.jar", "iris", "1.9.0+mc1.21.1");
    jar(&mods, "new.jar", "new", "1.0.0");
    std::fs::write(&config, "shaders=false\n").unwrap();
    let mut settings = InstanceSettings::from(&instance);
    settings.max_memory = Some(3000);
    store.save_settings("Fixture", &settings, None).unwrap();
    let broken = names(&mods);
    std::fs::write(
        folder.join("noxmera-launch.log"),
        "---- Minecraft Crash Report ----\nDescription: Rendering\n\nSuspected Mods: Iris (iris)\n",
    )
    .unwrap();

    cx.update(|cx| {
        cx.set_global(crate::theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let runtime = NetworkRuntime::new().unwrap();
    let accounts = cx.new(|cx| {
        crate::accounts::Accounts::fixture(
            noxmera_core::accounts::AccountStore::new(store.paths().clone()),
            runtime.clone(),
            cx,
        )
    });
    let size = gpui::size(px(1000.), px(760.));
    let editor = cx.open_window(size, |_, cx| {
        InstanceEditor::new(
            "Fixture".into(),
            store.clone(),
            GameLauncher::default(),
            runtime,
            accounts,
            cx,
        )
    });
    settle(cx);
    editor
        .update(cx, |this, _, cx| {
            this.section = super::super::Section::Console;
            this.analyze_exit(true, cx)
        })
        .unwrap();
    settle(cx);
    editor
        .read_with(cx, |this, cx| {
            let found = this.last_good.found.as_ref().unwrap();
            let line = summary(found, Local::now(), cx);
            assert!(line.contains("today at"), "{line}");
            assert!(
                line.ends_with("iris name, new name, gone name and 2 more."),
                "{line}"
            );
            assert_eq!(this.last_good.suspects, ["iris-2.jar"]);
            let rows: Vec<_> = found.mods.iter().map(|item| told(item, cx)).collect();
            assert_eq!(
                rows,
                [
                    "Updated: 1.8.0 → 1.9.0",
                    "New: it was not there",
                    "No longer there"
                ]
            );
        })
        .unwrap();

    editor
        .update(cx, |this, _, cx| this.open_last_good(cx))
        .unwrap();
    settle(cx);
    let window = editor
        .read_with(cx, |this, _| this.last_good.window.unwrap())
        .unwrap();
    let fits = |ids: &[&'static str], cx: &mut TestAppContext| {
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_resize(gpui::size(px(480.), px(300.)));
        view.update(|window, cx| window.draw(cx).clear(cx));
        for id in ids {
            let bounds = view.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
            assert!(
                bounds.left() >= px(0.)
                    && bounds.right() <= px(480.)
                    && bounds.bottom() <= px(300.)
                    && bounds.size.height > px(20.),
                "{id}: {bounds:?}"
            );
        }
    };
    fits(&["last-good-list", "last-good-all"], cx);
    click(window, "last-good-all", cx);
    let mut expected = good;
    expected.push("new.jar.disabled".into());
    expected.sort();
    assert_eq!(names(&mods), expected);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "shaders=true\n");
    let memory = |cx: &mut TestAppContext| {
        editor
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                this.editor.as_ref().unwrap().draft.max_memory
            })
            .unwrap()
    };
    assert_eq!(memory(cx), None, "the form follows");
    editor
        .read_with(cx, |this, cx| {
            let state = &this.last_good;
            assert!(state.undo && state.found.as_ref().unwrap().is_empty());
            // The list would only undo the mods.
            assert_eq!(this.mods.read(cx).undoable(), None);
        })
        .unwrap();
    fits(&["last-good-undo", "last-good-play"], cx);

    click(window, "last-good-undo", cx);
    assert_eq!(names(&mods), broken);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "shaders=false\n");
    assert_eq!(memory(cx), Some(3000));

    // One alone; the rest stays, with everything still in sight.
    editor
        .update(cx, |this, _, cx| {
            let found = this.last_good.found.clone().unwrap();
            let iris = found.mods[0].clone();
            this.change_last_good(
                Change::Return(Choice::Mods(vec![iris]), Some("Iris".into())),
                cx,
            );
        })
        .unwrap();
    settle(cx);
    assert_eq!(names(&mods), ["iris-1.jar", "new.jar"]);
    fits(
        &[
            "last-good-list",
            "last-good-undo",
            "last-good-play",
            "last-good-all",
        ],
        cx,
    );
    editor
        .read_with(cx, |this, cx| {
            assert_eq!(this.last_good.found.as_ref().unwrap().count(), 4);
            assert!(this.mods.read(cx).undoable().is_some());
        })
        .unwrap();
}

#[gpui::test]
fn the_line_says_when_and_whether_nothing_changed(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        cx.set_global(crate::theme::Theme::default_at(root.path()));
        let now = Local.with_ymd_and_hms(2026, 12, 27, 9, 0, 0).unwrap();
        let at = |day, hour| {
            let time = Local.with_ymd_and_hms(2026, 12, day, hour, 14, 0).unwrap();
            u64::try_from(time.timestamp()).unwrap()
        };
        assert_eq!(day(at(27, 8), now, cx), "today at 08:14");
        assert_eq!(day(at(26, 22), now, cx), "yesterday at 22:14");
        assert_eq!(day(at(20, 22), now, cx), "20/12/2026 at 22:14");
        let mut found = Comparison {
            when: at(26, 22),
            ..Default::default()
        };
        assert!(summary(&found, now, cx).starts_with("No mod or setting has changed"));
        found.files = vec!["config/a.toml".into()];
        assert!(summary(&found, now, cx).ends_with(": 1 mod settings file."));
        found.moved = Some(("1.21.1 Fabric".into(), "26.3 Fabric".into()));
        assert!(
            summary(&found, now, cx).ends_with("with 1.21.1 Fabric, and now it is 26.3 Fabric.")
        );
        assert_eq!(versions("1.0+a", "1.0+b"), "1.0+a → 1.0+b");
    });
}
