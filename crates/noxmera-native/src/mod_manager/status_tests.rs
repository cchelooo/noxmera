use super::*;

#[gpui::test]
fn warning_cancel_and_confirm_preserve_files_and_persist_only_the_warning_choice(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    std::fs::write(folder.join("example.jar"), b"fixture").unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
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
        let change = status::LiveChange::Status {
            names: vec!["example.jar".into()],
            enabled: false,
        };
        let mut question = question::Question::new(change, true, true, Default::default(), cx);
        question.hide = false;
        this.question = Some(question);
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    // Check the box, then cancel: neither files nor preferences may change.
    let click = |visual: &mut gpui::VisualTestContext,
                 cx: &mut gpui::TestAppContext,
                 label: &'static str| {
        let bounds = visual.debug_bounds(label).unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        cx.run_until_parked();
    };
    click(&mut visual, cx, "status-warning-hide");
    click(&mut visual, cx, "status-warning-cancel");
    assert!(folder.join("example.jar").exists());
    assert!(
        noxmera_core::launcher_settings::LauncherSettings::load(root.path())
            .unwrap()
            .warn_live_file_changes
    );
    view.update(cx, |this, _, cx| {
        let change = status::LiveChange::Status {
            names: vec!["example.jar".into()],
            enabled: false,
        };
        let mut question = question::Question::new(change, true, true, Default::default(), cx);
        question.hide = true;
        this.question = Some(question);
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    click(&mut visual, cx, "status-warning-confirm");
    assert!(folder.join("example.jar.disabled").exists());
    assert!(
        !noxmera_core::launcher_settings::LauncherSettings::load(root.path())
            .unwrap()
            .warn_live_file_changes
    );
    cx.read(|cx| {
        assert!(
            !cx.global::<crate::settings::Preferences>()
                .0
                .warn_live_file_changes
        )
    });
}

#[gpui::test]
fn status_filter_keeps_unloaded_metadata_matches_and_fills_the_visible_page(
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
    for index in 0..105 {
        let mut jar = zip::ZipWriter::new(
            std::fs::File::create(folder.join(format!("mod-{index:03}.jar.disabled"))).unwrap(),
        );
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let authors = if index == 104 {
            vec!["disabled author"]
        } else {
            vec![]
        };
        jar.write_all(serde_json::json!({"id":format!("mod{index}"),"name":format!("Mod {index}"),"version":"1","authors":authors}).to_string().as_bytes()).unwrap();
        jar.finish().unwrap();
    }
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
    view.update(cx, |this, _, cx| {
        this.search
            .input
            .update(cx, |input, cx| input.set_value("disabled", cx))
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        // Every match is read so the list can be ordered by any column.
        assert_eq!(this.rows.len(), 105);
        assert_eq!(this.total, 105);
        this.select_all(&SelectAll, window, cx);
        this.toggle(true, cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.total, 1);
        assert_eq!(this.rows.len(), 1);
        assert_eq!(this.rows[0].entry.file_name, "mod-104.jar");
        assert_eq!(this.rows[0].entry.authors, "disabled author");
        assert_eq!(&*this.search.names, &["mod-104.jar"]);
        assert_eq!(
            this.selected,
            ["mod-104.jar".to_owned()].into_iter().collect()
        );
        assert!(!this.busy);
    })
    .unwrap();
    assert!(folder.join("mod-000.jar").is_file());
    assert!(folder.join("mod-104.jar").is_file());
    // A failed rename must leave the cached state, selection and both files intact.
    std::fs::write(folder.join("mod-104.jar.disabled"), b"collision").unwrap();
    view.update(cx, |this, _, cx| {
        this.toggle_file("mod-104.jar".into(), false, cx)
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.rows[0].entry.enabled);
        assert_eq!(this.rows[0].entry.file_name, "mod-104.jar");
        assert_eq!(
            this.selected,
            ["mod-104.jar".to_owned()].into_iter().collect()
        );
        assert!(this.message.as_ref().unwrap().contains("sobrescrib"));
    })
    .unwrap();
    assert_eq!(
        std::fs::read(folder.join("mod-104.jar.disabled")).unwrap(),
        b"collision"
    );
}

