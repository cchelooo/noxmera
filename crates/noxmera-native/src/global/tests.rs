use super::*;
use noxmera_core::{
    Instance, LauncherPaths,
    global::{Access, Chunk, ModFile, SCHEMA},
};

fn owner() -> Identity {
    Identity {
        uuid: "1".repeat(32),
        name: "Owner".into(),
    }
}
fn friend() -> Identity {
    Identity {
        uuid: "2".repeat(32),
        name: "Friend".into(),
    }
}

#[gpui::test]
fn retired_publication_removes_stop_sharing_and_restores_local_publish_controls(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    authenticate(window, owner(), cx);
    window
        .update(cx, |panel, _, cx| {
            modified(panel);
            let details = panel.data.details.as_ref().unwrap();
            let bound = Binding {
                schema: SCHEMA,
                endpoint: panel.data.endpoint.clone(),
                instance_id: details.manifest.instance_id.clone(),
                owner: details.access.owner.clone(),
                revision: details.manifest.revision,
                mods: vec![],
                content: Default::default(),
            };
            let id = bound.instance_id.clone();
            panel.data.bound = Some(bound.clone());
            panel.data.snapshot.as_mut().unwrap().binding = Some(bound.clone());
            panel.installed.insert("Fixture".into(), bound.clone());
            let mut other_service = bound;
            other_service.endpoint = "https://other.test/".into();
            panel
                .installed
                .insert("Other service".into(), other_service);
            assert!(panel.local_disconnect("Fixture", cx).unwrap().sharing());
            assert!(!panel.can_make());
            panel.data.mark_retired(id);
            panel.apply_retirements(cx);
            panel.update_markers(cx);
            assert!(panel.bound().is_none());
            assert!(panel.data.details.is_none());
            assert!(panel.local_disconnect("Fixture", cx).is_none());
            assert!(panel.local_disconnect("Other service", cx).is_some());
            assert!(panel.can_make());
            assert!(!panel.can_publish());
        })
        .unwrap();
}

