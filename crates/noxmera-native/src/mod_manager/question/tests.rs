use super::super::status_tests::open_manager;
use super::*;
use std::{io::Write, path::Path};

const LIBRARY: &str = r#","custom":{"modmenu":{"badges":["library"]}}"#;

/// A Fabric instance with these mods; the second text is extra metadata.
fn open(
    cx: &mut gpui::TestAppContext,
    root: &Path,
    mods: &[(&str, &str)],
) -> (WindowHandle<ModManager>, GameLauncher, std::path::PathBuf) {
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root));
    let mut instance = noxmera_core::Instance::new("test".into(), "26.3".into());
    instance.loader = Some("fabric".into());
    instances.create(&instance).unwrap();
    let folder = ModStore::new(instances, "test".into())
        .folder(false)
        .unwrap();
    for (id, rest) in mods {
        let file = std::fs::File::create(folder.join(format!("{id}.jar"))).unwrap();
        let mut jar = zip::ZipWriter::new(file);
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let text = format!(r#"{{"schemaVersion":1,"id":"{id}","version":"1.0.0"{rest}}}"#);
        jar.write_all(text.as_bytes()).unwrap();
        jar.start_file("icon.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        let mut icon = std::io::Cursor::new(vec![]);
        image::RgbaImage::new(2, 2)
            .write_to(&mut icon, image::ImageFormat::Png)
            .unwrap();
        jar.write_all(&icon.into_inner()).unwrap();
        jar.finish().unwrap();
    }
    open_manager(cx, root, ContentKind::Mod, &[])
}
fn files(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    let mut names: Vec<_> = entries
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}
fn select_and_delete(
    view: WindowHandle<ModManager>,
    names: &[&str],
    cx: &mut gpui::TestAppContext,
) {
    let names = names.iter().map(|name| (*name).to_owned()).collect();
    view.update(cx, |this, window, cx| {
        this.selected = names;
        this.delete(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
}
fn draw(view: WindowHandle<ModManager>, cx: &mut gpui::TestAppContext) {
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}
fn click(view: WindowHandle<ModManager>, name: &'static str, cx: &mut gpui::TestAppContext) {
    draw(view, cx);
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let bounds = visual
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("{name}"));
    visual.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
}
fn asked(view: WindowHandle<ModManager>, cx: &mut gpui::TestAppContext) -> bool {
    view.read_with(cx, |this, _| this.question.is_some())
        .unwrap()
}

#[gpui::test]
fn deleting_a_mod_offers_what_only_it_needed(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (view, _game, folder) = open(
        cx,
        root.path(),
        &[
            ("minimap", r#","depends":{"config":"*","maths":"*"}"#),
            ("config", LIBRARY),
            ("maths", LIBRARY),
            ("other", ""),
        ],
    );
    // Nothing else is touched: the system dialog, as always.
    select_and_delete(view, &["other.jar"], cx);
    assert!(!asked(view, cx));
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert_eq!(files(&folder), ["config.jar", "maths.jar", "minimap.jar"]);

    select_and_delete(view, &["minimap.jar"], cx);
    assert!(asked(view, cx) && !cx.has_pending_prompt());
    click(view, "status-warning-cancel", cx);
    assert_eq!(files(&folder).len(), 3);

    // The launcher did not bring these, so they leave only when chosen.
    select_and_delete(view, &["minimap.jar"], cx);
    click(view, "question-unused-1", cx);
    click(view, "status-warning-confirm", cx);
    assert_eq!(files(&folder), ["config.jar"]);
    assert!(!asked(view, cx) && !cx.has_pending_prompt());
}

#[gpui::test]
fn what_others_need_is_disabled_or_deleted_only_after_asking(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let needs = r#","depends":{"base":"*"}"#;
    let (view, _game, folder) = open(
        cx,
        root.path(),
        &[
            ("base", ""),
            ("addon", needs),
            ("extra", needs),
            ("other", ""),
        ],
    );
    let set = |cx: &mut gpui::TestAppContext, name: &str, enabled: bool| {
        view.update(cx, |this, _, cx| this.toggle_file(name.into(), enabled, cx))
            .unwrap();
        cx.run_until_parked();
    };
    set(cx, "other.jar", false);
    assert!(!asked(view, cx) && folder.join("other.jar.disabled").exists());

    set(cx, "base.jar", false);
    assert!(asked(view, cx) && folder.join("base.jar").exists());
    click(view, "status-warning-confirm", cx);
    let off = [
        "addon.jar.disabled",
        "base.jar.disabled",
        "extra.jar.disabled",
    ];
    assert_eq!(files(&folder)[..3], off);
    // All of them come back at once.
    click(view, "mods-undo", cx);
    assert_eq!(files(&folder)[..3], ["addon.jar", "base.jar", "extra.jar"]);

    // Only that one, when the player says so.
    set(cx, "base.jar", false);
    click(view, "question-disable", cx);
    click(view, "status-warning-confirm", cx);
    assert_eq!(
        files(&folder)[..3],
        ["addon.jar", "base.jar.disabled", "extra.jar"]
    );
    // Turning on asks nothing.
    set(cx, "base.jar.disabled", true);
    assert!(!asked(view, cx) && folder.join("base.jar").exists());

    select_and_delete(view, &["base.jar"], cx);
    click(view, "status-warning-confirm", cx);
    assert_eq!(
        files(&folder),
        [
            "addon.jar.disabled",
            "extra.jar.disabled",
            "other.jar.disabled"
        ]
    );
}

/// With Minecraft open there is one question, not two.
#[gpui::test]
fn an_open_minecraft_and_the_dependencies_are_told_together(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (view, game, folder) = open(
        cx,
        root.path(),
        &[("base", LIBRARY), ("addon", r#","depends":{"base":"*"}"#)],
    );
    game.mark_running("test");
    select_and_delete(view, &["addon.jar"], cx);
    draw(view, cx);
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    assert!(visual.debug_bounds("status-warning-hide").is_some());
    click(view, "question-unused-0", cx);
    click(view, "status-warning-confirm", cx);
    assert!(files(&folder).is_empty());
    assert!(!asked(view, cx) && !cx.has_pending_prompt());
}

#[gpui::test]
fn the_question_fits_a_small_window_and_the_keyboard_can_leave_it(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let ids: Vec<_> = (0..30).map(|index| format!("addon-{index:02}")).collect();
    let mut mods = vec![("base", "")];
    mods.extend(
        ids.iter()
            .map(|id| (id.as_str(), r#","depends":{"base":"*"}"#)),
    );
    let (view, _game, folder) = open(cx, root.path(), &mods);
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    visual.simulate_resize(gpui::size(px(480.), px(300.)));
    cx.update_window(view.into(), |_, window, _| window.activate_window())
        .unwrap();
    select_and_delete(view, &["base.jar"], cx);
    draw(view, cx);
    let dialog = visual.debug_bounds("status-warning").unwrap();
    let confirm = visual.debug_bounds("status-warning-confirm").unwrap();
    let toggle = visual.debug_bounds("question-disable").unwrap();
    assert!(
        dialog.top() >= px(0.) && dialog.bottom() <= px(300.),
        "{dialog:?}"
    );
    assert!(
        confirm.bottom() <= dialog.bottom(),
        "{confirm:?} in {dialog:?}"
    );
    assert!(toggle.bottom() <= confirm.top(), "the choice is in sight");
    // Space does not reach the list behind.
    cx.simulate_keystrokes(view.into(), "space");
    assert!(asked(view, cx));
    cx.simulate_keystrokes(view.into(), "escape");
    assert!(!asked(view, cx));
    assert_eq!(files(&folder).len(), 31);
    view.update(cx, |this, window, _| {
        assert!(this.rows_focus.is_focused(window))
    })
    .unwrap();
}

/// A search may hide the mods that the dialog names.
#[gpui::test]
fn the_question_shows_names_and_logos_of_mods_out_of_the_list(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let icon = r#","icon":"icon.png""#;
    let addon = format!(r#"{icon},"depends":{{"base":"*"}}"#);
    let far = format!(r#"{icon},"depends":{{"addon":"*"}}"#);
    let mods = [("base", icon), ("addon", &addon), ("far", &far)];
    let (view, _game, _folder) = open(cx, root.path(), &mods);
    view.update(cx, |this, _, cx| {
        let input = this.search.input.clone();
        input.update(cx, |input, cx| input.set_value("base", cx));
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert_eq!(this.rows.len(), 1);
        this.release_thumbnails(cx);
        this.toggle_file("base.jar".into(), false, cx);
    })
    .unwrap();
    cx.run_until_parked();
    draw(view, cx);
    view.read_with(cx, |this, _| {
        let question = this.question.as_ref().unwrap();
        assert_eq!(question.entries.len(), 3);
        for entry in &question.entries {
            assert!(this.cached_icon(entry).is_some(), "{}", entry.file_name);
        }
    })
    .unwrap();
}
