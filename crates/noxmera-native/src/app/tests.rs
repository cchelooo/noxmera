use super::*;
#[gpui::test]
fn a_reopened_main_window_keeps_tracking_running_games(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let open = |cx: &mut gpui::TestAppContext| {
        let store = store.clone();
        cx.open_window(gpui::size(px(960.), px(640.)), move |_, cx| {
            let runtime = NetworkRuntime::new().unwrap();
            let accounts = cx.new(|cx| {
                Accounts::fixture(
                    noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                    runtime.clone(),
                    cx,
                )
            });
            Launcher::with_accounts(store, runtime, accounts, cx)
        })
    };
    let first = open(cx);
    cx.run_until_parked();
    assert!(cx.update(focus_main_window));
    // A game of the first window is running (a modification reservation stands
    // in for it: both mark the instance active in the shared tracker).
    let running = first
        .read_with(cx, |this, _| this.game.reserve_modification("Survival"))
        .unwrap()
        .unwrap();
    cx.update_window(first.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(
        !cx.update(focus_main_window),
        "no main window after closing it"
    );
    let second = open(cx);
    cx.run_until_parked();
    assert!(cx.update(focus_main_window));
    second
        .read_with(cx, |this, _| {
            assert!(
                this.game.is_active("Survival"),
                "the reopened window must know the running instance"
            );
        })
        .unwrap();
    drop(running);
}
#[gpui::test]
fn ctrl_k_opens_quick_search_that_redirects_and_closes_with_escape(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Survival".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        let mut theme = theme::Theme::default_at(root.path());
        theme.language = theme::Language::English;
        cx.set_global(theme);
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
        let spotlight = crate::shortcuts::fixed("secondary-k", crate::OpenSpotlight, None, cx);
        cx.bind_keys([spotlight]);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "secondary-k");
    view.read_with(cx, |this, _| assert!(this.spotlight.is_some()))
        .unwrap();
    cx.simulate_input(view.into(), "sync");
    cx.run_until_parked();
    cx.simulate_keystrokes(view.into(), "enter");
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.spotlight.is_none());
        assert!(matches!(this.screen, Screen::Sync(_)));
    })
    .unwrap();
    // Escape closes without navigating; the input starts empty every time.
    cx.simulate_keystrokes(view.into(), "secondary-k");
    cx.simulate_input(view.into(), "surv");
    cx.run_until_parked();
    view.read_with(cx, |this, cx| {
        let spotlight = this.spotlight.as_ref().unwrap();
        let spotlight = spotlight.read(cx);
        assert_eq!(spotlight.input_value(cx), "surv");
        assert_eq!(
            spotlight.first_target(),
            Some(crate::spotlight::Target::Instance("Survival".into()))
        );
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "escape");
    view.read_with(cx, |this, _| {
        assert!(this.spotlight.is_none());
        assert!(matches!(this.screen, Screen::Sync(_)));
    })
    .unwrap();
}
#[gpui::test]
fn preparing_instance_shows_progress_on_its_card_and_row(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    let draw = |cx: &mut gpui::TestAppContext| {
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        (
            visual
                .debug_bounds("instance-card-progress-Fixture")
                .is_some(),
            visual.debug_bounds("instance-row-progress-0").is_some(),
        )
    };
    assert_eq!(draw(cx), (false, false), "idle instances show no bar");
    view.update(cx, |this, _, cx| {
        this.launching = Some("Fixture".into());
        this.launch_fraction = 0.42;
        assert_eq!(this.play_state("Fixture"), PlayState::Preparing(0.42));
        assert_eq!(
            instance_actions::play_fraction(this.play_state("Fixture")),
            Some(0.42)
        );
        assert!(
            instance_actions::play_label(this.play_state("Fixture"), cx)
                .unwrap()
                .contains("42%")
        );
        cx.notify();
    })
    .unwrap();
    assert_eq!(
        draw(cx),
        (true, true),
        "preparing shows a bar on card and row"
    );
    view.update(cx, |this, _, cx| {
        this.launching = None;
        assert_eq!(this.play_state("Fixture"), PlayState::Idle);
        cx.notify();
    })
    .unwrap();
    assert_eq!(draw(cx), (false, false));
}
#[gpui::test]
fn delete_dialog_shows_activity_and_blocks_escape_until_finished(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        this.dialog = Some(InstanceDialog::Delete {
            name: "Fixture".into(),
        });
        this.dialog_focus.focus(window, cx);
        this.busy = true;
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(view.into(), cx)
            .debug_bounds("instance-delete-progress")
            .is_some()
    );
    cx.simulate_keystrokes(view.into(), "escape");
    view.read_with(cx, |this, _| assert!(this.dialog.is_some()))
        .unwrap();
    view.update(cx, |this, _, cx| {
        this.busy = false;
        this.message = Some("Fixture failure".into());
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(view.into(), cx)
            .debug_bounds("instance-delete-progress")
            .is_none()
    );
    cx.simulate_keystrokes(view.into(), "escape");
    view.read_with(cx, |this, _| assert!(this.dialog.is_none()))
        .unwrap();
    assert!(store.directory("Fixture").unwrap().exists());
}
#[gpui::test]
fn tab_moves_between_zones_and_arrows_move_inside(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for name in ["Alpha", "Beta", "Gamma"] {
        store
            .create(&noxmera_core::Instance::new(name.into(), "1.21.4".into()))
            .unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(1100.), px(700.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    let draw = |cx: &mut gpui::TestAppContext| {
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    };
    draw(cx);
    // The first Tab skips the window buttons and lands on the sidebar.
    cx.update_window(view.into(), |_, window, cx| window.focus_next(cx))
        .unwrap();
    draw(cx);
    view.update(cx, |this, window, _| {
        assert!(this.nav_focus.is_focused(window), "sidebar first");
        // Focus that no key brought (a click on an empty spot) shows no ring.
        assert!(!this.nav_ring(NavItem::Instances, window));
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "down up");
    view.update(cx, |this, window, _| {
        assert!(
            this.nav_ring(NavItem::Instances, window),
            "a key shows the ring"
        );
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "down j end up");
    view.update(cx, |this, window, _| {
        assert!(this.nav_ring(NavItem::Account, window), "end, then up");
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "home down down down down down down down");
    view.update(cx, |this, window, _| {
        assert!(this.nav_ring(NavItem::Recent(0), window));
    })
    .unwrap();
    // Next zone: the instance cards (one stop), then arrows move the cursor.
    cx.update_window(view.into(), |_, window, cx| window.focus_next(cx))
        .unwrap();
    draw(cx);
    let order: Vec<String> = view
        .read_with(cx, |this, _| {
            this.groups[0]
                .indices
                .iter()
                .map(|&index| this.page.instances[index].name.clone())
                .collect()
        })
        .unwrap();
    view.update(cx, |this, window, _| {
        assert!(this.cards_focus.is_focused(window), "cards second");
        assert!(this.card_ring(&order[0], window));
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "right l");
    view.read_with(cx, |this, _| {
        assert_eq!(this.card_cursor.as_deref(), Some(order[2].as_str()));
        // Ctrl+L / Ctrl+E act on the keyboard cursor.
        assert_eq!(this.shortcut_instance().as_deref(), Some(order[2].as_str()));
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "right home");
    view.read_with(cx, |this, _| {
        assert_eq!(this.card_cursor.as_deref(), Some(order[0].as_str()))
    })
    .unwrap();
    // Touching the mouse hides the ring (the zone keeps its focus): a click on
    // an empty spot must not light up a card.
    cx.update_window(view.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position: gpui::point(px(900.), px(600.)),
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    view.update(cx, |this, window, _| {
        assert!(this.cards_focus.is_focused(window));
        assert!(!this.card_ring(&order[0], window));
    })
    .unwrap();
    // Then the bottom bar: neither zone keeps the focus.
    cx.update_window(view.into(), |_, window, cx| window.focus_next(cx))
        .unwrap();
    view.update(cx, |this, window, _| {
        assert!(!this.cards_focus.is_focused(window) && !this.nav_focus.is_focused(window));
    })
    .unwrap();
}
#[gpui::test]
fn first_group_title_lines_up_with_the_sidebar_label(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Alpha".into(),
            "1.21.4".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(985.), px(700.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let label = visual.debug_bounds("sidebar-label-minecraft").unwrap();
    let title = visual.debug_bounds("group-name-0").unwrap();
    let difference = f32::from(label.center().y - title.center().y).abs();
    assert!(
        difference < 1.,
        "centers differ by {difference} px (label {:?}, title {:?})",
        label.center().y,
        title.center().y
    );
    // 717 px of cards: six small cards fit once the last may use 16 px of padding.
    assert_eq!(
        instance_groups::vertical_columns(
            px(717.),
            noxmera_core::launcher_settings::CardSize::Small
        ),
        6
    );
    assert_eq!(
        instance_groups::vertical_columns(
            px(690.),
            noxmera_core::launcher_settings::CardSize::Small
        ),
        6,
        "690 + 16 px still fits six (698 px)"
    );
    assert_eq!(
        instance_groups::vertical_columns(
            px(680.),
            noxmera_core::launcher_settings::CardSize::Small
        ),
        5
    );
}
#[gpui::test]
fn library_view_sorts_by_name_and_wraps_vertically(cx: &mut gpui::TestAppContext) {
    use noxmera_core::launcher_settings::{
        CardSize, LauncherSettings, LibraryLayout, LibrarySort, LibraryView,
    };
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for name in ["Gamma", "alpha", "Beta"] {
        store
            .create(&noxmera_core::Instance::new(name.into(), "1.21.4".into()))
            .unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(LauncherSettings {
            library: LibraryView {
                card_size: CardSize::Large,
                layout: LibraryLayout::Vertical,
                details: false,
                sort: LibrarySort::Name,
            },
            ..Default::default()
        }));
        crate::ui::input::init(cx);
    });
    // 700 px wide: 432 px of cards, two large cards per row.
    let view = cx.open_window(gpui::size(px(700.), px(700.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let order: Vec<String> = view
        .read_with(cx, |this, _| {
            this.groups[0]
                .indices
                .iter()
                .map(|&index| this.page.instances[index].name.clone())
                .collect()
        })
        .unwrap();
    assert_eq!(order, ["alpha", "Beta", "Gamma"]);
    view.update(cx, |this, window, cx| window.focus(&this.cards_focus, cx))
        .unwrap();
    // Down goes to the next row of the same group (Gamma, under alpha).
    cx.simulate_keystrokes(view.into(), "down");
    view.read_with(cx, |this, _| {
        assert_eq!(this.card_cursor.as_deref(), Some("Gamma"))
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "up right");
    view.read_with(cx, |this, _| {
        assert_eq!(this.card_cursor.as_deref(), Some("Beta"))
    })
    .unwrap();
    // Back to recent order without restarting.
    cx.update(|cx| {
        cx.global_mut::<crate::settings::Preferences>()
            .0
            .library
            .sort = LibrarySort::Recent
    });
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    view.read_with(cx, |this, _| {
        let indices = &this.groups[0].indices;
        assert!(indices.windows(2).all(|pair| pair[0] < pair[1]));
    })
    .unwrap();
}
#[gpui::test]
fn main_window_shortcuts_switch_sections_and_respect_open_dialogs(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
        crate::shortcuts::init(store.paths(), cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    let screen = |cx: &mut gpui::TestAppContext| {
        view.read_with(cx, |this, _| match this.screen {
            Screen::Instances => "instances",
            Screen::Global => "global",
            Screen::Import(_) => "import",
            Screen::Sync(_) => "sync",
            Screen::Catalog(_) => "catalog",
            Screen::Skins(_) => "skins",
        })
        .unwrap()
    };
    // Not Ctrl+5: opening Global refreshes it over the network runtime, whose
    // wake-up from another thread trips GPUI's test scheduler. "secondary" is Ctrl,
    // or Cmd on macOS, as the launcher binds them.
    for (keys, expected) in [
        ("secondary-7", "sync"),
        ("secondary-6", "import"),
        ("secondary-1", "instances"),
        ("secondary-i", "import"),
    ] {
        cx.simulate_keystrokes(view.into(), keys);
        cx.run_until_parked();
        assert_eq!(screen(cx), expected, "{keys}");
    }
    // Ctrl+N opens creation; while it is open, other shortcuts do nothing.
    cx.simulate_keystrokes(view.into(), "secondary-n");
    cx.run_until_parked();
    assert!(
        view.read_with(cx, |this, _| this.creation.is_some())
            .unwrap()
    );
    cx.simulate_keystrokes(view.into(), "secondary-7");
    cx.run_until_parked();
    assert_eq!(screen(cx), "import");
    // No instances: Ctrl+L / Ctrl+E have nothing to act on.
    view.update(cx, |this, _, cx| {
        this.creation = None;
        assert_eq!(this.shortcut_instance(), None);
        cx.notify();
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "secondary-l secondary-e f5");
    cx.run_until_parked();
}
#[gpui::test]
fn navigation_keeps_button_height_and_scrolls_in_short_windows(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    for (height, language) in [
        (740., theme::Language::English),
        (640., theme::Language::English),
        (560., theme::Language::Spanish),
        (480., theme::Language::Spanish),
    ] {
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
        cx.simulate_window_resize(view.into(), gpui::size(px(960.), px(height)));
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        for id in ["sidebar-instances", "sidebar-sync"] {
            let bounds = visual.debug_bounds(id).unwrap();
            assert_eq!(bounds.size.height, px(40.), "{id} at height {height}");
        }
        let navigation = visual.debug_bounds("sidebar-navigation").unwrap();
        let sync_before = visual.debug_bounds("sidebar-sync").unwrap();
        if height >= 640. {
            assert!(
                sync_before.bottom() <= navigation.bottom(),
                "all navigation fits without reserving empty Recents rows at {height}"
            );
        }
        // The hint follows the previous layout: draw once more before checking it.
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let hidden_below = sync_before.bottom() > navigation.bottom() + px(1.);
        if height <= 480. {
            assert!(hidden_below, "the smallest window must hide some options");
        }
        assert_eq!(
            visual.debug_bounds("sidebar-more").is_some(),
            hidden_below,
            "'more options' hint only when options are hidden, at {height}"
        );
        visual.simulate_event(gpui::ScrollEvent {
            position: navigation.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: Default::default(),
        });
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let sync = visual.debug_bounds("sidebar-sync").unwrap();
        assert!(sync.top() >= navigation.top() && sync.bottom() <= navigation.bottom());
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        assert!(
            visual.debug_bounds("sidebar-more").is_none(),
            "no hint once scrolled to the bottom, at {height}"
        );
        if sync_before.bottom() > navigation.bottom() {
            assert!(
                sync.top() < sync_before.top(),
                "menu must scroll at {height}"
            );
        }
        assert_eq!(sync.size.height, px(40.));
        // Start the next size with navigation at the top again.
        visual.simulate_event(gpui::ScrollEvent {
            position: navigation.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(2000.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: Default::default(),
        });
    }
}

#[gpui::test]
fn recents_fit_window_scroll_and_promote_used_or_created_instances(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for index in 0..20 {
        store
            .create(&noxmera_core::Instance::new(
                format!("Instance {index:02}"),
                "1.21.4".into(),
            ))
            .unwrap();
    }
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        let mut preferences = noxmera_core::launcher_settings::LauncherSettings::default();
        preferences.cat.enabled = true;
        cx.set_global(crate::settings::Preferences(preferences));
        crate::ui::input::init(cx);
    });
    let handle = cx.open_window(gpui::size(px(1100.), px(600.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    let mut heights = Vec::new();
    for height in [600., 1000.] {
        cx.simulate_window_resize(handle.into(), gpui::size(px(1100.), px(height)));
        cx.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let backdrop = gpui::VisualTestContext::from_window(handle.into(), cx)
            .debug_bounds("cat-background")
            .unwrap();
        assert!(backdrop.left() >= px(200.) && backdrop.right() <= px(1100.));
        assert!(backdrop.bottom() < px(height - 32.));
        handle
            .read_with(cx, |this, _| {
                let height = this.scroll.0.borrow().base_handle.bounds().size.height;
                heights.push(height);
                assert_eq!(this.library_indices.len(), 20);
                assert!(height >= px(43. * 3.), "{height:?}");
            })
            .unwrap();
    }
    assert!(heights[1] >= px(43. * 7.), "{heights:?}");
    assert!(heights[1] > heights[0] + px(43. * 3.));
    handle
        .update(cx, |this, _, _| {
            this.scroll.scroll_to_item(19, gpui::ScrollStrategy::Bottom);
        })
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    handle
        .read_with(cx, |this, _| {
            assert!(this.scroll.0.borrow().base_handle.offset().y < px(0.))
        })
        .unwrap();
    let scrolled = handle
        .read_with(cx, |this, _| this.scroll.0.borrow().base_handle.offset())
        .unwrap();
    handle
        .update(cx, |this, _, cx| this.reload_library(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    handle
        .read_with(cx, |this, _| {
            assert_eq!(this.scroll.0.borrow().base_handle.offset(), scrolled)
        })
        .unwrap();
    store.record_started("Instance 00").unwrap();
    handle
        .update(cx, |this, _, cx| this.reload_library(cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .read_with(cx, |this, _| {
            assert_eq!(
                this.page.instances[this.library_indices[0]].name,
                "Instance 00"
            );
            assert_eq!(this.scroll.0.borrow().base_handle.offset().y, px(0.));
        })
        .unwrap();
    store
        .create(&noxmera_core::Instance::new(
            "New instance".into(),
            "1.21.4".into(),
        ))
        .unwrap();
    handle
        .update(cx, |this, _, cx| this.reload_library(cx))
        .unwrap();
    cx.run_until_parked();
    handle
        .read_with(cx, |this, _| {
            assert_eq!(
                this.page.instances[this.library_indices[0]].name,
                "New instance"
            );
            assert_eq!(this.library_indices.len(), 21);
        })
        .unwrap();
    assert_eq!(
        Launcher::library_page(&store).unwrap().0.instances[0].name,
        "New instance"
    );
}

#[gpui::test]
fn catalog_download_survives_navigation_and_refreshes_instances_when_hidden(
    cx: &mut gpui::TestAppContext,
) {
    // This regression intentionally crosses into the real Tokio runtime.
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    let (finish, receiver) = tokio::sync::oneshot::channel();
    let (weak, control) = view
        .update(cx, |this, window, cx| {
            let mut control = None;
            let catalog = cx.new(|cx| {
                let (browser, download) = Catalog::fixture_catalog_download(
                    this.store.clone(),
                    this.runtime.clone(),
                    receiver,
                    window,
                    cx,
                );
                control = Some(download);
                browser
            });
            let weak = catalog.downgrade();
            this.retain_catalog(catalog, cx);
            this.open_catalog(Provider::Modrinth, window, cx);
            this.refresh(cx);
            (weak, control.unwrap())
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!control.is_aborted());
    assert!(
        weak.upgrade().is_some(),
        "Hidden catalog must retain its transfer"
    );
    view.update(cx, |this, window, cx| {
        this.open_catalog(Provider::CurseForge, window, cx);
        assert!(matches!(&this.screen, Screen::Catalog(catalog) if Some(catalog) == this.catalog.as_ref()));
        assert_eq!(this.catalog.as_ref().unwrap().read(cx).catalog_provider(), Provider::Modrinth);
        this.refresh(cx);
    }).unwrap();
    assert!(!control.is_aborted());
    finish.send(()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        cx.run_until_parked();
        if view
            .read_with(cx, |this, _| {
                this.page
                    .instances
                    .iter()
                    .any(|i| i.name == "Downloaded pack")
            })
            .unwrap()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Hidden completion did not refresh the library"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(!control.is_aborted());
    view.read_with(cx, |this, _| {
        assert!(matches!(this.screen, Screen::Instances))
    })
    .unwrap();
}

#[gpui::test]
fn minecraft_exit_refreshes_library_without_discarding_screen_or_dialog(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    let view = cx.new(|cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    let (accounts, input) = view.update(cx, |this, cx| {
        let accounts = this.accounts.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Name", 256, cx);
            input.set_value("Unsaved name", cx);
            input
        });
        this.screen = Screen::Instances;
        this.dialog = Some(InstanceDialog::Rename {
            name: "Fixture".into(),
            input: input.clone(),
        });
        this.launch_finished("Fixture".into(), Default::default(), Ok(0), cx);
        assert!(matches!(&this.screen, Screen::Instances));
        (accounts, input)
    });
    cx.run_until_parked();
    view.read_with(cx, |this, cx| {
        assert!(matches!(&this.screen, Screen::Instances));
        assert_eq!(this.accounts, accounts);
        assert!(matches!(&this.dialog, Some(InstanceDialog::Rename { input: current, .. }) if current == &input));
        assert_eq!(input.read(cx).value(), "Unsaved name");
        assert_eq!(this.page.instances.len(), 1);
        assert!(!this.busy);
    });
}
/// A launcher window with one instance, and no editor open.
fn launcher_with_fixture(
    root: &std::path::Path,
    cx: &mut gpui::TestAppContext,
) -> gpui::WindowHandle<Launcher> {
    // The editor these tests open reads its console log on the real Tokio runtime, whose
    // thread may wake the test before it ends.
    cx.executor().allow_parking();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    view
}
fn editor_windows(cx: &mut gpui::TestAppContext) -> Vec<gpui::WindowHandle<InstanceEditor>> {
    cx.update(|cx| {
        cx.windows()
            .into_iter()
            .filter_map(|window| window.downcast::<InstanceEditor>())
            .collect()
    })
}

// The editor's window exists only on a later turn: what a launch has to say must
// wait for it, not get lost because the editor was closed.
#[gpui::test]
fn a_failed_launch_reaches_an_editor_that_was_closed(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = launcher_with_fixture(root.path(), cx);
    let error = noxmera_core::game::LaunchError::JavaRequired {
        requirement: noxmera_core::minecraft::RuntimeRequirement {
            major: 21,
            architecture: "x64".into(),
        },
        message: "Missing".into(),
    };
    view.update(cx, |this, _, cx| {
        this.launch_failed("Fixture".into(), Default::default(), error.clone(), cx)
    })
    .unwrap();
    cx.run_until_parked();
    let editors = editor_windows(cx);
    assert_eq!(editors.len(), 1);
    assert!(cx.has_pending_prompt(), "Offers to download Java");
    editors[0]
        .read_with(cx, |editor, cx| {
            assert_eq!(editor.exit_shown(cx).0, Some(error.to_string()));
        })
        .unwrap();
}

#[gpui::test]
fn a_crash_is_explained_in_an_editor_that_was_closed(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = launcher_with_fixture(root.path(), cx);
    view.update(cx, |this, _, cx| {
        this.launch_finished("Fixture".into(), Default::default(), Ok(1), cx)
    })
    .unwrap();
    cx.run_until_parked();
    let editors = editor_windows(cx);
    assert_eq!(editors.len(), 1);
    editors[0]
        .read_with(cx, |editor, cx| {
            assert!(editor.showing_console());
            let (status, explained) = editor.exit_shown(cx);
            assert!(status.is_some_and(|text| text.contains('1')));
            assert!(explained, "The crash assistant ran");
        })
        .unwrap();
}

#[gpui::test]
fn a_double_click_opens_one_editor_and_one_settings_window(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = launcher_with_fixture(root.path(), cx);
    view.update(cx, |this, _, cx| {
        for _ in 0..2 {
            this.open_editor("Fixture".into(), None, cx);
            this.open_settings(cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(editor_windows(cx).len(), 1);
    assert_eq!(cx.update(|cx| cx.windows().len()), 3);
    // Both are remembered: asking again brings them forward.
    view.update(cx, |this, _, cx| {
        this.open_editor("Fixture".into(), None, cx);
        this.open_settings(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), 3);
}

#[test]
fn library_recency_promotes_creation_and_start_within_unchanged_groups() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for (name, group) in [("A", "Survival"), ("Z", "Survival"), ("Other", "Modpacks")] {
        let mut instance = noxmera_core::Instance::new(name.into(), "26.2".into());
        instance.group = Some(group.into());
        store.create(&instance).unwrap();
    }
    let names = |page: &InstancePage| {
        page.instances
            .iter()
            .map(|i| i.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&Launcher::library_page(&store).unwrap().0),
        ["Other", "Z", "A"]
    );
    store.record_started("A").unwrap();
    assert_eq!(
        names(&Launcher::library_page(&store).unwrap().0),
        ["A", "Other", "Z"]
    );
    let mut new = noxmera_core::Instance::new("B".into(), "26.2".into());
    new.group = Some("Survival".into());
    store.create(&new).unwrap();
    assert_eq!(
        names(&Launcher::library_page(&store).unwrap().0),
        ["B", "A", "Other", "Z"]
    );
    store.record_started("Z").unwrap();
    let page = Launcher::library_page(&store).unwrap().0;
    assert_eq!(names(&page), ["Z", "B", "A", "Other"]);
    let survival: Vec<_> = page
        .instances
        .iter()
        .filter(|i| i.group.as_deref() == Some("Survival"))
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(survival, ["Z", "B", "A"]);
    assert_eq!(
        store.load("Other").unwrap().instance.group.as_deref(),
        Some("Modpacks")
    );
    store.rename("A", "Renamed").unwrap();
    store.set_group("Renamed", "Survival").unwrap();
    assert_eq!(
        names(&Launcher::library_page(&store).unwrap().0),
        ["Z", "B", "Renamed", "Other"]
    );
}
#[gpui::test]
fn successful_start_refreshes_group_order_and_only_resets_the_changed_horizontal_row(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for (name, group) in [("A", "Survival"), ("Z", "Survival"), ("Pack", "Modpacks")] {
        let mut i = noxmera_core::Instance::new(name.into(), "26.2".into());
        i.group = Some(group.into());
        store.create(&i).unwrap();
    }
    let view = cx.new(|cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    view.update(cx, |this, _| {
        assert!(!this.busy);
        assert_eq!(
            this.groups
                .iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>(),
            ["Modpacks", "Survival"]
        );
        for group in ["Modpacks", "Survival"] {
            let handle = gpui::ScrollHandle::new();
            handle.set_offset(gpui::point(px(-120.), px(0.)));
            this.group_scroll.insert(group.into(), handle);
        }
        this.cards_scroll.scroll_to(gpui::ListOffset {
            item_ix: 1,
            offset_in_item: px(4.),
        });
    });
    store.record_started("A").unwrap();
    view.update(cx, |this, cx| {
        let settings = noxmera_core::instance_options::LaunchSettings {
            console: Some(noxmera_core::instance_options::ConsoleWindow {
                show_on_launch: false,
                ..Default::default()
            }),
            ..Default::default()
        };
        // A start arriving during another filesystem job must still refresh afterwards.
        this.job(|| Ok(()), |_, _, _| {}, cx);
        this.launch_presented("A".into(), settings, cx);
        assert!(this.library_dirty);
    });
    cx.run_until_parked();
    view.update(cx, |this, _| {
        assert!(!this.library_dirty && !this.busy);
        let survival = this.groups.iter().find(|g| g.name == "Survival").unwrap();
        let names: Vec<_> = survival
            .indices
            .iter()
            .map(|&i| this.page.instances[i].name.as_str())
            .collect();
        assert_eq!(names, ["A", "Z"]);
        assert_eq!(this.group_scroll["Survival"].offset().x, px(0.));
        assert_eq!(this.group_scroll["Modpacks"].offset().x, px(-120.));
        assert_eq!(this.cards_scroll.logical_scroll_top().item_ix, 1);
    });
}
#[test]
#[ignore = "requires NOXMERA_LIBRARY_ROOT; read-only ordering inspection"]
fn inspect_local_library_order_without_writing() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LIBRARY_ROOT").expect("explicit launcher data root"),
    );
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root));
    let before = store.list_summaries().unwrap();
    let snapshots: Vec<_> = before
        .instances
        .iter()
        .map(|i| {
            let path = store
                .directory(&i.name)
                .unwrap()
                .join(noxmera_core::activity::FILE);
            let bytes = std::fs::read(&path).ok();
            (path, bytes)
        })
        .collect();
    let (page, _, _) = Launcher::library_page(&store).unwrap();
    if let Some(expected) = std::env::var_os("NOXMERA_EXPECT_RECENT") {
        assert_eq!(
            page.instances.first().unwrap().name,
            expected.to_string_lossy()
        );
    }
    for i in page.instances.iter().take(5) {
        eprintln!(
            "recent: {} ({})",
            i.name,
            i.group.as_deref().unwrap_or("ungrouped")
        );
    }
    for (path, bytes) in snapshots {
        assert_eq!(std::fs::read(path).ok(), bytes);
    }
}
#[test]
fn library_total_follows_rename_delete_and_reports_corrupt_time() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    for name in ["First", "Second"] {
        store
            .create(&noxmera_core::Instance::new(name.into(), "1.21.1".into()))
            .unwrap();
    }
    store.record_play_time("First", 90).unwrap();
    store.record_play_time("Second", 180).unwrap();
    assert_eq!(Launcher::library_page(&store).unwrap().1, 270);
    store.rename("First", "Renamed").unwrap();
    assert_eq!(Launcher::library_page(&store).unwrap().1, 270);
    store.delete("Second").unwrap();
    assert_eq!(Launcher::library_page(&store).unwrap().1, 90);
    std::fs::write(
        store
            .directory("Renamed")
            .unwrap()
            .join("noxmera-playtime.json"),
        b"broken",
    )
    .unwrap();
    let (page, total, _) = Launcher::library_page(&store).unwrap();
    assert_eq!(total, 0);
    assert_eq!(page.instances.len(), 1);
    assert_eq!(page.warnings.len(), 1);
}

#[gpui::test]
fn instance_menu_lists_prism_like_actions_with_delete_last(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        this.open_menu(
            "Fixture".into(),
            MenuOn::Card,
            crate::ui::list_menu::ListMenu::at(gpui::point(px(100.), px(100.))),
            window,
            cx,
        )
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let ids = [
        "context-launch",
        "context-kill",
        "context-edit",
        "context-rename",
        "context-icon",
        "context-group",
        "list-menu-open-folder",
        "context-export",
        "context-share",
        "list-menu-copy",
        "list-menu-delete",
    ];
    let mut previous = px(0.);
    for id in ids {
        let bounds = visual.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        assert!(bounds.top() > previous, "{id} keeps Prism's order");
        previous = bounds.top();
    }
    // Compact rows: the whole menu fits well inside a 640 px window.
    let menu = visual.debug_bounds("list-context-menu").unwrap();
    assert!(menu.size.height < px(400.));
}

#[gpui::test]
fn an_instance_stays_lit_under_its_menu_which_fades_in_and_out(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
        crate::ui::motion::enable(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    // The strongest color of its kind painted on something this wide, 0–1.
    fn painted(cx: &mut gpui::VisualTestContext, width: f32, color: u32) -> f32 {
        let color: gpui::Hsla = rgb(color).into();
        cx.update(|window, _| {
            let width = width * window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| (quad.bounds.size.width.as_f32() - width).abs() < 1.)
                .filter_map(|quad| quad.background.as_solid())
                .filter(|it| (it.h, it.s, it.l) == (color.h, color.s, color.l))
                .map(|it| it.a)
                .fold(0., f32::max)
        })
    }
    fn frames(cx: &mut gpui::VisualTestContext, count: usize) {
        for _ in 0..count {
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
    }
    frames(cx, 30);
    let (hover, elevated) = cx.update(|_, cx| {
        let p = theme::palette(cx);
        (p.hover, p.elevated)
    });
    let card = super::instance_groups::CARD;
    assert_eq!(painted(cx, card, hover), 0.);
    let open = |cx: &mut gpui::VisualTestContext, at: f32| {
        view.update(cx, |this, window, cx| {
            let menu = crate::ui::list_menu::ListMenu::at(gpui::point(px(at), px(300.)));
            this.open_menu("Fixture".into(), MenuOn::Card, menu, window, cx);
        })
        .unwrap();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    open(cx, 500.);
    // The pointer is nowhere near: the card is lit because its menu is open.
    assert_eq!(painted(cx, card, hover), 1.);
    let place = cx.debug_bounds("list-context-menu").unwrap();
    assert_eq!(painted(cx, 200., elevated), 0.);
    frames(cx, 3);
    let halfway = painted(cx, 200., elevated);
    assert!(halfway > 0.2 && halfway < 0.6, "{halfway}");
    frames(cx, 20);
    assert_eq!(painted(cx, 200., elevated), 1.);
    assert_eq!(cx.debug_bounds("list-context-menu").unwrap(), place);

    view.update(cx, |this, _, cx| {
        this.menu = None;
        cx.notify();
    })
    .unwrap();
    frames(cx, 3);
    let leaving = painted(cx, 200., elevated);
    assert!(leaving > 0. && leaving < 0.7, "{leaving}");
    assert!(cx.debug_bounds("list-context-menu").is_none());
    frames(cx, 25);
    assert_eq!(painted(cx, 200., elevated), 0.);
    assert_eq!(painted(cx, card, hover), 0.);
    // Right click again and again, on the same spot or a little further, without a frame in
    // between or halfway: each one starts from nothing, with nothing left of the one before.
    for at in [500., 500., 520., 505.] {
        open(cx, at);
        assert_eq!(painted(cx, 200., elevated), 0., "at {at}");
        frames(cx, 4);
        assert!(painted(cx, 200., elevated) > 0.2);
    }
    // Right click over the open menu, where it covers the card: it opens there.
    let cards = cx.debug_bounds("instance-cards").unwrap();
    let corner = cards.origin + gpui::point(px(70.), px(90.));
    view.update(cx, |this, _, cx| {
        this.menu = None;
        cx.notify();
    })
    .unwrap();
    frames(cx, 20);
    for at in [corner, corner + gpui::point(px(20.), px(15.))] {
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
        frames(cx, 3);
        assert!(painted(cx, 200., elevated) < 0.6);
        frames(cx, 20);
        let menu = cx.debug_bounds("list-context-menu").unwrap();
        assert!((menu.left() - at.x).abs() < px(2.), "{menu:?} for {at:?}");
        assert_eq!(painted(cx, card, hover), 1., "lit, not pressed");
    }
    // Closed halfway, it goes out from there instead of lighting up first.
    open(cx, 500.);
    frames(cx, 4);
    let halfway = painted(cx, 200., elevated);
    view.update(cx, |this, _, cx| {
        this.menu = None;
        cx.notify();
    })
    .unwrap();
    frames(cx, 1);
    let leaving = painted(cx, 200., elevated);
    assert!(
        leaving > 0. && leaving <= halfway,
        "{leaving} after {halfway}"
    );
}

#[gpui::test]
fn library_reload_picks_up_a_new_global_link_without_restarting(cx: &mut gpui::TestAppContext) {
    use noxmera_core::global::{Binding, Identity, SCHEMA};
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    store
        .create(&noxmera_core::Instance::new(
            "Fixture".into(),
            "1.21.1".into(),
        ))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(960.), px(640.)), |_, cx| {
        let runtime = NetworkRuntime::new().unwrap();
        let accounts = cx.new(|cx| {
            Accounts::fixture(
                noxmera_core::accounts::AccountStore::new(store.paths().clone()),
                runtime.clone(),
                cx,
            )
        });
        Launcher::with_accounts(store.clone(), runtime, accounts, cx)
    });
    cx.run_until_parked();
    // Publishing writes the link; the library itself does not change.
    let binding = Binding {
        schema: SCHEMA,
        endpoint: "https://global.test/".into(),
        instance_id: "a".repeat(32),
        owner: Identity {
            uuid: "1".repeat(32),
            name: "Owner".into(),
        },
        revision: 1,
        mods: vec![],
        content: Default::default(),
    };
    std::fs::write(
        store
            .directory("Fixture")
            .unwrap()
            .join(".noxmera-global.json"),
        serde_json::to_vec(&binding).unwrap(),
    )
    .unwrap();
    view.update(cx, |this, _, cx| this.reload_library(cx))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, cx| {
        assert!(
            this.global.read(cx).is_linked("Fixture"),
            "the menu needs the link to offer Stop sharing"
        )
    })
    .unwrap();
}

// «Close launcher window while playing»: the main window and its view go away (that
// is the memory saved), Noxmera keeps waiting for the game, and its exit clears that.
#[gpui::test]
fn closing_the_launcher_while_playing_releases_it_until_the_game_exits(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let view = launcher_with_fixture(root.path(), cx);
    let settings = noxmera_core::instance_options::LaunchSettings {
        game_window: Some(noxmera_core::instance_options::GameWindow {
            close_launcher: true,
            hide_launcher: true,
            ..Default::default()
        }),
        console: Some(noxmera_core::instance_options::ConsoleWindow {
            show_on_launch: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    let weak = view
        .update(cx, |this, _, cx| {
            this.launch_presented("Fixture".into(), settings.clone(), cx);
            cx.entity().downgrade()
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            cx.windows().is_empty(),
            "the main window closed, not minimized"
        );
        assert_eq!(crate::launch_ui::closed_for_games(cx), 1);
    });
    assert!(weak.upgrade().is_none(), "the launcher view was released");
    let mut async_cx = cx.to_async();
    crate::launch_ui::exited("Fixture".into(), settings, Ok(0), &mut async_cx);
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(crate::launch_ui::closed_for_games(cx), 0));
}

// With «Open the editor window when launching» on, closing the launcher for the game keeps the
// editor (only the main window goes).
#[gpui::test]
fn closing_the_launcher_while_playing_keeps_the_console(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = launcher_with_fixture(root.path(), cx);
    let settings = noxmera_core::instance_options::LaunchSettings {
        game_window: Some(noxmera_core::instance_options::GameWindow {
            close_launcher: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(settings.console().show_on_launch);
    view.update(cx, |this, _, cx| {
        this.launch_presented("Fixture".into(), settings.clone(), cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            !cx.windows()
                .iter()
                .any(|window| window.downcast::<Launcher>().is_some()),
            "the main window closed"
        );
    });
    assert_eq!(editor_windows(cx).len(), 1, "the console stayed open");
}