#[gpui::test]
fn status_keeps_rows_icons_selection_and_scrolled_position(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    for index in 0..120 {
        std::fs::write(folder.join(format!("mod-{index:03}.jar")), b"mod").unwrap();
    }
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
    view.update(cx, |this, _, cx| {
        this.scroll.scroll_to_item(80, gpui::ScrollStrategy::Top);
        cx.notify();
    })
    .unwrap();
    for _ in 0..3 {
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
    }
    let icon = Arc::new(RenderImage::new([image::Frame::new(
        image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 100, 0, 255])),
    )]));
    let (scroll, position, count) = view
        .update(cx, |this, _, cx| {
            this.rows[80].image = Some(icon.clone());
            this.rows[81].image = Some(icon.clone());
            this.selected.insert("mod-080.jar".into());
            this.anchor = Some(80);
            this.detail_file = Some("mod-080.jar".into());
            this.detail_icon = Some(icon.clone());
            let snapshot = (
                this.scroll.clone(),
                this.scroll.0.borrow().base_handle.offset(),
                this.rows.len(),
            );
            this.toggle_file("mod-080.jar".into(), false, cx);
            assert_eq!(
                this.rows.len(),
                snapshot.2,
                "do not empty the table while renaming"
            );
            snapshot
        })
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.rows.len(), count);
        assert_eq!(this.total, 120);
        assert!(!this.busy);
        assert!(std::rc::Rc::ptr_eq(&this.scroll.0, &scroll.0));
        assert_eq!(this.scroll.0.borrow().base_handle.offset(), position);
        assert!(position.y < px(0.));
        assert_eq!(this.rows[80].entry.file_name, "mod-080.jar.disabled");
        assert!(!this.rows[80].entry.enabled);
        assert!(Arc::ptr_eq(this.rows[80].image.as_ref().unwrap(), &icon));
        assert!(Arc::ptr_eq(this.rows[81].image.as_ref().unwrap(), &icon));
        assert!(Arc::ptr_eq(this.detail_icon.as_ref().unwrap(), &icon));
        assert_eq!(this.detail_file.as_deref(), Some("mod-080.jar.disabled"));
        assert_eq!(this.anchor, Some(80));
        assert_eq!(
            this.selected,
            ["mod-080.jar.disabled".to_owned()].into_iter().collect()
        );
        assert_eq!(this.search.names[80], "mod-080.jar.disabled");
    })
    .unwrap();
    assert!(folder.join("mod-080.jar.disabled").is_file());
    // Filename-sensitive results update locally when the suffix disappears.
    view.update(cx, |this, _, cx| {
        this.search
            .input
            .update(cx, |input, cx| input.set_value("disabled", cx))
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert_eq!(this.total, 1);
        this.toggle_file("mod-080.jar.disabled".into(), true, cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.total, 0);
        assert!(this.rows.is_empty());
        assert!(this.search.names.is_empty());
    })
    .unwrap();
    assert!(folder.join("mod-080.jar").is_file());
}

