use super::*;

#[test]
#[ignore = "Reads explicitly supplied JAR fixtures copied from Craftoria"]
fn real_craftoria_icon_metadata_and_decoding() {
    let source = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_MOD_ICON_JARS").expect("Explicit fixture directory required"),
    );
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new(
            "icons".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    let store = ModStore::new(instances, "icons".into());
    let folder = store.folder(false).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.path().extension().is_some_and(|e| e == "jar") {
            std::fs::copy(entry.path(), folder.join(entry.file_name())).unwrap();
        }
    }
    let rows = store.list_page(0).unwrap();
    for name in ["Ace's Spell Utils", "Advanced Peripherals"] {
        let entry = rows
            .entries
            .iter()
            .find(|row| row.name == name)
            .expect("Expected real mod");
        assert_eq!(entry.icon_path.as_deref(), Some("pack.png"), "{name}");
        let image = images::decode_icon(store.icon(entry).unwrap().unwrap(), 32).expect(name);
        assert!(image.width() <= 32 && image.height() <= 32);
    }
    for name in [
        "Accelerated Decay",
        "Actually Additions",
        "AEInfinityBooster",
    ] {
        assert!(
            rows.entries
                .iter()
                .find(|row| row.name == name)
                .unwrap()
                .icon_path
                .is_none(),
            "{name} has no declared/root logo"
        );
    }
}

