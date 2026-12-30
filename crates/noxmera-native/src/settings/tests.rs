use super::storage::storage_size;
use super::*;
struct NumericFixture(Entity<Settings>);
impl Render for NumericFixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                self.0
                    .update(cx, |settings, cx| settings.numeric(false, cx)),
            )
            .child(self.0.update(cx, |settings, cx| settings.numeric(true, cx)))
    }
}
#[gpui::test]
fn declining_diagnostic_hardware_still_saves_the_report(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let file = root.path().join("diagnostics.txt");
    let handle = cx.open_window(gpui::size(px(720.), px(520.)), |_, cx| {
        Settings::new(
            root.path().to_path_buf(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    let deny = handle
        .update(cx, |this, window, cx| {
            this.export_logs(window, cx);
            tr(cx, "Export without hardware", "Exportar sin hardware")
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    assert!(!cx.did_prompt_for_new_path());
    cx.simulate_prompt_answer(deny.as_ref());
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(file.clone()));
    cx.run_until_parked();
    let report = std::fs::read_to_string(&file).unwrap();
    assert!(report.contains("Launcher diagnostics."));
    assert!(!report.contains("Hardware (current device)"));

    handle
        .update(cx, |this, window, cx| this.export_logs(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
}
#[gpui::test]
fn appearance_library_selects_change_the_draft(cx: &mut gpui::TestAppContext) {
    use noxmera_core::launcher_settings::{CardSize, LibraryLayout, LibrarySort};
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let handle = cx.open_window(gpui::size(px(1000.), px(1400.)), |_, cx| {
        let mut settings = Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        );
        settings.page = Page::Appearance;
        settings
    });
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    // The four rows are drawn like Theme and Icons.
    for selector in [
        "library-select-0",
        "library-select-1",
        "library-select-2",
        "library-select-3",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    for (index, key) in ["large", "vertical", "name", "name"]
        .into_iter()
        .enumerate()
    {
        handle
            .update(cx, |this, _, cx| {
                this.library_selects[index].update(cx, |_, cx| cx.emit(Selection(key.into())));
            })
            .unwrap();
    }
    handle
        .read_with(cx, |this, _| {
            assert_eq!(this.draft.library.card_size, CardSize::Large);
            assert_eq!(this.draft.library.layout, LibraryLayout::Vertical);
            assert!(!this.draft.library.details);
            assert_eq!(this.draft.library.sort, LibrarySort::Name);
        })
        .unwrap();
}
#[gpui::test]
fn settings_pages_are_one_tab_stop_with_arrows(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let handle = cx.open_window(gpui::size(px(900.), px(640.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    handle
        .update(cx, |this, window, cx| window.focus(&this.page_focus, cx))
        .unwrap();
    cx.simulate_keystrokes(handle.into(), "down down");
    handle
        .update(cx, |this, window, _| {
            assert!(this.page == Page::General, "arrows only move the ring");
            assert!(this.page_ring(Page::Minecraft, window));
        })
        .unwrap();
    cx.simulate_keystrokes(handle.into(), "enter");
    handle
        .read_with(cx, |this, _| assert!(this.page == Page::Minecraft))
        .unwrap();
}
#[gpui::test]
fn interface_sizes_step_in_tens_within_their_limits(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let window = cx.open_window(gpui::size(px(900.), px(1400.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    window
        .update(cx, |this, _, cx| {
            this.page = Page::Appearance;
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    for (button, clicks, text, titles) in [
        ("interface-size-more-0", 1, 110, 100),
        ("interface-size-more-1", 9, 110, 140),
        ("interface-size-less-0", 9, 80, 140),
    ] {
        for _ in 0..clicks {
            let bounds = visual.debug_bounds(button).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
        }
        window
            .read_with(&visual, |this, _| {
                let fonts = &this.draft.fonts;
                assert_eq!((fonts.text_size, fonts.titles_size), (text, titles));
            })
            .unwrap();
    }
    window
        .read_with(&visual, |this, _| this.draft.validate().unwrap())
        .unwrap();
}
#[gpui::test]
fn numeric_step_buttons_match_input_height_and_align_in_both_rows(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let settings = cx.new(|cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    let handle = cx.open_window(gpui::size(px(320.), px(180.)), |_, _| {
        NumericFixture(settings)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    for (value, less, more) in [
        ("history-value", "history-less", "history-more"),
        ("font-value", "font-less", "font-more"),
    ] {
        let field = visual.debug_bounds(value).unwrap();
        for button in [less, more] {
            let bounds = visual.debug_bounds(button).unwrap();
            assert_eq!(bounds.top(), field.top());
            assert_eq!(
                bounds.size,
                gpui::size(px(32.), px(crate::ui::input::FIELD_HEIGHT))
            );
            assert_eq!(bounds.bottom(), field.bottom());
        }
    }
}
fn setup(cx: &mut gpui::TestAppContext, root: &std::path::Path) {
    cx.update(|cx| {
        cx.set_global(Theme::default_at(root));
        cx.set_global(Preferences(LauncherSettings::default()));
        crate::ui::input::init(cx);
    });
}
#[gpui::test]
fn custom_pack_folders_reload_and_apply_preserve_drafts(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let handle = cx.open_window(gpui::size(px(720.), px(480.)), |_, cx| {
        let mut settings = Settings::new(
            root.path().into(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        );
        settings.page = Page::Appearance;
        settings
    });
    for (index, name) in [(1, "iconpacks"), (2, "catpacks")] {
        handle
            .update(cx, |this, _, cx| this.open_appearance_folder(index, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            gpui::http_client::Url::parse(&cx.opened_url().unwrap())
                .unwrap()
                .to_file_path()
                .unwrap(),
            root.path().join(name)
        );
        assert!(root.path().join(name).join("README.txt").exists());
    }
    let icon = root.path().join("iconpacks/Personal");
    let cat = root.path().join("catpacks/Favorite");
    std::fs::create_dir(&icon).unwrap();
    std::fs::create_dir(&cat).unwrap();
    std::fs::write(
        icon.join("settings.svg"),
        include_bytes!("../../../../static/icons/lucide/settings.svg"),
    )
    .unwrap();
    std::fs::write(
        cat.join("mi gato.png.png"),
        include_bytes!("../../../../static/catpacks/kitteh.png"),
    )
    .unwrap();
    handle
        .update(cx, |this, _, cx| {
            this.draft.cat.opacity = 73;
            this.reload_packs(cx);
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |this, _, cx| {
            assert!(!this.busy);
            assert!(!this.error, "{:?}", this.message);
            assert_eq!(this.draft.cat.opacity, 73);
            assert!(
                icon_items(cx, &this.icon_pack)
                    .iter()
                    .any(|item| item.value == "custom:Personal")
            );
            assert!(
                cat_items(cx, &this.draft.cat.pack)
                    .iter()
                    .any(|item| item.value == "custom:Favorite")
            );
            this.icon_select
                .update(cx, |_, cx| cx.emit(Selection("custom:Personal".into())));
            this.cat_select
                .update(cx, |_, cx| cx.emit(Selection("custom:Favorite".into())));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |this, window, cx| {
            assert_eq!(this.icon_pack, IconPack::Custom("Personal".into()));
            assert_eq!(this.draft.cat.pack, CatPack::Custom("Favorite".into()));
            assert_eq!(cx.global::<Theme>().icon_pack, IconPack::Lucide);
            assert_eq!(cx.global::<Preferences>().0.cat.pack, CatPack::Kitteh);
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        Theme::load(root.path()).unwrap().icon_pack,
        IconPack::Custom("Personal".into())
    );
    let saved = LauncherSettings::load(root.path()).unwrap();
    assert_eq!(saved.cat.pack, CatPack::Custom("Favorite".into()));
    assert_eq!(saved.cat.opacity, 73);
    std::fs::remove_file(cat.join("mi gato.png.png")).unwrap();
    handle
        .update(cx, |this, _, cx| this.reload_packs(cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |this, _, cx| {
            assert!(!this.has_changes(cx));
            assert_eq!(this.draft.cat.pack, saved.cat.pack);
            assert!(
                cat_items(cx, &this.draft.cat.pack)
                    .iter()
                    .any(|item| item.value == "custom:Favorite")
            );
        })
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}
#[gpui::test]
fn cat_pack_toggle_slider_and_selection_are_drafts_until_apply(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let handle = cx.open_window(gpui::size(px(900.), px(1100.)), |_, cx| {
        let mut settings = Settings::new(
            root.path().into(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        );
        settings.page = Page::Appearance;
        settings
    });
    let click = |selector: &'static str, amount: f32, cx: &mut gpui::TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let area = gpui::VisualTestContext::from_window(handle.into(), cx)
            .debug_bounds(selector)
            .unwrap();
        let position = gpui::point(area.left() + area.size.width * amount, area.center().y);
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
    };
    click("settings-cat-enabled", 0.5, cx);
    cx.run_until_parked();
    click("cat-opacity", 0.75, cx);
    cx.simulate_keystrokes(handle.into(), "end left");
    handle
        .update(cx, |this, _, cx| {
            assert!(this.draft.cat.enabled);
            assert_eq!(this.draft.cat.opacity, 99);
            assert!(!cx.global::<Preferences>().0.cat.enabled);
            this.cat_select
                .update(cx, |_, cx| cx.emit(Selection("teawie".into())));
            this.cat_scale_select
                .update(cx, |_, cx| cx.emit(Selection("fill".into())));
        })
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |this, window, cx| {
            assert!(this.has_changes(cx));
            assert_eq!(this.draft.cat.pack, CatPack::Teawie);
            assert_eq!(this.draft.cat.scale, CatScale::Fill);
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let saved = LauncherSettings::load(root.path()).unwrap();
    assert!(saved.cat.enabled);
    assert_eq!(saved.cat.pack, CatPack::Teawie);
    assert_eq!(saved.cat.opacity, 99);
    cx.read(|cx| assert_eq!(cx.global::<Preferences>().0.cat, saved.cat));
    click("settings-cat-enabled", 0.5, cx);
    handle
        .update(cx, |this, window, cx| {
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let disabled = LauncherSettings::load(root.path()).unwrap();
    assert!(!disabled.cat.enabled);
    assert_eq!(disabled.cat.pack, saved.cat.pack);
    assert_eq!(disabled.cat.opacity, saved.cat.opacity);
    cx.update_window(handle.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let notifications = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let observed = notifications.clone();
    handle
        .update(cx, |this, _, cx| {
            this._subscriptions
                .push(cx.observe(&this.cat_scale_select, move |_, _, _| {
                    observed.set(observed.get() + 1);
                }));
        })
        .unwrap();
    for _ in 0..2 {
        cx.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
    cx.run_until_parked();
    assert_eq!(
        notifications.get(),
        0,
        "Disabled selectors must not schedule another render"
    );
    cx.simulate_window_resize(handle.into(), gpui::size(px(640.), px(440.)));
    handle
        .update(cx, |this, _, cx| {
            assert!(!this.has_changes(cx));
            this.draft.cat.enabled = true;
            this.draft.cat.pack = CatPack::Rory;
        })
        .unwrap();
    cx.simulate_keystrokes(handle.into(), "escape");
    assert_eq!(
        LauncherSettings::load(root.path()).unwrap().cat,
        disabled.cat
    );
}
#[gpui::test]
fn folder_chooser_and_system_language_preserve_drafts_until_apply(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let window = cx.open_window(gpui::size(px(900.), px(700.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    window
        .update(cx, |this, _, cx| {
            assert!(this.language == Language::System);
            assert!(!this.has_changes(cx));
            this.browse(0, cx);
        })
        .unwrap();
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        None
    });
    cx.run_until_parked();
    window
        .read_with(cx, |this, cx| assert!(!this.has_changes(cx)))
        .unwrap();
    let selected: Vec<_> = (0..6)
        .map(|index| root.path().join(format!("chosen {index}")))
        .collect();
    for (index, path) in selected.iter().enumerate() {
        window
            .update(cx, |this, _, cx| this.browse(index, cx))
            .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
        cx.run_until_parked();
    }
    assert!(!root.path().join("launcher-settings.json").exists());
    for key in ["english", "spanish", "system"] {
        window
            .update(cx, |this, _, cx| {
                this.language_select
                    .update(cx, |_, cx| cx.emit(Selection(key.into())));
            })
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, cx| {
                assert_eq!(this.language.key(), key);
                assert!(cx.global::<Theme>().language == Language::System);
            })
            .unwrap();
    }
    window
        .update(cx, |this, window, cx| {
            assert!(this.has_changes(cx));
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let saved = LauncherSettings::load(root.path()).unwrap();
    for (path, expected) in saved.folders.values().into_iter().zip(&selected) {
        assert_eq!(path, expected);
    }
    assert!(Theme::load(root.path()).unwrap().language == Language::System);
    window
        .read_with(cx, |this, cx| assert!(!this.has_changes(cx)))
        .unwrap();
}
#[gpui::test]
fn accounts_rows_fit_settings_and_switch_only_the_chosen_session(cx: &mut gpui::TestAppContext) {
    use noxmera_core::accounts::{AccountStore, MinecraftProfile};
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let store = AccountStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for (uuid, name) in [
        ("0123456789abcdef0123456789abcdef", "First player"),
        ("fedcba9876543210fedcba9876543210", "Second player"),
    ] {
        store
            .save(
                &MinecraftProfile {
                    uuid: uuid.into(),
                    name: name.into(),
                    skin_url: String::new(),
                    access_token: "FAKE-TOKEN".into(),
                    refresh_token: None,
                },
                &store.load().unwrap().revision,
            )
            .unwrap();
    }
    store
        .record_play_time("0123456789abcdef0123456789abcdef", 190)
        .unwrap();
    let runtime = crate::runtime::NetworkRuntime::new().unwrap();
    let accounts =
        cx.new(|cx| crate::accounts::Accounts::fixture(store.clone(), runtime.clone(), cx));
    accounts.update(cx, |a, cx| a.reload(cx));
    cx.run_until_parked();
    let handle = cx.open_window(gpui::size(px(900.), px(700.)), |_, cx| {
        let mut settings = Settings::new(
            root.path().to_owned(),
            Folders::default(),
            runtime,
            Default::default(),
            cx,
        );
        settings.page = Page::Accounts;
        settings.use_accounts(accounts.clone(), cx);
        settings
    });
    let draw = |cx: &mut gpui::TestAppContext| {
        cx.update_window(handle.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    for (size, language, mode) in [
        (
            gpui::size(px(900.), px(700.)),
            Language::English,
            ThemeMode::Dark,
        ),
        (
            gpui::size(px(640.), px(440.)),
            Language::Spanish,
            ThemeMode::Light,
        ),
    ] {
        cx.update(|cx| {
            let theme = cx.global_mut::<Theme>();
            theme.language = language;
            theme.mode = mode;
        });
        gpui::VisualTestContext::from_window(handle.into(), cx).simulate_resize(size);
        draw(cx);
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        for buttons in [
            [
                ("activate-account-0", "activate-account-label-0"),
                ("validate-account-0", "validate-account-label-0"),
                ("logout-account-0", "logout-account-label-0"),
            ],
            [
                ("activate-account-1", "activate-account-label-1"),
                ("validate-account-1", "validate-account-label-1"),
                ("logout-account-1", "logout-account-label-1"),
            ],
        ] {
            let mut previous = None;
            for (button, label) in buttons {
                let button = visual.debug_bounds(button).unwrap();
                let label = visual.debug_bounds(label).unwrap();
                assert_eq!(button.size.height, px(36.));
                assert!((button.center().x - label.center().x).abs() <= px(1.));
                assert!((button.center().y - label.center().y).abs() <= px(1.));
                if let Some(previous) = previous {
                    let previous: gpui::Bounds<gpui::Pixels> = previous;
                    assert_eq!(button.top(), previous.top());
                    assert!(button.left() > previous.right());
                }
                previous = Some(button);
            }
        }
        for (row, actions, head) in [
            ("saved-account-0", "account-actions-0", "account-head-0"),
            ("saved-account-1", "account-actions-1", "account-head-1"),
        ] {
            let row = visual.debug_bounds(row).unwrap();
            let actions = visual.debug_bounds(actions).unwrap();
            let head = visual.debug_bounds(head).unwrap();
            assert!(row.left() >= px(164.), "{row:?}");
            // 12 px: the scrollbar gutter (2 px, the 8 px bar, 2 px) while the page overflows.
            assert!(row.right() <= size.width - px(12.), "{row:?}");
            assert!(
                actions.left() >= row.left() && actions.right() <= row.right(),
                "{row:?} {actions:?}"
            );
            assert_eq!(head.size, gpui::size(px(64.), px(64.)));
            if size.width > px(640.) {
                assert!((head.center().y - row.center().y).abs() <= px(1.));
                assert!((actions.center().y - row.center().y).abs() <= px(1.));
                assert!(row.size.height < px(150.));
            }
        }
        handle
            .read_with(cx, |settings, _| {
                assert!(settings.scroll.bounds().bottom() < size.height - px(40.));
                if size.width == px(640.) {
                    assert!(settings.scroll.max_offset().y > px(0.));
                }
            })
            .unwrap();
    }
    gpui::VisualTestContext::from_window(handle.into(), cx)
        .simulate_resize(gpui::size(px(900.), px(700.)));
    draw(cx);
    let click = |selector: &'static str, cx: &mut gpui::TestAppContext| {
        let bounds = gpui::VisualTestContext::from_window(handle.into(), cx)
            .debug_bounds(selector)
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: bounds.center(),
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position: bounds.center(),
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        draw(cx);
    };
    click("activate-account-0", cx);
    accounts.read_with(cx, |a, _| assert_eq!(a.name(), Some("First player")));
    handle
        .read_with(cx, |settings, cx| assert!(!settings.has_changes(cx)))
        .unwrap();
    assert!(!root.path().join("launcher-settings.json").exists());
    assert_eq!(store.load().unwrap().profile.unwrap().name, "First player");
    assert_eq!(store.load().unwrap().accounts.len(), 2);
    click("copy-account-uuid-0", cx);
    cx.read(|cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "0123456789abcdef0123456789abcdef"
        )
    });
    click("logout-account-1", cx);
    accounts.read_with(cx, |a, _| assert_eq!(a.name(), Some("First player")));
    assert_eq!(store.load().unwrap().accounts.len(), 1);
    click("logout-account-0", cx);
    accounts.read_with(cx, |a, _| assert_eq!(a.name(), None));
    assert!(store.load().unwrap().accounts.is_empty());
    assert_eq!(
        store
            .played_time("0123456789abcdef0123456789abcdef")
            .unwrap(),
        Some(190)
    );
}
#[gpui::test]
fn storage_section_measures_limits_and_clears_download_caches(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    for (relative, size) in [
        ("cache/content/aa/mod", 3000usize),
        ("cache/global/chunks/bb/chunk", 1000),
    ] {
        let path = root.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![1; size]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    cx.run_until_parked();
    window
        .update(cx, |this, window, cx| {
            let usage = this.cache_usage.unwrap();
            assert_eq!((usage.content, usage.global), (3000, 1000));
            assert_eq!(
                this.draft.cache_limit_mb,
                noxmera_core::cache::DEFAULT_LIMIT_MB
            );
            this.draft.cache_limit_mb = 5120;
            this.apply(false, window, cx);
            this.clear_cache(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        LauncherSettings::load(root.path()).unwrap().cache_limit_mb,
        5120
    );
    window
        .update(cx, |this, _, _| {
            assert_eq!(this.cache_usage.unwrap().total(), 0);
            assert!(this.message.as_ref().unwrap().contains("Cache cleared"));
        })
        .unwrap();
    assert_eq!(storage_size(2_900_000_000), "2.7 GB");
    assert_eq!(storage_size(2 * 1024 * 1024 * 1024), "2 GB");
    assert_eq!(storage_size(526_385_152), "502 MB");
}
#[gpui::test]
fn storage_lists_instances_by_size_and_removes_only_old_logs(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let store = noxmera_core::InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Survival".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    let directory = store.directory("Survival").unwrap();
    for (relative, size) in [
        ("saves/World/region/r.0.0.mca", 3 * 1024 * 1024),
        ("logs/latest.log", 100),
        ("logs/2026-11-01-1.log.gz", 2 * 1024 * 1024),
    ] {
        let path = directory.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![1; size]).unwrap();
    }
    let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            let usage = this.instance_usage.clone().unwrap();
            assert_eq!(usage.len(), 1);
            assert_eq!(usage[0].worlds, 3 * 1024 * 1024);
            assert_eq!(usage[0].old_logs, 2 * 1024 * 1024);
            this.clear_old_logs(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |this, _, _| {
            assert_eq!(this.instance_usage.as_ref().unwrap()[0].old_logs, 0);
            assert!(
                this.message
                    .as_ref()
                    .unwrap()
                    .contains("Old logs removed: 2 MB")
            );
        })
        .unwrap();
    assert!(directory.join("logs/latest.log").is_file());
    assert!(directory.join("saves/World/region/r.0.0.mca").is_file());
}
#[gpui::test]
fn drafts_validate_then_apply_across_pages_and_cancel_preserves_saved_settings(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    window
        .update(cx, |this, window, cx| {
            assert!(!this.has_changes(cx));
            let original = this.history.read(cx).value();
            this.history
                .update(cx, |input, cx| input.set_value("37", cx));
            assert!(this.has_changes(cx));
            this.history
                .update(cx, |input, cx| input.set_value(&original, cx));
            assert!(!this.has_changes(cx));
            this.apply(false, window, cx);
            assert!(!root.path().join("launcher-settings.json").exists());
            this.history
                .update(cx, |input, cx| input.set_value("0", cx));
            assert!(this.has_changes(cx));
            this.page = Page::Appearance;
            this.apply(false, window, cx);
            assert!(this.error);
            assert!(!this.busy);
        })
        .unwrap();
    assert!(!root.path().join("launcher-settings.json").exists());
    window
        .update(cx, |this, _, cx| {
            this.history
                .update(cx, |input, cx| input.set_value("37", cx));
            this.font_size
                .update(cx, |input, cx| input.set_value("18", cx));
            this.draft.folders.instances = "custom/instances".into();
            this.draft.check_updates = false;
            this.drawing_selects[0].update(cx, |_, cx| cx.emit(Selection("gpu".into())));
            this.drawing_selects[1].update(cx, |_, cx| cx.emit(Selection("60".into())));
            this.drawing_selects[2].update(cx, |_, cx| cx.emit(Selection("off".into())));
            this.game_inputs[0].update(cx, |input, cx| input.set_value("1280", cx));
            this.game_inputs[1].update(cx, |input, cx| input.set_value("720", cx));
            this.game_inputs[2].update(cx, |input, cx| input.set_value("768", cx));
            this.game_inputs[3].update(cx, |input, cx| input.set_value("4096", cx));
            this.game_inputs[4].update(cx, |input, cx| input.set_value("-XX:+UseG1GC", cx));
            this.draft.minecraft.console.show_on_launch = false;
            this.draft.minecraft.show_total_time = true;
            this.page = Page::Java;
            this.mode = ThemeMode::Light;
            this.language = Language::Spanish;
            this.icon_select
                .update(cx, |_, cx| cx.emit(Selection("phosphor_bold".into())));
            this.logo_select
                .update(cx, |_, cx| cx.emit(Selection("monochrome".into())));
            // A font, and back to the bundled one (empty value).
            for font in ["Verdana", ""] {
                this.interface_fonts[0].update(cx, |_, cx| cx.emit(Selection(font.into())));
            }
            this.interface_fonts[1].update(cx, |_, cx| cx.emit(Selection("Gone Font".into())));
            assert_eq!(cx.global::<Theme>().logo, LogoMode::Color);
            assert_eq!(cx.global::<Theme>().icon_pack, IconPack::Lucide);
            // A draft selection must not change other windows before Apply.
            assert_eq!(
                cx.try_global::<IconPack>().cloned().unwrap_or_default(),
                IconPack::Lucide
            );
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |this, window, cx| {
            assert_eq!(this.icon_pack, IconPack::PhosphorBold);
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let saved = LauncherSettings::load(root.path()).unwrap();
    window
        .read_with(cx, |this, cx| assert!(!this.has_changes(cx)))
        .unwrap();
    assert!(!saved.check_updates);
    assert_eq!(
        saved.renderer,
        noxmera_core::launcher_settings::Renderer::Gpu
    );
    assert_eq!(saved.max_fps, 60);
    assert_eq!(
        saved.animations,
        noxmera_core::launcher_settings::Animations::Off
    );
    assert_eq!(saved.minecraft.window.width, 1280);
    assert_eq!(saved.minecraft.window.height, 720);
    assert!(!saved.minecraft.console.show_on_launch);
    assert!(saved.minecraft.show_total_time);
    // Typed memory goes onto the 512 MiB steps.
    assert_eq!(saved.java.minimum_memory, 1024);
    assert_eq!(saved.java.maximum_memory, 4096);
    assert_eq!(saved.java.arguments, "-XX:+UseG1GC");
    assert_eq!(saved.console.history_limit, 37);
    assert_eq!(saved.console.font_size, 18);
    assert_eq!(saved.fonts.text, None);
    assert_eq!(saved.fonts.titles.as_deref(), Some("Gone Font"));
    cx.read(|cx| {
        // Not installed: kept as the choice, drawn with the bundled font.
        assert_eq!(crate::ui::typography::body(cx), crate::ui::typography::BODY);
        let items = interface_font_items(
            1,
            &saved.fonts.titles,
            &["Wingdings 2".into(), "Verdana".into()],
            cx,
        );
        let values: Vec<_> = items.iter().map(|item| &*item.value).collect();
        assert_eq!(values, ["", "Gone Font", "Verdana"]);
    });
    assert_eq!(saved.folders.instances, PathBuf::from("custom/instances"));
    cx.read(|cx| {
        assert!(cx.global::<Theme>().mode == ThemeMode::Light);
        assert!(cx.global::<Theme>().language == Language::Spanish);
        assert_eq!(cx.global::<Theme>().icon_pack, IconPack::PhosphorBold);
        assert_eq!(*cx.global::<IconPack>(), IconPack::PhosphorBold);
        assert_eq!(cx.global::<Theme>().logo, LogoMode::Monochrome);
        assert_eq!(cx.global::<Preferences>().0, saved);
    });
    let reopened = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    reopened
        .update(cx, |this, _, cx| {
            assert_eq!(this.history.read(cx).value(), "37");
            assert_eq!(this.game_inputs[3].read(cx).value(), "4096");
            assert_eq!(this.game_inputs[4].read(cx).value(), "-XX:+UseG1GC");
            assert_eq!(this.icon_pack, IconPack::PhosphorBold);
            this.icon_pack = IconPack::Lucide;
            assert_eq!(this.logo, LogoMode::Monochrome);
            this.logo = LogoMode::Color;
            this.draft.check_updates = true;
        })
        .unwrap();
    cx.update_window(reopened.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(reopened.into(), "escape");
    cx.read(|cx| assert!(reopened.read(cx).is_err()));
    assert_eq!(LauncherSettings::load(root.path()).unwrap(), saved);
    assert_eq!(
        Theme::load(root.path()).unwrap().icon_pack,
        IconPack::PhosphorBold
    );
    cx.read(|cx| assert_eq!(*cx.global::<IconPack>(), IconPack::PhosphorBold));
    assert_eq!(Theme::load(root.path()).unwrap().logo, LogoMode::Monochrome);
    cx.read(|cx| assert!(window.read(cx).is_ok())); // Other windows remain open.
}
#[gpui::test]
fn import_paths_apply_and_cancel_follow_settings_draft(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    let selected = root.path().join("Prism");
    window
        .update(cx, |this, window, cx| {
            this.page = Page::Imports;
            this.draft.imports.prism = Some(selected.clone());
            assert!(cx.global::<Preferences>().0.imports.prism.is_none());
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        LauncherSettings::load(root.path()).unwrap().imports.prism,
        Some(selected.clone())
    );
    cx.read(|cx| {
        assert_eq!(
            cx.global::<Preferences>().0.imports.prism,
            Some(selected.clone())
        )
    });
    window
        .update(cx, |this, _, _| {
            this.draft.imports.prism = Some(root.path().join("Unsaved"));
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window.into(), "escape");
    assert_eq!(
        LauncherSettings::load(root.path()).unwrap().imports.prism,
        Some(selected)
    );
}
#[gpui::test]
fn short_settings_window_scrolls_each_page_while_footer_keeps_space(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    for (page, java_page) in [
        (Page::General, JavaPage::General),
        (Page::Appearance, JavaPage::General),
        (Page::Minecraft, JavaPage::General),
        (Page::Imports, JavaPage::General),
        (Page::Java, JavaPage::General),
        (Page::Java, JavaPage::Installations),
    ] {
        window
            .update(cx, |this, _, _| {
                this.page = page;
                this.java_page = java_page;
                this.scroll = ScrollHandle::new();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let bounds = window
            .read_with(cx, |this, _| this.scroll.bounds())
            .unwrap();
        assert!(bounds.bottom() < px(400.));
        assert!(bounds.size.height > px(200.));
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                    position: bounds.center(),
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-160.))),
                    ..Default::default()
                }),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .unwrap();
        window
            .read_with(cx, |this, _| {
                if this.page == Page::Java && this.java_page == JavaPage::Installations {
                    assert_eq!(this.scroll.max_offset().y, px(0.));
                } else {
                    assert!(this.scroll.offset().y < px(0.));
                }
            })
            .unwrap();
    }
}
#[gpui::test]
fn hidden_warnings_can_be_turned_back_on_without_overwriting_dialog_answers(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    // Both dialogs answer "Don't show again" while Settings is open.
    cx.update(|cx| {
        let mut prefs = cx.global::<Preferences>().clone();
        prefs.0.warn_live_file_changes = false;
        prefs.0.warn_defender_import = false;
        cx.set_global(prefs);
    });
    window
        .update(cx, |this, window, cx| {
            assert!(!this.warning(Warning::DefenderImport, cx));
            assert!(!this.warning(Warning::LiveFileChanges, cx));
            assert!(
                !this.has_changes(cx),
                "a dialog answer is not a draft change"
            );
            this.toggle_warning(Warning::DefenderImport, cx);
            assert!(this.warning(Warning::DefenderImport, cx));
            assert!(this.has_changes(cx));
            // Back to the dialog's value, then on again: the checkbox follows clicks.
            this.toggle_warning(Warning::DefenderImport, cx);
            assert!(!this.warning(Warning::DefenderImport, cx));
            this.toggle_warning(Warning::DefenderImport, cx);
            this.draft.check_updates = false;
            this.apply(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let saved = LauncherSettings::load(root.path()).unwrap();
    assert!(saved.warn_defender_import, "turned back on here");
    assert!(!saved.warn_live_file_changes, "dialog answer kept");
    assert!(!saved.check_updates);
    window
        .read_with(cx, |this, cx| {
            assert!(cx.global::<Preferences>().0.warn_defender_import);
            assert!(!this.has_changes(cx));
        })
        .unwrap();
}
#[gpui::test]
fn animated_catalog_icons_are_an_advanced_opt_in(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let handle = cx.open_window(gpui::size(px(900.), px(2400.)), |_, cx| {
        let mut settings = Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        );
        settings.page = Page::Advanced;
        settings
    });
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    let check = visual.debug_bounds("settings-animated-icons").unwrap();
    handle
        .read_with(cx, |this, _| {
            assert!(!this.draft.animated_icons, "off by default")
        })
        .unwrap();
    visual.simulate_click(check.center(), Default::default());
    handle
        .read_with(cx, |this, _| assert!(this.draft.animated_icons))
        .unwrap();
}
#[gpui::test]
fn advanced_is_the_last_page_and_general_keeps_the_everyday_settings(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    let handle = cx.open_window(gpui::size(px(900.), px(640.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert_eq!(Settings::PAGES.last(), Some(&Page::Advanced));
    handle
        .update(cx, |this, window, cx| window.focus(&this.page_focus, cx))
        .unwrap();
    cx.simulate_keystrokes(handle.into(), "end enter");
    handle
        .read_with(cx, |this, _| assert!(this.page == Page::Advanced))
        .unwrap();
    // Both pages draw in both languages.
    for language in [Language::English, Language::Spanish] {
        cx.update(|cx| cx.global_mut::<Theme>().language = language);
        for page in [Page::General, Page::Advanced] {
            handle
                .update(cx, |this, _, cx| {
                    this.page = page;
                    cx.notify();
                })
                .unwrap();
            cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    }
}
#[gpui::test]
fn tab_goes_pages_options_and_buttons_and_java_tabs_switch_with_arrows(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    cx.update(|cx| {
        cx.bind_keys([
            gpui::KeyBinding::new("tab", crate::FocusNext, None),
            gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
        ])
    });
    let handle = cx.open_window(gpui::size(px(900.), px(640.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    let press = |cx: &mut gpui::TestAppContext, keys: &str| {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.simulate_keystrokes(handle.into(), keys);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        handle
            .update(cx, |this, window, cx| {
                if this.page_focus.is_focused(window) {
                    "pages"
                } else if this.java_tabs_focus.is_focused(window) {
                    "tabs"
                } else if this.content_focus.contains_focused(window, cx) {
                    "options"
                } else if this.footer_focus.contains_focused(window, cx) {
                    "buttons"
                } else {
                    "elsewhere"
                }
            })
            .unwrap()
    };
    cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    handle
        .update(cx, |this, window, cx| window.focus(&this.page_focus, cx))
        .unwrap();
    // General: the options are one stop and the arrows walk them.
    assert_eq!(press(cx, "tab"), "options");
    assert_eq!(press(cx, "down"), "options");
    assert_eq!(press(cx, "tab"), "buttons");
    assert_eq!(press(cx, "right"), "buttons");
    assert_eq!(press(cx, "tab"), "pages");
    assert_eq!(press(cx, "shift-tab"), "buttons");
    assert_eq!(press(cx, "shift-tab"), "options");
    // Java: its two tabs are one stop; → shows Installations at once.
    handle
        .update(cx, |this, window, cx| {
            this.page = Page::Java;
            window.focus(&this.page_focus, cx);
            cx.notify();
        })
        .unwrap();
    assert_eq!(press(cx, "tab"), "tabs");
    assert_eq!(press(cx, "right"), "tabs");
    handle
        .read_with(cx, |this, _| {
            assert!(this.java_page == JavaPage::Installations)
        })
        .unwrap();
    assert_eq!(press(cx, "left"), "tabs");
    assert_eq!(press(cx, "down"), "options", "↓ goes into the tab");
    assert_eq!(
        press(cx, "escape"),
        "tabs",
        "Esc comes back instead of closing"
    );
}
#[gpui::test]
fn the_options_scroll_to_the_control_the_keyboard_reaches(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    setup(cx, root.path());
    cx.update(|cx| cx.bind_keys([gpui::KeyBinding::new("tab", crate::FocusNext, None)]));
    let handle = cx.open_window(gpui::size(px(900.), px(420.)), |_, cx| {
        Settings::new(
            root.path().to_owned(),
            Folders::default(),
            crate::runtime::NetworkRuntime::new().unwrap(),
            Default::default(),
            cx,
        )
    });
    let draw = |cx: &mut gpui::TestAppContext| {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    };
    draw(cx);
    handle
        .update(cx, |this, window, cx| window.focus(&this.page_focus, cx))
        .unwrap();
    draw(cx);
    cx.simulate_keystrokes(handle.into(), "tab");
    draw(cx);
    let offset = |cx: &mut gpui::TestAppContext| {
        handle
            .read_with(cx, |this, _| this.scroll.offset().y)
            .unwrap()
    };
    assert_eq!(offset(cx), px(0.));
    for _ in 0..20 {
        cx.simulate_keystrokes(handle.into(), "down");
        draw(cx);
    }
    let low = offset(cx);
    assert!(low < px(0.), "the list followed the keyboard down: {low:?}");
    for _ in 0..20 {
        cx.simulate_keystrokes(handle.into(), "up");
        draw(cx);
    }
    assert_eq!(offset(cx), px(0.), "and back up to the first option");
}