#[gpui::test]
fn status_heading_and_checkbox_align_without_a_hover_tile(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    std::fs::write(store.folder(false).unwrap().join("mod.jar"), b"mod").unwrap();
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
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    for language in [
        crate::theme::Language::English,
        crate::theme::Language::Spanish,
    ] {
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
        for (width, height) in [(960., 640.), (520., 420.)] {
            visual.simulate_resize(gpui::size(px(width), px(height)));
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let heading = visual.debug_bounds("mods-status-heading").unwrap();
            let status = visual.debug_bounds("mod-status-0").unwrap();
            let mark = visual.debug_bounds("mod-status-mark-0").unwrap();
            let row = visual.debug_bounds("mod-row-0").unwrap();
            let name = visual.debug_bounds("mod-name-0").unwrap();
            assert_eq!(heading.center().x, mark.center().x);
            assert_eq!(name.center().y, mark.center().y);
            assert!(mark.top() >= row.top() && mark.bottom() <= row.bottom());
            assert_eq!(status.center(), mark.center());
            visual.simulate_mouse_move(status.center(), None, Default::default());
            cx.update_window(view.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                let p = theme::palette(cx);
                let scale = window.scale_factor();
                assert!(
                    !window.painted_quads().iter().any(|quad| {
                        (quad.bounds.size.width.0 - f32::from(status.size.width) * scale).abs()
                            < 0.01
                            && (quad.bounds.size.height.0 - f32::from(status.size.height) * scale)
                                .abs()
                                < 0.01
                            && [p.hover, p.elevated, p.selection]
                                .iter()
                                .any(|color| quad.background == gpui::solid_background(rgb(*color)))
                    }),
                    "the inline checkbox must not paint a rectangular button hover"
                );
            })
            .unwrap();
            visual.simulate_click(status.center(), Default::default());
            cx.run_until_parked();
            view.read_with(cx, |this, _| assert!(this.message.is_none()))
                .unwrap();
            cx.update_window(view.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                let scale = window.scale_factor();
                assert!(
                    !window.painted_quads().iter().any(|quad| {
                        (quad.bounds.size.width.0 - f32::from(status.size.width) * scale).abs()
                            < 0.01
                            && (quad.bounds.size.height.0 - f32::from(status.size.height) * scale)
                                .abs()
                                < 0.01
                            && (quad.border_widths.top.0 > 0.
                                || quad.border_widths.right.0 > 0.
                                || quad.border_widths.bottom.0 > 0.
                                || quad.border_widths.left.0 > 0.)
                    }),
                    "clicking Status must not draw an outer focus rectangle"
                );
            })
            .unwrap();
        }
    }
}

#[gpui::test]
fn mod_list_is_one_tab_stop_moved_with_arrows_and_space_toggles(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    for name in ["a.jar", "b.jar", "c.jar"] {
        std::fs::write(folder.join(name), b"fixture").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(
            noxmera_core::launcher_settings::LauncherSettings {
                warn_live_file_changes: false,
                ..Default::default()
            },
        ));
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
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    view.update(cx, |this, window, cx| window.focus(&this.rows_focus, cx))
        .unwrap();
    cx.simulate_keystrokes(view.into(), "down j");
    view.read_with(cx, |this, _| {
        assert_eq!(this.cursor, Some(1));
        assert_eq!(this.selected.len(), 1);
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "shift-down");
    view.read_with(cx, |this, _| {
        assert_eq!(this.selected.len(), 2, "Shift extends")
    })
    .unwrap();
    // Space switches the cursor's mod off.
    cx.simulate_keystrokes(view.into(), "space");
    cx.run_until_parked();
    let disabled: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".disabled"))
        .collect();
    assert_eq!(disabled.len(), 1);
    // Tab leaves the list in one step.
    cx.update_window(view.into(), |_, window, cx| window.focus_next(cx))
        .unwrap();
    view.update(cx, |this, window, _| {
        assert!(!this.rows_focus.is_focused(window))
    })
    .unwrap();
}

pub(super) fn open_manager(
    cx: &mut gpui::TestAppContext,
    root: &std::path::Path,
    kind: ContentKind,
    files: &[&str],
) -> (WindowHandle<ModManager>, GameLauncher, std::path::PathBuf) {
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root));
    if instances.load("test").is_err() {
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
    }
    let folder = ModStore::for_content(instances.clone(), "test".into(), kind)
        .folder(false)
        .unwrap();
    for file in files {
        std::fs::write(folder.join(file), b"fixture").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        cx.set_global(crate::settings::Preferences(Default::default()));
    });
    let game = GameLauncher::default();
    let launcher = game.clone();
    let view = cx.open_window(gpui::size(px(960.), px(640.)), move |_, cx| {
        ModManager::for_content(
            instances,
            "test".into(),
            launcher,
            NetworkRuntime::new().unwrap(),
            kind,
            cx,
        )
    });
    cx.run_until_parked();
    (view, game, folder)
}