#[gpui::test]
fn icons_survive_scroll_pages_and_brief_inactivity_then_reload_after_grace(
    cx: &mut gpui::TestAppContext,
) {
    use std::io::Write;
    use std::time::Duration;
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new(
            "icons".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    let store = ModStore::new(instances.clone(), "icons".into());
    let folder = store.folder(false).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(32, 32, image::Rgba([10, 20, 30, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    for i in 0..120 {
        let mut jar = zip::ZipWriter::new(
            std::fs::File::create(folder.join(format!("icon-{i:03}.jar"))).unwrap(),
        );
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(serde_json::json!({"id":format!("icon_{i}"),"name":format!("Icon {i}"),"version":"1","icon":"icon.png"}).to_string().as_bytes()).unwrap();
        jar.start_file("icon.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(png.get_ref()).unwrap();
        jar.finish().unwrap();
    }
    cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        ModManager::new(
            instances,
            "icons".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        this.window_active = true;
        this.update_image_activity(cx);
        this.load_page(store.list_page(100).unwrap(), cx);
        for range in [0..12, 80..94, 108..120, 0..12] {
            this.ensure_range(range, cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
    let first = view
        .read_with(cx, |this, _| {
            assert_eq!(this.rows.len(), 120);
            assert!(this.rows.iter().all(|row| row.image.is_some()));
            this.rows[0].image.clone().unwrap()
        })
        .unwrap();
    view.update(cx, |this, _, cx| {
        this.ensure_range(108..120, cx);
        assert!(Arc::ptr_eq(this.rows[0].image.as_ref().unwrap(), &first));
        this.ensure_range(0..12, cx);
        this.visible(false, cx);
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(20));
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert!(Arc::ptr_eq(this.rows[0].image.as_ref().unwrap(), &first));
        this.visible(true, cx);
        this.refresh_current(cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert!(Arc::ptr_eq(this.rows[0].image.as_ref().unwrap(), &first));
        this.window_active = false;
        this.update_image_activity(cx);
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert!(this.images_suspended && this.icon_cache.is_empty());
        assert!(this.rows.iter().all(|row| row.image.is_none()));
        this.window_active = true;
        this.update_image_activity(cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.rows.iter().all(|row| row.image.is_some()))
    })
    .unwrap();
}

#[gpui::test]
fn status_click_toggles_only_its_file_and_respects_modification_guards(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
    for kind in [
        ContentKind::Mod,
        ContentKind::ResourcePack,
        ContentKind::Shader,
        ContentKind::DataPack,
    ] {
        let store = ModStore::for_content(instances.clone(), "test".into(), kind);
        let folder = store.folder(false).unwrap();
        let extension = if kind == ContentKind::Mod {
            "jar"
        } else {
            "zip"
        };
        let first = format!("a.{extension}");
        let other = format!("b.{extension}");
        std::fs::write(folder.join(&first), b"first").unwrap();
        std::fs::write(folder.join(&other), b"other").unwrap();
        let game = GameLauncher::default();
        let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
            ModManager::for_content(
                instances.clone(),
                "test".into(),
                game.clone(),
                NetworkRuntime::new().unwrap(),
                kind,
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.selected = [first.clone(), other.clone()].into_iter().collect();
            cx.notify();
        })
        .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let status = visual.debug_bounds("mod-status-0").unwrap();
        visual.simulate_click(status.center(), Default::default());
        cx.run_until_parked();
        assert!(!folder.join(&first).exists());
        assert_eq!(
            std::fs::read(folder.join(format!("{first}.disabled"))).unwrap(),
            b"first"
        );
        assert_eq!(std::fs::read(folder.join(&other)).unwrap(), b"other");
        // Keep selection, updating its filename without selecting only this row.
        view.read_with(cx, |this, _| {
            assert!(
                this.message.is_none(),
                "a successful status toggle needs no message"
            );
            assert_eq!(
                this.selected,
                [format!("{first}.disabled"), other.clone()]
                    .into_iter()
                    .collect()
            )
        })
        .unwrap();
        view.update(cx, |this, _, cx| {
            let row = this.rows.iter().position(|row| !row.entry.enabled).unwrap();
            // The row can reorder when its filename gains .disabled.
            this.scroll.scroll_to_item(row, gpui::ScrollStrategy::Top);
            cx.notify();
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let row = view
            .read_with(cx, |this, _| {
                this.rows.iter().position(|row| !row.entry.enabled).unwrap()
            })
            .unwrap();
        let status = visual
            .debug_bounds(["mod-status-0", "mod-status-1"][row])
            .unwrap();
        visual.simulate_click(status.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(std::fs::read(folder.join(&first)).unwrap(), b"first");
        assert!(!folder.join(format!("{first}.disabled")).exists());
        for busy in [true, false] {
            let guard = if busy {
                None
            } else {
                Some(game.reserve_modification("test").unwrap())
            };
            view.update(cx, |this, _, cx| {
                this.busy = busy;
                cx.notify();
            })
            .unwrap();
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let status = visual.debug_bounds("mod-status-0").unwrap();
            visual.simulate_click(status.center(), Default::default());
            cx.run_until_parked();
            assert!(folder.join(&first).is_file());
            assert!(folder.join(&other).is_file());
            drop(guard);
        }
        cx.update_window(view.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
}

fn shortcut(cx: &mut gpui::TestAppContext, view: WindowHandle<ModManager>, key: &str) {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.simulate_keystrokes(view.into(), &format!("{modifier}-{key}"));
}
#[gpui::test]
fn detail_panel_sits_above_search_and_releases_its_single_icon_when_selection_changes(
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
    for i in 0..101 {
        std::fs::write(folder.join(format!("item-{i:03}.jar")), b"invalid metadata").unwrap();
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        128,
        128,
        image::Rgba([30, 90, 20, 255]),
    ))
    .write_to(&mut png, image::ImageFormat::Png)
    .unwrap();
    let mut jar = zip::ZipWriter::new(std::fs::File::create(folder.join("z-last.jar")).unwrap());
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    jar.write_all(serde_json::json!({"id":"last","name":"Friendly mod","version":"2","authors":["Friend"],"description":"A description that wraps. ".repeat(200),"icon":"icon.png"}).to_string().as_bytes()).unwrap();
    jar.start_file("icon.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    jar.write_all(png.get_ref()).unwrap();
    jar.finish().unwrap();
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
        // A→Z by the shown name: "Friendly mod" comes before "item-000".
        assert_eq!(this.rows.len(), 102);
        assert_eq!(this.rows[0].entry.file_name, "z-last.jar");
        this.select(0, gpui::Modifiers::default(), cx);
        this.update_detail(cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.detail_icon.is_some(), "selected icon did not load")
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    for (width, height) in [(960., 640.), (520., 420.)] {
        visual.simulate_resize(gpui::size(px(width), px(height)));
        for _ in 0..2 {
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            cx.run_until_parked();
        }
        let table = visual.debug_bounds("mods-table").unwrap();
        let detail = visual.debug_bounds("mods-details").unwrap();
        let search = visual.debug_bounds("mods-search").unwrap();
        assert_eq!(table.left(), search.left());
        assert_eq!(table.size.width, search.size.width);
        assert_eq!(detail.size.width, search.size.width);
        assert!(table.bottom() <= detail.top());
        assert!(detail.bottom() <= search.top());
        assert_eq!(detail.size.height, px(112.));
        assert_eq!(search.size.height, px(crate::ui::button::COMPACT_HEIGHT));
        if width > 620. {
            let count = visual.debug_bounds("mods-count").unwrap();
            let configs = visual.debug_bounds("mods-configs").unwrap();
            let actions = visual.debug_bounds("mods-actions").unwrap();
            assert_eq!(configs.size.height, px(crate::ui::input::FIELD_HEIGHT));
            assert_eq!(
                actions.size.width,
                px(crate::editor_columns::EditorColumns::default().actions)
            );
            assert!(count.top() >= configs.bottom());
            assert!(count.left() >= actions.left() && count.right() <= actions.right());
            assert!(count.left() >= search.right());
        }
    }
    view.update(cx, |this, window, cx| {
        this.load_icons(60..63, cx);
        assert!(
            this.detail_icon.is_some(),
            "scrolling does not evict the selected detail icon"
        );
        let size = this.detail_icon.as_ref().unwrap().size(0);
        assert!(size.width.0 <= 64 && size.height.0 <= 64);
        let cancel = this.detail_cancel.as_ref().unwrap().clone();
        this.select(1, gpui::Modifiers::default(), cx);
        this.update_detail(cx);
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(this.detail_icon.is_none());
        assert_eq!(this.detail_file.as_deref(), Some("item-000.jar"));
        this.select_all(&SelectAll, window, cx);
        this.update_detail(cx);
        assert!(this.detail_row().is_none());
        this.release_thumbnails(cx);
        assert!(
            this.detail_icon.is_none()
                && this.detail_file.is_none()
                && this.detail_cancel.is_none()
        );
    })
    .unwrap();
}
#[gpui::test]
fn editor_search_selects_all_pages_and_text_shortcuts_do_not_delete_files(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    for i in 0..205 {
        std::fs::write(
            folder.join(format!("item-{i:03}.jar")),
            b"invalid metadata is still searchable",
        )
        .unwrap();
    }
    std::fs::write(folder.join("keep.jar"), b"keep").unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        crate::ui::input::init(cx);
        crate::ui::list_search::init(cx);
    });
    let view = cx.open_window(gpui::size(px(800.), px(500.)), |_, cx| {
        ModManager::new(
            instances,
            "test".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        this.focus.focus(window, cx);
        this.search
            .input
            .update(cx, |input, cx| input.set_value("item", cx));
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    view.update(cx, |this, _, _| {
        assert_eq!(this.total, 205);
        // Every match is read so the list can be ordered by any column.
        assert_eq!(this.rows.len(), 205);
        assert!(!this.busy);
    })
    .unwrap();
    shortcut(cx, view, "a");
    view.update(cx, |this, _, _| assert_eq!(this.selected.len(), 205))
        .unwrap();
    cx.simulate_keystrokes(view.into(), "delete");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(store.list_page(0).unwrap().total, 206);
    shortcut(cx, view, "f");
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    shortcut(cx, view, "a");
    cx.simulate_keystrokes(view.into(), "delete");
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        assert_eq!(this.search.input.read(cx).value(), "");
        assert!(this.selected.is_empty());
        this.search
            .input
            .update(cx, |input, cx| input.set_value("item", cx));
        this.focus.focus(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    shortcut(cx, view, "a");
    cx.simulate_keystrokes(view.into(), "delete");
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert_eq!(store.list_page(0).unwrap().total, 1);
    assert!(folder.join("keep.jar").is_file());
    view.update(cx, |this, _, _| {
        assert_eq!(this.total, 0);
        assert!(this.selected.is_empty());
    })
    .unwrap();
}

#[gpui::test]
fn pack_search_replaces_queued_queries_and_bulk_toggle_covers_unloaded_results(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::for_content(instances.clone(), "test".into(), ContentKind::ResourcePack);
    let folder = store.folder(false).unwrap();
    for i in 0..105 {
        std::fs::write(folder.join(format!("pack-{i:03}.zip")), b"pack").unwrap();
    }
    cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
    let view = cx.open_window(gpui::size(px(700.), px(420.)), |_, cx| {
        ModManager::for_content(
            instances,
            "test".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            ContentKind::ResourcePack,
            cx,
        )
    });
    // Change the query while the initial scan is queued.
    view.update(cx, |this, _, cx| {
        this.search
            .input
            .update(cx, |input, cx| input.set_value("none", cx))
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        assert_eq!(this.total, 0);
        assert!(this.search.names.is_empty());
        this.search
            .input
            .update(cx, |input, cx| input.set_value("pack", cx));
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        assert_eq!(this.total, 105);
        assert_eq!(this.rows.len(), 105);
        this.select_all(&SelectAll, window, cx);
        this.toggle(false, cx);
        this.search
            .input
            .update(cx, |input, cx| input.set_value("disabled", cx));
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |this, _, _| {
        assert!(!this.busy);
        assert_eq!(this.search.query, "disabled");
        assert_eq!(this.total, 105);
        assert!(
            this.search
                .names
                .iter()
                .all(|name| name.ends_with(".disabled"))
        );
    })
    .unwrap();
    assert!(
        store
            .search_names("", &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .iter()
            .all(|name| name.ends_with(".disabled"))
    );
}

#[gpui::test]
fn a_search_fades_out_the_rows_it_leaves_and_brings_the_others_up(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    instances
        .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
        .unwrap();
    let store = ModStore::new(instances.clone(), "test".into());
    let folder = store.folder(false).unwrap();
    for name in ["aaa", "bbb", "sodium", "zzz"] {
        std::fs::write(folder.join(format!("{name}.jar")), b"no metadata").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        crate::ui::input::init(cx);
        crate::ui::motion::enable(cx);
    });
    let view = cx.open_window(gpui::size(px(800.), px(500.)), |_, cx| {
        ModManager::new(
            instances,
            "test".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            cx,
        )
    });
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    fn frame(cx: &mut gpui::VisualTestContext) {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
    }
    let search = |cx: &mut gpui::VisualTestContext, text: &str| {
        view.update(cx, |this, _, cx| {
            this.search
                .input
                .update(cx, |input, cx| input.set_value(text, cx));
        })
        .unwrap();
        cx.run_until_parked();
    };
    let top = |cx: &mut gpui::VisualTestContext, index: usize| {
        let selector: &'static str = ["mod-row-0", "mod-row-1", "mod-row-2"][index];
        cx.debug_bounds(selector).unwrap().top()
    };
    let gone = |cx: &mut gpui::VisualTestContext| {
        view.update(cx, |this, _, _| {
            this.sift.gone(|_| gpui::Empty.into_any_element()).len()
        })
        .unwrap()
    };
    cx.run_until_parked();
    frame(cx);
    frame(cx);
    let (first, sodium) = (top(cx, 0), top(cx, 2));
    assert_eq!(gone(cx), 0);
    search(cx, "sodium");
    frame(cx);
    assert_eq!(top(cx, 0), sodium, "it starts where it was");
    assert_eq!(gone(cx), 3);
    let mut last = sodium;
    for _ in 0..25 {
        frame(cx);
        let now = top(cx, 0);
        assert!(now <= last && now >= first, "{now:?} after {last:?}");
        last = now;
    }
    assert_eq!((last, gone(cx)), (first, 0));
    // Nothing left to draw: no more frames asked for by the list.
    search(cx, "nothing like it");
    frame(cx);
    assert_eq!(gone(cx), 1);
    for _ in 0..25 {
        frame(cx);
    }
    assert_eq!(gone(cx), 0);
    search(cx, "");
    for _ in 0..40 {
        frame(cx);
    }
    assert_eq!((top(cx, 0), top(cx, 2)), (first, sodium));
}
