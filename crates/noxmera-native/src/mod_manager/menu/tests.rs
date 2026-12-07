use super::*;

#[test]
fn homepages_only_allow_browser_web_links() {
    assert_eq!(
        homepage(Some("https://example.org/mod")),
        Some("https://example.org/mod".into())
    );
    for value in [
        None,
        Some("file:///C:/secret"),
        Some("javascript:alert(1)"),
        Some("https://user:pass@example.org"),
        Some("https://example.org/\nmod"),
    ] {
        assert!(homepage(value).is_none());
    }
}

#[gpui::test]
fn right_click_preserves_selection_and_status_actions_apply_to_that_selection(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "1.21.1".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    for name in ["a.jar", "b.jar", "c.jar"] {
        std::fs::write(folder.join(name), b"unknown metadata").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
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
    view.update(cx, |this, _, cx| {
        this.select(0, gpui::Modifiers::default(), cx);
        this.select(
            1,
            gpui::Modifiers {
                control: true,
                ..Default::default()
            },
            cx,
        );
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let row = visual.debug_bounds("mod-row-1").unwrap();
    visual.simulate_mouse_down(row.center(), gpui::MouseButton::Right, Default::default());
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    view.read_with(cx, |this, _| {
        assert!(this.menu.is_some());
        assert_eq!(this.selected.len(), 2);
    })
    .unwrap();
    // As in Prism: the side panel's actions in its order, plus Copy/Paste.
    for id in [
        "list-menu-download",
        "list-menu-add",
        "list-menu-delete",
        "list-menu-enable",
        "list-menu-disable",
        "list-menu-export",
        "list-menu-copy",
        "list-menu-paste",
        "list-menu-homepage",
        "list-menu-export-list",
        "list-menu-open-folder",
        "list-menu-configs",
    ] {
        assert!(visual.debug_bounds(id).is_some(), "{id}");
    }
    let disable = visual.debug_bounds("list-menu-disable").unwrap();
    visual.simulate_click(disable.center(), Default::default());
    cx.run_until_parked();
    assert!(folder.join("a.jar.disabled").exists());
    assert!(folder.join("b.jar.disabled").exists());
    assert!(folder.join("c.jar").exists());
    // Opened at the right edge of a row, it still fits in the window.
    let bottom = visual.debug_bounds("mod-row-2").unwrap().center().y;
    view.update(cx, |this, window, cx| {
        assert!(this.menu.is_none());
        this.open_menu(2, gpui::point(px(940.), bottom), window, cx);
        assert_eq!(this.selected, BTreeSet::from(["c.jar".to_owned()]));
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let menu = visual.debug_bounds("list-context-menu").unwrap();
    assert!(menu.right() <= px(960.));
    assert!(menu.bottom() <= px(640.));
    cx.simulate_keystrokes(view.into(), "escape");
    view.read_with(cx, |this, _| assert!(this.menu.is_none()))
        .unwrap();
}

#[gpui::test]
fn the_menu_follows_its_row_while_scrolling_and_closes_when_the_row_leaves(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "1.21.1".into()))
        .unwrap();
    let folder = ModStore::new(instances.clone(), "test".into())
        .folder(false)
        .unwrap();
    for index in 0..60 {
        std::fs::write(folder.join(format!("mod-{index:02}.jar")), b"unknown").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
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
    let draw = |cx: &mut gpui::TestAppContext| {
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    };
    draw(cx);
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let row = visual.debug_bounds("mod-row-2").unwrap();
    visual.simulate_mouse_down(row.center(), gpui::MouseButton::Right, Default::default());
    draw(cx);
    let opened = visual.debug_bounds("list-context-menu").unwrap().top();
    // Scrolling 40 px moves the menu up with its row.
    view.update(cx, |this, _, _| {
        this.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.), px(-40.)));
    })
    .unwrap();
    draw(cx);
    let moved = visual.debug_bounds("list-context-menu").unwrap().top();
    assert!(
        (opened - moved - px(40.)).abs() < px(1.),
        "{opened:?} -> {moved:?}"
    );
    view.read_with(cx, |this, _| assert!(this.menu.is_some()))
        .unwrap();
    // Far enough that the row is above the list: the menu closes.
    view.update(cx, |this, _, _| {
        this.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.), px(-1200.)));
    })
    .unwrap();
    draw(cx);
    draw(cx);
    view.read_with(cx, |this, _| assert!(this.menu.is_none()))
        .unwrap();
    assert!(visual.debug_bounds("list-context-menu").is_none());
}