#[gpui::test]
fn running_game_changes_packs_directly_and_asks_once_before_changing_mods(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let running = |game: &GameLauncher| {
        matches!(
            game.state("test"),
            Some(noxmera_core::game::GameState::Running { .. })
        )
    };
    // Shader packs, resource packs and data packs reload in game: no warning.
    let (view, game, folder) = open_manager(cx, root.path(), ContentKind::Shader, &["a.zip"]);
    game.mark_running("test");
    view.update(cx, |this, _, cx| {
        assert!(this.can_change_files(), "Add/Delete stay enabled");
        this.set_enabled_files(vec!["a.zip".into()], false, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(folder.join("a.zip.disabled").is_file());
    view.read_with(cx, |this, _| assert!(this.question.is_none()))
        .unwrap();
    assert!(running(&game), "the change must keep the running game");
    cx.update_window(view.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // Mods ask first; one confirmation covers a deletion too.
    let (view, game, folder) = open_manager(cx, root.path(), ContentKind::Mod, &["m.jar"]);
    game.mark_running("test");
    view.update(cx, |this, _, cx| {
        this.set_enabled_files(vec!["m.jar".into()], false, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        folder.join("m.jar").is_file(),
        "nothing changes before confirming"
    );
    view.update(cx, |this, _, cx| {
        assert!(this.question.is_some());
        this.confirm_question(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(folder.join("m.jar.disabled").is_file());
    view.update(cx, |this, window, cx| {
        this.selected = ["m.jar.disabled".to_owned()].into_iter().collect();
        this.delete(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert!(matches!(
            this.question.as_ref().map(|warning| &warning.change),
            Some(status::LiveChange::Remove { .. })
        ));
        this.confirm_question(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!folder.join("m.jar.disabled").exists());
    assert!(running(&game));
    cx.update_window(view.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn refresh_keeps_rows_and_selection_on_screen_until_the_new_read_arrives(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let (view, _game, folder) = open_manager(
        cx,
        root.path(),
        ContentKind::ResourcePack,
        &["a.zip", "b.zip"],
    );
    std::fs::write(folder.join("c.zip"), b"fixture").unwrap();
    view.update(cx, |this, _, cx| {
        this.selected = ["a.zip".to_owned()].into_iter().collect();
        this.refresh_current(cx);
        // Nothing is cleared or disabled while the folder is read again.
        assert_eq!(this.rows.len(), 2);
        assert!(!this.busy && this.loading && !this.slow_loading);
        assert!(this.selected.contains("a.zip"));
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.rows.len(), 3);
        assert_eq!(this.total, 3);
        assert!(!this.loading);
        assert_eq!(this.selected.len(), 1);
        assert!(this.selected.contains("a.zip"));
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
}

/// The button that a download from the catalog leaves in the list.
#[gpui::test]
fn undo_after_a_download_brings_back_what_it_replaced(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    let change = instances
        .directory("test")
        .unwrap()
        .join(".noxmera-optimization/3");
    std::fs::create_dir_all(change.join("files")).unwrap();
    std::fs::write(change.join("files/old.jar"), b"old").unwrap();
    std::fs::write(
        change.join("change.json"),
        br#"{"schema":1,"added":[],"replaced":["old.jar"],"disabled":[]}"#,
    )
    .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
    });
    let game = GameLauncher::default();
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        ModManager::new(
            instances,
            "test".into(),
            game.clone(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        this.undo = Some(3);
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let button = visual.debug_bounds("mods-undo").unwrap();
    visual.simulate_click(button.center(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(std::fs::read(folder.join("old.jar")).unwrap(), b"old");
    assert!(!change.exists());
    view.update(cx, |this, _, _| {
        assert!(this.undo.is_none(), "it can be undone once");
        assert_eq!(this.rows.len(), 1);
    })
    .unwrap();
}
