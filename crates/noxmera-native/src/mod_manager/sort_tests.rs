use super::*;
use noxmera_core::launcher_settings::{ContentColumn, LauncherSettings};

fn names(this: &ModManager) -> Vec<String> {
    this.rows.iter().map(|row| row.entry.name.clone()).collect()
}

#[gpui::test]
fn column_titles_sort_reverse_follow_the_keyboard_and_are_remembered(
    cx: &mut gpui::TestAppContext,
) {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    // File names in another order than the titles, to sort by what is shown.
    let now = std::time::SystemTime::now();
    for (file, name, version, author, age) in [
        ("a-cobble.jar", "Trade Cycling", "1.21.1-1.0.25", "Max", 3),
        ("b-zoom.jar.disabled", "Apple Skin", "3.0", "", 1),
        ("c-iris.jar", "Zoomify", "1.9.0", "Bob", 2),
    ] {
        let path = folder.join(file);
        let mut jar = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let mut json = serde_json::json!({"id": file, "name": name, "version": version});
        if !author.is_empty() {
            json["authors"] = serde_json::json!([author]);
        }
        jar.write_all(json.to_string().as_bytes()).unwrap();
        jar.finish().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(now - std::time::Duration::from_secs(age * 3600))
            .unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        ModManager::new(
            instances.clone(),
            "test".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    cx.run_until_parked();
    // A→Z by the shown name by default, not by file name.
    view.update(cx, |this, _, cx| {
        assert_eq!(names(this), ["Apple Skin", "Trade Cycling", "Zoomify"]);
        assert_eq!(this.order, Default::default());
        this.select(2, gpui::Modifiers::default(), cx);
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let click = |visual: &mut gpui::VisualTestContext, selector: &'static str| {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let title = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(title.center(), Default::default());
        visual.run_until_parked();
    };
    let expect = |cx: &mut gpui::TestAppContext, expected: [&str; 3]| {
        view.read_with(cx, |this, _| {
            assert_eq!(names(this), expected);
            // The selection follows its file.
            assert_eq!(
                this.selected.iter().collect::<Vec<_>>(),
                ["c-iris.jar"],
                "selection"
            );
            assert_eq!(
                this.search.names.as_slice(),
                this.rows
                    .iter()
                    .map(|row| row.entry.file_name.clone())
                    .collect::<Vec<_>>()
                    .as_slice()
            );
        })
        .unwrap();
    };
    click(&mut visual, "mods-sort-version");
    expect(cx, ["Zoomify", "Trade Cycling", "Apple Skin"]);
    click(&mut visual, "mods-sort-version");
    expect(cx, ["Apple Skin", "Trade Cycling", "Zoomify"]);
    // Dates start with the newest; a second click shows the oldest first.
    click(&mut visual, "mods-sort-date");
    expect(cx, ["Apple Skin", "Zoomify", "Trade Cycling"]);
    click(&mut visual, "mods-sort-date");
    expect(cx, ["Trade Cycling", "Zoomify", "Apple Skin"]);
    // Files without an author stay last.
    click(&mut visual, "mods-sort-author");
    expect(cx, ["Zoomify", "Trade Cycling", "Apple Skin"]);
    click(&mut visual, "mods-status-heading");
    expect(cx, ["Trade Cycling", "Zoomify", "Apple Skin"]);
    view.read_with(cx, |this, _| {
        assert_eq!(this.order.column, ContentColumn::Status);
        assert_eq!(this.cursor, Some(1), "the keyboard row follows its file");
    })
    .unwrap();
    // The marked title shows the direction; the icon column does not sort.
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let status = visual.debug_bounds("mods-status-heading").unwrap();
    let mark = visual.debug_bounds("mod-status-mark-0").unwrap();
    assert_eq!(status.center().x, mark.center().x);
    // Beside the title, inside its cell and on its line (like Prism).
    let arrow = visual.debug_bounds("mods-sort-arrow").unwrap();
    assert!(arrow.right() <= status.right() && arrow.left() >= status.left());
    assert!((arrow.center().y - status.center().y).abs() < px(2.));

    // Keyboard: the header is one tab stop; arrows mark a title, Enter sorts.
    view.update(cx, |this, window, cx| this.header_focus.focus(window, cx))
        .unwrap();
    visual.simulate_keystrokes("right enter");
    visual.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.order.column, ContentColumn::Name);
        assert!(!this.order.descending);
    })
    .unwrap();
    visual.simulate_keystrokes("space");
    visual.run_until_parked();
    expect(cx, ["Zoomify", "Trade Cycling", "Apple Skin"]);
    visual.simulate_keystrokes("end left enter");
    visual.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.order.column, ContentColumn::Date);
        assert!(this.order.descending);
    })
    .unwrap();

    // The search stays and its results follow the order.
    view.update(cx, |this, _, cx| {
        this.search
            .input
            .update(cx, |input, cx| input.set_value("y", cx));
    })
    .unwrap();
    visual.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(names(this), ["Zoomify", "Trade Cycling"]);
    })
    .unwrap();
    click(&mut visual, "mods-sort-name");
    view.read_with(cx, |this, cx| {
        assert_eq!(names(this), ["Trade Cycling", "Zoomify"]);
        assert_eq!(this.search.input.read(cx).value(), "y");
        assert_eq!(this.total, 2);
    })
    .unwrap();

    // Saved for the next start, and shared with the lists opened later.
    let saved = LauncherSettings::load(root.path()).unwrap().content_order;
    assert_eq!(saved.column, ContentColumn::Name);
    assert!(!saved.descending);
    cx.update(|cx| {
        assert_eq!(
            cx.global::<crate::settings::Preferences>().0.content_order,
            saved
        )
    });
    click(&mut visual, "mods-sort-name");
    let packs = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        ModManager::new(
            instances,
            "test".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    cx.run_until_parked();
    packs
        .read_with(cx, |this, _| {
            assert!(this.order.descending);
            assert_eq!(names(this), ["Zoomify", "Trade Cycling", "Apple Skin"]);
        })
        .unwrap();
    assert!(
        LauncherSettings::load(root.path())
            .unwrap()
            .content_order
            .descending
    );
}

#[gpui::test]
fn column_titles_are_translated_and_name_their_order(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    std::fs::write(store.folder(false).unwrap().join("example.jar"), b"fixture").unwrap();
    cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        ModManager::new(
            instances,
            "test".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    cx.run_until_parked();
    for (language, titles, state) in [
        (
            crate::theme::Language::English,
            ["STATUS", "NAME", "VERSION", "DATE", "AUTHOR"],
            "Sorted ascending",
        ),
        (
            crate::theme::Language::Spanish,
            ["ESTADO", "NOMBRE", "VERSIÓN", "FECHA", "AUTOR"],
            "Orden ascendente",
        ),
    ] {
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.update(|cx| {
            for (spanish, shown) in ["ESTADO", "NOMBRE", "VERSIÓN", "FECHA", "AUTOR"]
                .into_iter()
                .zip(titles)
            {
                assert_eq!(crate::i18n::text(cx, spanish), shown);
            }
            assert_eq!(
                crate::i18n::localized_format!(cx, "Sorted ascending", "Orden ascendente"),
                state
            );
        });
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        for selector in [
            "mods-status-heading",
            "mods-sort-name",
            "mods-sort-version",
            "mods-sort-date",
            "mods-sort-author",
        ] {
            assert!(visual.debug_bounds(selector).is_some(), "{selector}");
        }
    }
}