#[gpui::test]
fn context_disconnect_distinguishes_followers_owners_and_unfollowed_cards(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    authenticate(window, owner(), cx);
    window
        .update(cx, |panel, native_window, cx| {
            panel.name = None;
            panel.data.can_retire = true;
            let row = Summary {
                instance_id: "a".repeat(32),
                revision: 1,
                name: "Shared".into(),
                minecraft: "1.21.1".into(),
                loader: None,
                loader_version: None,
                owner: friend(),
                mod_count: 0,
                artwork: None,
            };
            assert!(panel.catalog_disconnect(&row, cx).is_none());
            panel.installed.insert(
                "Fixture".into(),
                Binding {
                    schema: SCHEMA,
                    endpoint: panel.data.endpoint.clone(),
                    instance_id: row.instance_id.clone(),
                    owner: friend(),
                    revision: 1,
                    mods: vec![],
                    content: Default::default(),
                },
            );
            let action = panel.catalog_disconnect(&row, cx).unwrap();
            assert_eq!(action.label(true), "Stop following");
            assert_eq!(action.label(false), "Dejar de seguir");
            assert_eq!(
                panel.local_disconnect("Fixture", cx).unwrap().label(true),
                "Stop following"
            );
            let mut own = row.clone();
            own.owner = owner();
            assert_eq!(
                panel.catalog_disconnect(&own, cx).unwrap().label(true),
                "Stop sharing"
            );
            panel.installed.get_mut("Fixture").unwrap().owner = owner();
            assert_eq!(
                panel.local_disconnect("Fixture", cx).unwrap().label(true),
                "Stop sharing"
            );
            panel.data.all_rows = vec![own];
            panel.filter_catalog(cx);
            panel.open_catalog_menu(0, gpui::point(px(100.), px(100.)), native_window, cx);
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let disconnect = visual.debug_bounds("global-context-disconnect").unwrap();
    let delete = visual.debug_bounds("global-context-delete").unwrap();
    assert!(disconnect.bottom() <= delete.top());
    visual.simulate_click(disconnect.center(), Default::default());
    window
        .read_with(cx, |panel, _| {
            assert!(matches!(&panel.confirm,Some(Action::Disconnect(target)) if target.sharing()))
        })
        .unwrap();
}

#[tokio::test]
async fn stop_following_keeps_files_and_never_unlinks_a_different_publication() {
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    ServiceSettings {
        endpoint: "https://other.test/".into(),
    }
    .save(&store)
    .unwrap();
    for name in ["Fixture", "Other"] {
        store
            .create(&Instance::new(name.into(), "1.21.1".into()))
            .unwrap();
        let directory = store.directory(name).unwrap();
        std::fs::create_dir(directory.join("mods")).unwrap();
        std::fs::write(directory.join("mods/mod.jar"), b"keep this file").unwrap();
        let bound = Binding {
            schema: SCHEMA,
            endpoint: "https://global.test/".into(),
            instance_id: if name == "Fixture" {
                "a".repeat(32)
            } else {
                "b".repeat(32)
            },
            owner: friend(),
            revision: 1,
            mods: vec![],
            content: Default::default(),
        };
        std::fs::write(
            directory.join(".noxmera-global.json"),
            serde_json::to_vec(&bound).unwrap(),
        )
        .unwrap();
    }
    Disconnect {
        name: "Fixture".into(),
        id: "a".repeat(32),
        endpoint: "https://global.test/".into(),
        owner: friend().uuid,
        viewer: owner().uuid,
        local_names: vec!["Fixture".into(), "Other".into()],
    }
    .execute(store.clone())
    .await
    .unwrap();
    assert!(global::binding(&store, "Fixture").unwrap().is_none());
    assert!(global::binding(&store, "Other").unwrap().is_some());
    for name in ["Fixture", "Other"] {
        assert_eq!(
            std::fs::read(store.directory(name).unwrap().join("mods/mod.jar")).unwrap(),
            b"keep this file"
        );
    }
}

fn authenticate(
    window: gpui::WindowHandle<GlobalPanel>,
    actor: Identity,
    cx: &mut gpui::TestAppContext,
) {
    let (store, accounts) = window
        .update(cx, |panel, _, _| {
            panel.busy = true; // The fixture must never connect to a real service.
            (panel.store.clone(), panel.accounts.clone())
        })
        .unwrap();
    let account_store = noxmera_core::accounts::AccountStore::new(store.paths().clone());
    account_store
        .save(
            &noxmera_core::accounts::MinecraftProfile {
                uuid: actor.uuid,
                name: actor.name,
                skin_url: String::new(),
                access_token: "fixture-unused".into(),
                refresh_token: None,
            },
            &account_store.load().unwrap().revision,
        )
        .unwrap();
    accounts.update(cx, |accounts, cx| accounts.reload(cx));
    cx.run_until_parked();
    window
        .update(cx, |panel, _, _| {
            panel.busy = false;
            panel.account_dirty = false;
        })
        .unwrap();
}

#[gpui::test]
fn a_clock_two_minutes_off_explains_how_to_fix_it(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let _window = fixture(cx, temp.path());
    cx.update(|cx| {
        assert_eq!(clock_warning(None, cx), None);
        assert_eq!(clock_warning(Some(119), cx), None);
        assert_eq!(clock_warning(Some(-119), cx), None);
        cx.global_mut::<theme::Theme>().language = theme::Language::English;
        let behind = clock_warning(Some(100 * 60 + 20), cx).unwrap();
        assert!(behind.starts_with("Your computer's clock is 100 min behind. Turn on "));
        assert_eq!(
            behind.contains("Windows Settings"),
            cfg!(target_os = "windows"),
            "{behind}"
        );
        assert!(
            clock_warning(Some(-180), cx)
                .unwrap()
                .contains("3 min ahead")
        );
        cx.global_mut::<theme::Theme>().language = theme::Language::Spanish;
        assert!(
            clock_warning(Some(150), cx)
                .unwrap()
                .starts_with("El reloj de tu PC va 3 min atrasado")
        );
    });
}

#[gpui::test]
fn opening_check_holds_linked_copies_then_offers_update_and_launch(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    authenticate(window, owner(), cx);
    window
        .update(cx, |panel, _, cx| {
            panel.name = None;
            panel.opening = true;
            panel.data.all_rows = vec![Summary {
                instance_id: "0".repeat(32),
                revision: 2,
                name: "Pack".into(),
                minecraft: "1.21.1".into(),
                loader: None,
                loader_version: None,
                owner: friend(),
                mod_count: 0,
                artwork: None,
            }];
            panel.installed.insert(
                "Linked".into(),
                Binding {
                    schema: SCHEMA,
                    endpoint: panel.data.endpoint.clone(),
                    instance_id: "0".repeat(32),
                    owner: friend(),
                    revision: 1,
                    mods: vec![],
                    content: Default::default(),
                },
            );
            panel.update_markers(cx);
            // Only linked copies wait; the footer says so while they do.
            assert!(launch_gate::waiting("Linked", cx));
            assert!(!launch_gate::waiting("Local", cx));
            assert!(launch_gate::checking(cx));
            assert_eq!(
                launch_gate::launch_label("Linked", cx),
                "Actualizar y lanzar"
            );
            assert_eq!(launch_gate::launch_label("Local", cx), "Lanzar");
            panel.end_opening(cx);
            assert!(!launch_gate::waiting("Linked", cx));
            assert!(!launch_gate::checking(cx));
            assert!(launch_gate::needs_update("Linked", cx));
            // Later checks only move the dot: nothing waits again.
            panel.update_markers(cx);
            assert!(!launch_gate::waiting("Linked", cx));
            // Another account's copy is not offered as an update.
            panel.marker_account = Some("someone else".into());
            panel.publish_gate(cx);
            assert!(!launch_gate::needs_update("Linked", cx));
        })
        .unwrap();
}

#[gpui::test]
fn an_open_editor_keeps_its_global_view_until_refresh(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    window
        .update(cx, |panel, _, cx| {
            assert!(panel.name.is_some());
            panel.visible = true;
            panel.last_refresh = Some(Instant::now() - Duration::from_secs(3600));
            panel.data.members = vec![Member {
                uuid: friend().uuid,
                name: friend().name,
                role: Role::Follower,
                installed_revision: 1,
            }];
            panel.visible(false, cx);
            panel.visible(true, cx);
            assert!(!panel.busy, "Coming back to Global must not reload it");
            assert!(panel.data.details.is_some());
            assert!(panel.data.snapshot.is_some());
            assert_eq!(panel.data.members.len(), 1);
        })
        .unwrap();
}

#[gpui::test]
fn the_member_picker_lists_players_and_acts_on_the_chosen_one(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    window
        .update(cx, |panel, _, cx| {
            panel.data.members = vec![
                Member {
                    uuid: owner().uuid,
                    name: owner().name,
                    role: Role::Owner,
                    installed_revision: 1,
                },
                Member {
                    uuid: friend().uuid,
                    name: friend().name,
                    role: Role::Editor,
                    installed_revision: 5,
                },
            ];
            // The owner cannot be changed, so it is never offered.
            panel.selected_member = Some(owner().uuid);
            panel.sync_members(cx);
            assert!(panel.selected_member.is_none());
            assert_eq!(
                member_label(&panel.data.members[1], cx),
                "Friend | Editor | v5"
            );
            panel.selected_member = Some(friend().uuid);
            panel.sync_members(cx);
            assert_eq!(
                panel.selected_member().map(|member| member.role),
                Some(Role::Editor)
            );
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("global-members").is_some());
    // A player who leaves the instance is cleared from the picker.
    window
        .update(cx, |panel, _, cx| {
            panel.data.members.truncate(1);
            panel.sync_members(cx);
            assert!(panel.selected_member.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn editor_panels_never_publish_the_launch_gate(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    window
        .update(cx, |panel, _, cx| {
            assert!(panel.name.is_some());
            panel.opening = true;
            panel.installed.insert(
                "Fixture".into(),
                Binding {
                    schema: SCHEMA,
                    endpoint: panel.data.endpoint.clone(),
                    instance_id: "0".repeat(32),
                    owner: friend(),
                    revision: 1,
                    mods: vec![],
                    content: Default::default(),
                },
            );
            panel.publish_gate(cx);
            assert!(!launch_gate::waiting("Fixture", cx));
        })
        .unwrap();
}

#[gpui::test]
async fn catalog_context_menu_hides_locally_restores_cards_and_gates_administrator_deletion(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    authenticate(window, owner(), cx);
    window
        .update(cx, |panel, _, cx| {
            panel.name = None;
            panel.visible = false;
            panel.data.can_retire = true;
            panel.data.all_rows = (0..2)
                .map(|i| Summary {
                    instance_id: format!("{i:032x}"),
                    revision: 2,
                    name: format!("Pack {i}"),
                    minecraft: "1.21.1".into(),
                    loader: None,
                    loader_version: None,
                    owner: friend(),
                    mod_count: 0,
                    artwork: None,
                })
                .collect();
            panel.filter_catalog(cx);
            panel.installed.insert(
                "Fixture".into(),
                Binding {
                    schema: SCHEMA,
                    endpoint: panel.data.endpoint.clone(),
                    instance_id: "0".repeat(32),
                    owner: friend(),
                    revision: 1,
                    mods: vec![],
                    content: Default::default(),
                },
            );
            panel.update_markers(cx);
            assert_eq!(panel.pending_updates(cx), 1);
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let card = visual.debug_bounds("global-card-0").unwrap();
    visual.simulate_mouse_down(card.center(), gpui::MouseButton::Right, Default::default());
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("global-context-delete").is_some());
    let hide = visual.debug_bounds("global-context-hide").unwrap();
    visual.simulate_click(hide.center(), Default::default());
    // Tokio owns persistence; yield to its worker as well as GPUI's executor.
    cx.run_until_parked();
    let entity = window.root(cx).unwrap();
    cx.condition(&entity, |panel, _| !panel.busy).await;
    window
        .update(cx, |panel, native_window, cx| {
            assert_eq!(panel.data.rows.len(), 1);
            assert_eq!(panel.data.all_rows.len(), 2);
            assert!(panel.selected.is_none());
            panel.update_markers(cx);
            assert_eq!(
                panel.pending_updates(cx),
                1,
                "Hiding a card must not stop following updates"
            );
            assert!(
                global::hidden_instances(&panel.store, &panel.data.endpoint, &owner().uuid)
                    .unwrap()
                    .contains(&"0".repeat(32))
            );
            panel.show_hidden = true;
            panel.filter_catalog(cx);
            assert_eq!(panel.data.rows.len(), 2);
            panel.open_catalog_menu(0, gpui::point(px(890.), px(590.)), native_window, cx);
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let menu = visual.debug_bounds("global-context-menu").unwrap();
    assert!(menu.right() <= px(900.) && menu.bottom() <= px(600.));
    let delete = visual.debug_bounds("global-context-delete").unwrap();
    visual.simulate_click(delete.center(), Default::default());
    window.read_with(cx, |panel, _| {
        assert!(matches!(&panel.confirm, Some(Action::Retire(target)) if target.instance_id == "0".repeat(32) && target.owner == friend()));
    }).unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "escape");
    window
        .update(cx, |panel, native_window, cx| {
            assert!(panel.confirm.is_none());
            panel.open_catalog_menu(0, gpui::point(px(100.), px(100.)), native_window, cx);
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let unhide = visual.debug_bounds("global-context-hide").unwrap();
    visual.simulate_click(unhide.center(), Default::default());
    cx.condition(&entity, |panel, _| !panel.busy).await;
    window
        .update(cx, |panel, _, cx| {
            assert!(panel.data.hidden.is_empty());
            panel.show_hidden = false;
            panel.filter_catalog(cx);
            assert_eq!(panel.data.rows.len(), 2);
        })
        .unwrap();
    authenticate(
        window,
        Identity {
            name: owner().name,
            ..friend()
        },
        cx,
    );
    window
        .update(cx, |panel, native_window, cx| {
            // Even stale administrator data must not expose deletion after account switching.
            panel.open_catalog_menu(0, gpui::point(px(100.), px(100.)), native_window, cx);
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("global-context-delete")
            .is_none()
    );
    cx.simulate_keystrokes(window.into(), "escape");
    window
        .read_with(cx, |panel, _| assert!(panel.menu.is_none()))
        .unwrap();
}

#[test]
fn update_markers_require_a_newer_revision_of_the_same_owner_and_service() {
    let mut bound = Binding {
        schema: SCHEMA,
        endpoint: "https://global.test/".into(),
        instance_id: "a".repeat(32),
        owner: owner(),
        revision: 1,
        mods: vec![],
        content: Default::default(),
    };
    let row = Summary {
        instance_id: bound.instance_id.clone(),
        revision: 2,
        name: "Summer".into(),
        minecraft: "1.21.1".into(),
        loader: None,
        loader_version: None,
        owner: owner(),
        mod_count: 0,
        artwork: None,
    };
    let rows = vec![row.clone()];
    assert!(update_available(
        &bound,
        &rows,
        "https://global.test",
        Some(&friend().uuid)
    ));
    assert!(update_available(
        &bound,
        &rows,
        "https://global.test/",
        Some(&owner().uuid)
    ));
    assert!(!update_available(
        &bound,
        &rows,
        "https://global.test/",
        None
    ));
    assert!(!update_available(
        &bound,
        &rows,
        "https://other.test/",
        Some(&friend().uuid)
    ));
    assert!(!update_available(
        &bound,
        &[],
        "https://global.test/",
        Some(&friend().uuid)
    ));
    let mut changed = row;
    changed.owner = friend();
    assert!(!update_available(
        &bound,
        &[changed],
        "https://global.test/",
        Some(&friend().uuid)
    ));
    let outdated = bound.clone();
    bound.revision = 2;
    assert!(!update_available(
        &bound,
        &rows,
        "https://global.test/",
        Some(&friend().uuid)
    ));
    assert!(
        update_available(
            &outdated,
            &rows,
            "https://global.test/",
            Some(&friend().uuid)
        ),
        "another installed copy still needs the update"
    );
    bound.revision = 3;
    assert!(!update_available(
        &bound,
        &rows,
        "https://global.test/",
        Some(&friend().uuid)
    ));
}

#[gpui::test]
fn yellow_update_dot_fits_the_corner_and_disappears_when_current(cx: &mut gpui::TestAppContext) {
    struct Card(bool);
    impl Render for Card {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size(px(140.))
                .when(self.0, |card| card.child(update_dot(cx)))
        }
    }
    let temp = tempfile::tempdir().unwrap();
    cx.update(|cx| cx.set_global(theme::Theme::default_at(temp.path())));
    let window = cx.open_window(gpui::size(px(140.), px(140.)), |_, _| Card(true));
    for size in [
        gpui::size(px(140.), px(140.)),
        gpui::size(px(900.), px(600.)),
    ] {
        gpui::VisualTestContext::from_window(window.into(), cx).simulate_resize(size);
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let dot = gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("global-update-dot")
            .unwrap();
        assert_eq!(dot.size, gpui::size(px(10.), px(10.)));
        assert_eq!(dot.right(), px(132.));
        assert_eq!(dot.top(), px(8.));
    }
    window
        .update(cx, |card, _, cx| {
            card.0 = false;
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("global-update-dot")
            .is_none()
    );
}

#[gpui::test]
fn local_marker_snapshot_tracks_duplicate_copies_and_unfollowing(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    store
        .create(&Instance::new("Copy".into(), "1.21.1".into()))
        .unwrap();
    let mut binding = Binding {
        schema: SCHEMA,
        endpoint: "https://global.test/".into(),
        instance_id: "a".repeat(32),
        owner: owner(),
        revision: 1,
        mods: vec![],
        content: Default::default(),
    };
    for (name, revision) in [("Fixture", 1), ("Copy", 2)] {
        binding.mods = vec![ModFile {
            name: "fixture.jar".into(),
            size: 1,
            sha1: "a".repeat(40),
            sha256: "b".repeat(64),
            chunks: vec![Chunk {
                sha256: "b".repeat(64),
                size: 1,
            }],
        }];
        binding.revision = revision;
        std::fs::write(
            store.directory(name).unwrap().join(".noxmera-global.json"),
            serde_json::to_vec(&binding).unwrap(),
        )
        .unwrap();
    }
    window
        .update(cx, |panel, _, cx| {
            panel.reload_bindings(vec!["Fixture".into(), "Copy".into()], cx)
        })
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |panel, cx| {
            assert_eq!(panel.installed.len(), 2);
            assert_eq!(panel.installed["Fixture"].revision, 1);
            assert_eq!(panel.installed["Copy"].revision, 2);
            assert!(
                panel.installed.values().all(|bound| bound.mods.is_empty()),
                "update markers must not retain mod inventories"
            );
            assert_eq!(
                panel.pending_updates(cx),
                0,
                "signing out never shows stale badges"
            );
        })
        .unwrap();
    global::stop_following(&store, "Fixture").unwrap();
    window
        .update(cx, |panel, _, cx| {
            panel.reload_bindings(vec!["Fixture".into(), "Copy".into()], cx)
        })
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |panel, _| {
            assert_eq!(panel.installed.len(), 1);
            assert!(panel.installed.contains_key("Copy"));
            assert!(!panel.installed.contains_key("Fixture"));
        })
        .unwrap();
}

#[gpui::test]
fn owner_sees_editor_update_after_reopening_and_only_outdated_copies_are_marked(
    cx: &mut gpui::TestAppContext,
) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(temp.path()));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let runtime = NetworkRuntime::new().unwrap();
    let account_store = noxmera_core::accounts::AccountStore::new(store.paths().clone());
    account_store
        .save(
            &noxmera_core::accounts::MinecraftProfile {
                name: owner().name,
                uuid: owner().uuid,
                skin_url: String::new(),
                access_token: "fixture-unused".into(),
                refresh_token: None,
            },
            &account_store.load().unwrap().revision,
        )
        .unwrap();
    let accounts = cx.new(|cx| Accounts::fixture(account_store, runtime.clone(), cx));
    accounts.update(cx, |accounts, cx| accounts.reload(cx));
    cx.run_until_parked();
    assert_eq!(
        accounts.read_with(cx, |accounts, _| accounts.uuid().map(str::to_owned)),
        Some(owner().uuid)
    );
    let id = "a".repeat(32);
    let mut binding = Binding {
        schema: SCHEMA,
        endpoint: "https://global.test/".into(),
        instance_id: id.clone(),
        owner: owner(),
        revision: 1,
        mods: vec![],
        content: Default::default(),
    };
    for (name, revision) in [("Owner copy", 1), ("Current copy", 2)] {
        store
            .create(&Instance::new(name.into(), "1.21.1".into()))
            .unwrap();
        binding.revision = revision;
        std::fs::write(
            store.directory(name).unwrap().join(".noxmera-global.json"),
            serde_json::to_vec(&binding).unwrap(),
        )
        .unwrap();
    }
    let row = Summary {
        instance_id: id.clone(),
        revision: 2,
        name: "Summer".into(),
        minecraft: "1.21.1".into(),
        loader: None,
        loader_version: None,
        owner: owner(),
        mod_count: 1,
        artwork: None,
    };
    // The owner's local receipt survives closing/reopening. An editor's publication
    // changes the catalog revision while preserving the original owner identity.
    for reopen in 0..2 {
        let window = cx.open_window(gpui::size(px(900.), px(600.)), |_, cx| {
            let mut panel = GlobalPanel::fixture(
                store.clone(),
                GameLauncher::default(),
                runtime.clone(),
                accounts.clone(),
                None,
                cx,
            );
            panel.data.endpoint = binding.endpoint.clone();
            panel.data.rows = vec![row.clone()];
            panel.data.identity = Some(owner());
            panel.reload_bindings(vec!["Owner copy".into(), "Current copy".into()], cx);
            panel
        });
        cx.run_until_parked();
        window
            .read_with(cx, |panel, cx| {
                assert!(panel.needs_update("Owner copy", cx));
                assert!(!panel.needs_update("Current copy", cx));
                assert_eq!(panel.pending_updates(cx), 1);
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(window.into(), cx)
                .debug_bounds("global-update-dot")
                .is_some()
        );
        if reopen == 1 {
            std::fs::write(
                store
                    .directory("Owner copy")
                    .unwrap()
                    .join(".noxmera-global.json"),
                serde_json::to_vec(&binding).unwrap(),
            )
            .unwrap();
            window
                .update(cx, |panel, _, cx| {
                    panel.reload_bindings(vec!["Owner copy".into(), "Current copy".into()], cx)
                })
                .unwrap();
            cx.run_until_parked();
            window
                .read_with(cx, |panel, cx| assert_eq!(panel.pending_updates(cx), 0))
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            assert!(
                gpui::VisualTestContext::from_window(window.into(), cx)
                    .debug_bounds("global-update-dot")
                    .is_none()
            );
        }
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}
fn fixture(
    cx: &mut gpui::TestAppContext,
    root: &std::path::Path,
) -> gpui::WindowHandle<GlobalPanel> {
    cx.executor().allow_parking();
    let store = InstanceStore::new(LauncherPaths::new(root));
    store
        .create(&Instance::new("Fixture".into(), "1.21.1".into()))
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let runtime = NetworkRuntime::new().unwrap();
    let accounts = cx.new(|cx| {
        Accounts::fixture(
            noxmera_core::accounts::AccountStore::new(store.paths().clone()),
            runtime.clone(),
            cx,
        )
    });
    cx.open_window(gpui::size(px(900.), px(600.)), |_, cx| {
        let mut panel = GlobalPanel::fixture(
            store.clone(),
            GameLauncher::default(),
            runtime,
            accounts,
            Some("Fixture".into()),
            cx,
        );
        // Presentation fixtures need no real account, credentials or service.
        let snapshot = global::snapshot(&store, "Fixture", &DownloadControl::default()).unwrap();
        let access = Access {
            schema: SCHEMA,
            instance_id: snapshot.manifest.instance_id.clone(),
            revision: 1,
            owner: owner(),
            editors: Default::default(),
            blocked: Default::default(),
        };
        panel.data = Data {
            details: Some(Details {
                manifest: snapshot.manifest.clone(),
                access,
            }),
            snapshot: Some(snapshot),
            identity: Some(owner()),
            status: Some(ServiceStatus {
                schema: SCHEMA,
                publisher_uuid: owner().uuid,
                repository: "owner/downloads".into(),
            }),
            endpoint: "https://global.test/".into(),
            ..Default::default()
        };
        panel
    })
}
fn modified(panel: &mut GlobalPanel) {
    panel
        .data
        .snapshot
        .as_mut()
        .unwrap()
        .manifest
        .mods
        .push(ModFile {
            name: "fixture.jar".into(),
            size: 1,
            sha1: "a".repeat(40),
            sha256: "b".repeat(64),
            chunks: vec![Chunk {
                sha256: "b".repeat(64),
                size: 1,
            }],
        });
    panel.data.changes = global::publish_changes(
        &panel.data.snapshot.as_ref().unwrap().manifest,
        panel.data.details.as_ref().map(|d| &d.manifest),
    );
}

#[gpui::test]
fn content_service_warning_requires_a_confirmed_unsupported_service(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let view = fixture(cx, temp.path());
    for supported in [None, Some(false), Some(true)] {
        view.update(cx, |panel, _, cx| {
            panel.data.content_supported = supported;
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        assert_eq!(
            visual.debug_bounds("global-content-unsupported").is_some(),
            supported == Some(false)
        );
    }
}

#[gpui::test]
fn modpack_files_require_service_support_or_explicit_deselection(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let view = fixture(cx, temp.path());
    view.update(cx, |panel, _, cx| {
        modified(panel);
        panel.data.changes.push(global::PublishChange {
            key: "kubejs/startup_scripts/main.js".into(),
            kind: global::ChangeKind::Added,
        });
        panel.data.pack_supported = Some(false);
        assert!(!panel.can_make());
        assert!(!panel.can_publish());
        assert!(
            !panel
                .effective_exclusions()
                .contains("kubejs/startup_scripts/main.js")
        );
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let bounds = visual.debug_bounds("global-change-1").unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    view.update(cx, |panel, _, cx| {
        assert!(panel.pack_selection_supported());
        assert!(panel.can_make());
        panel.publish_excluded = None;
        panel.data.pack_supported = Some(true);
        assert!(panel.pack_selection_supported());
        assert!(panel.can_make());
        cx.notify();
    })
    .unwrap();
}

#[gpui::test]
fn change_checkboxes_keep_selection_across_refresh_and_follow_publish_permissions(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let view = fixture(cx, temp.path());
    view.update(cx, |panel, _, cx| {
        modified(panel);
        panel.data.content_supported = Some(true);
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let bounds = visual.debug_bounds("global-change-0").unwrap();
    assert!(bounds.size.height >= px(28.));
    visual.simulate_click(bounds.center(), Default::default());
    view.update(cx, |panel, _, cx| {
        assert!(panel.effective_exclusions().contains("mods/fixture.jar"));
        assert!(!panel.has_selected_changes());
        assert!(!panel.can_publish());
        // Refresh replaces the scanned data, retaining the current draft.
        panel.data.changes = global::publish_changes(
            &panel.data.snapshot.as_ref().unwrap().manifest,
            panel.data.details.as_ref().map(|d| &d.manifest),
        );
        assert!(!panel.has_selected_changes());
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let bounds = visual.debug_bounds("global-change-0").unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    view.update(cx, |panel, _, cx| {
        assert!(panel.can_publish());
        panel.data.identity = Some(friend());
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let bounds = visual.debug_bounds("global-change-0").unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    view.read_with(cx, |panel, _| {
        assert!(!panel.effective_exclusions().contains("mods/fixture.jar"));
        assert!(!panel.can_publish());
    })
    .unwrap();
}

#[gpui::test]
fn changes_are_grouped_and_configs_start_unchecked_after_the_first_publication(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let view = fixture(cx, temp.path());
    view.update(cx, |panel, _, cx| {
        modified(panel);
        panel.data.content_supported = Some(true);
        panel.data.pack_supported = Some(true);
        for key in [
            "config/b.toml",
            "config/a.json5",
            "kubejs/server_scripts/x.js",
        ] {
            panel.data.changes.push(global::PublishChange {
                key: key.into(),
                kind: global::ChangeKind::Modified,
            });
        }
        panel.data.changes.sort_by(|a, b| {
            global::ChangeCategory::of(&a.key)
                .cmp(&global::ChangeCategory::of(&b.key))
                .then_with(|| a.key.cmp(&b.key))
        });
        let excluded = panel.effective_exclusions();
        assert!(excluded.contains("config/a.json5") && excluded.contains("config/b.toml"));
        assert!(!excluded.contains("mods/fixture.jar"));
        assert!(!excluded.contains("kubejs/server_scripts/x.js"));
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    // Rows: Mods header, jar, Configuration header (position 2), two configs,
    // Scripts header, script.
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let group = visual.debug_bounds("global-change-group-2").unwrap();
    visual.simulate_click(group.center(), Default::default());
    view.update(cx, |panel, _, cx| {
        let excluded = panel.effective_exclusions();
        assert!(!excluded.contains("config/a.json5") && !excluded.contains("config/b.toml"));
        // A refresh keeps the user's choice.
        assert!(panel.publish_opted_in.contains("config/a.json5"));
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let group = visual.debug_bounds("global-change-group-2").unwrap();
    visual.simulate_click(group.center(), Default::default());
    view.read_with(cx, |panel, _| {
        assert!(panel.effective_exclusions().contains("config/a.json5"));
    })
    .unwrap();
    // Folding hides the group's rows (the change with index 1 is a config).
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let fold = visual.debug_bounds("global-change-group-fold-2").unwrap();
    visual.simulate_click(fold.center(), Default::default());
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    assert!(visual.debug_bounds("global-change-1").is_none());
    assert!(visual.debug_bounds("global-change-0").is_some());
    // The first publication shares the pack's configuration: checked.
    view.update(cx, |panel, _, _| {
        panel.publish_excluded = None;
        panel.publish_opted_in.clear();
        panel.data.details = None;
        assert!(!panel.effective_exclusions().contains("config/a.json5"));
    })
    .unwrap();
}

#[gpui::test]
fn cached_navigation_and_transfer_bar_keep_cancel_on_the_right(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    let now = Instant::now();
    window
        .update(cx, |panel, _, cx| {
            panel.name = None;
            panel.visible = false;
            panel.last_refresh = Some(now);
            assert!(!panel.needs_refresh(now + Duration::from_secs(59)));
            assert!(panel.needs_refresh(now + Duration::from_secs(61)));
            panel.invalidate_catalog();
            assert!(
                panel.needs_refresh(now),
                "editor changes invalidate the catalog cache"
            );
            panel.last_refresh = Some(now);
            panel.visible(true, cx);
            assert!(
                !panel.busy,
                "Returning to a fresh catalog must not issue a request"
            );
            panel.visible(true, cx);
            assert!(!panel.busy);
            panel.busy = true;
            panel.control = Some(DownloadControl::default());
            panel.progress = Some(global::ProgressUpdate {
                message: "Uploading mods".into(),
                bytes: Some((25, 100)),
            });
            cx.notify();
        })
        .unwrap();
    for size in [
        gpui::size(px(900.), px(600.)),
        gpui::size(px(420.), px(400.)),
        gpui::size(px(620.), px(280.)),
    ] {
        gpui::VisualTestContext::from_window(window.into(), cx).simulate_resize(size);
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let bar = visual.debug_bounds("global-progress-bar").unwrap();
        let cancel = visual.debug_bounds("global-abort").unwrap();
        assert!(bar.size.width > px(20.));
        assert!(cancel.left() > bar.right());
        assert!((bar.center().y - cancel.center().y).abs() < px(2.));
    }
    window
        .update(cx, |panel, _, cx| {
            // Unknown totals still draw the bar (the shared one slides by itself).
            panel.progress = Some("Connecting…".into());
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("global-progress-bar")
            .is_some()
    );
    window
        .update(cx, |panel, _, cx| {
            panel.visible(false, cx);
            panel.control.as_ref().unwrap().abort();
            assert!(panel.control.as_ref().unwrap().is_aborted());
        })
        .unwrap();
}

#[gpui::test]
fn cards_select_downloads_updates_and_release_hidden_images(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    window
        .update(cx, |panel, _, _| {
            panel.name = None;
            panel.visible = false;
            panel.data.rows = (0..30)
                .map(|i| Summary {
                    instance_id: format!("{i:032x}"),
                    revision: 2,
                    name: format!("Pack {i}"),
                    minecraft: "1.21.1".into(),
                    loader: Some("fabric".into()),
                    loader_version: Some("0.16.10".into()),
                    owner: owner(),
                    mod_count: 10,
                    artwork: None,
                })
                .collect();
            panel.selected = Some(0);
            assert!(matches!(panel.catalog_action(), Some(Action::Install(_))));
            panel
                .data
                .local
                .insert(format!("{:032x}", 0), ("Local".into(), 1));
            assert!(matches!(
                panel.catalog_action(),
                Some(Action::UpdateLocal(_))
            ));
            panel.data.local.get_mut(&format!("{:032x}", 0)).unwrap().1 = 2;
            assert!(panel.catalog_action().is_none());
        })
        .unwrap();
    for size in [
        gpui::size(px(900.), px(600.)),
        gpui::size(px(720.), px(480.)),
    ] {
        let visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(size);
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let card = visual.debug_bounds("global-card-0").unwrap();
        assert_eq!(card.size.width, px(140.));
        assert_eq!(card.size.height, px(140.));
    }
    window
        .update(cx, |panel, _, cx| {
            panel.thumbnails.insert(
                0,
                Arc::new(gpui::RenderImage::new([image::Frame::new(
                    image::RgbaImage::new(72, 72),
                )])),
            );
            panel.visible(false, cx);
            assert!(panel.thumbnails.is_empty());
            assert!(panel.icon_control.is_aborted());
            // OP grants creation only; a granted publisher still cannot edit another pack.
            panel.data.identity = Some(friend());
            panel.name = Some("Fixture".into());
            panel.data.capabilities.can_publish = true;
            assert!(panel.can_make());
            assert!(!panel.can_publish());
        })
        .unwrap();
}

#[gpui::test]
fn publication_controls_follow_owner_editor_follower_and_instance_blacklist(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    window
        .update(cx, |panel, _, _| {
            assert!(panel.can_make());
            assert!(!panel.can_publish());
            modified(panel);
            assert!(panel.can_publish());
            panel.data.identity = Some(friend());
            assert!(!panel.can_make());
            assert!(!panel.can_publish());
            panel
                .data
                .details
                .as_mut()
                .unwrap()
                .access
                .editors
                .insert(friend().uuid, friend().name);
            assert!(panel.can_publish());
            panel
                .data
                .details
                .as_mut()
                .unwrap()
                .access
                .blocked
                .insert(friend().uuid);
            assert!(!panel.can_publish());
            panel.data.details.as_mut().unwrap().access.instance_id = "a".repeat(32);
            // A different instance never inherits this panel's publishing controls.
            assert!(!panel.can_publish());
        })
        .unwrap();
}

#[gpui::test]
fn confirmation_focus_escape_and_layout_work_at_normal_narrow_and_low_sizes(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let view = fixture(cx, temp.path());
    view.update(cx, |panel, _, _| {
        modified(panel);
        panel.data.members = (0..8)
            .map(|_| Member {
                uuid: friend().uuid,
                name: friend().name,
                role: Role::Follower,
                installed_revision: 1,
            })
            .collect();
    })
    .unwrap();
    for size in [
        gpui::size(px(900.), px(600.)),
        gpui::size(px(420.), px(500.)),
        gpui::size(px(620.), px(280.)),
    ] {
        gpui::VisualTestContext::from_window(view.into(), cx).simulate_resize(size);
        view.update(cx, |panel, _, cx| {
            panel.request(Action::Role(friend(), Role::Blocked), cx)
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        view.update(cx, |panel, window, _| {
            assert!(panel.dialog_focus.is_focused(window))
        })
        .unwrap();
        let bounds = gpui::VisualTestContext::from_window(view.into(), cx)
            .debug_bounds("global-dialog")
            .unwrap();
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= size.width,
            "{bounds:?} at {size:?}"
        );
        assert!(
            bounds.top() >= px(0.) && bounds.bottom() <= size.height,
            "{bounds:?} at {size:?}"
        );
        cx.simulate_keystrokes(view.into(), "escape");
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        view.update(cx, |panel, window, _| {
            assert!(panel.confirm.is_none());
            assert!(panel.focus.is_focused(window));
            assert_eq!(panel.data.members.len(), 8);
        })
        .unwrap();
    }
}

#[gpui::test]
fn a_changed_default_server_alone_can_be_committed(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let window = fixture(cx, temp.path());
    window
        .update(cx, |panel, _, _| {
            let details = panel.data.details.as_ref().unwrap();
            let bound = Binding {
                schema: SCHEMA,
                endpoint: panel.data.endpoint.clone(),
                instance_id: details.manifest.instance_id.clone(),
                owner: details.access.owner.clone(),
                revision: details.manifest.revision,
                mods: vec![],
                content: Default::default(),
            };
            panel.data.bound = Some(bound.clone());
            panel.data.snapshot.as_mut().unwrap().binding = Some(bound);
            assert!(!panel.can_publish());
            panel.default_server = Some(Some("play.example.test".into()));
            assert!(panel.default_server_changed());
            assert!(panel.can_publish());
            assert_eq!(
                panel.effective_default_server().as_deref(),
                Some("play.example.test")
            );
            panel.default_server = Some(None);
            assert!(!panel.default_server_changed(), "Nothing was published");
        })
        .unwrap();
    // The owner view with the default server field draws without errors.
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}

#[gpui::test]
fn a_newer_loader_is_listed_and_publishable_on_its_own(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let view = fixture(cx, temp.path());
    view.update(cx, |panel, _, cx| {
        for (manifest, version) in [
            (
                &mut panel.data.snapshot.as_mut().unwrap().manifest,
                "0.20.1",
            ),
            (&mut panel.data.details.as_mut().unwrap().manifest, "0.19.5"),
        ] {
            manifest.loader = Some("fabric".into());
            manifest.loader_version = Some(version.into());
        }
        panel.data.changes = global::publish_changes(
            &panel.data.snapshot.as_ref().unwrap().manifest,
            panel.data.details.as_ref().map(|d| &d.manifest),
        );
        assert_eq!(panel.data.changes[0].key, global::LOADER);
        assert_eq!(
            panel.loader_change_label().as_deref(),
            Some("Fabric Loader 0.19.5 → 0.20.1")
        );
        // It is not a modpack file: services without those still take it.
        panel.data.pack_supported = Some(false);
        assert!(panel.pack_selection_supported());
        assert!(panel.has_selected_changes());
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    assert!(visual.debug_bounds("global-change-0").is_some());
}
