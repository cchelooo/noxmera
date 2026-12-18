use super::*;
pub(super) fn fixture(
    cx: &mut gpui::TestAppContext,
    root: &std::path::Path,
    loader: Option<&str>,
) -> gpui::WindowHandle<InstanceEditor> {
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root));
    let mut instance = noxmera_core::Instance::new("Fixture".into(), "1.21.1".into());
    instance.loader = loader.map(str::to_owned);
    store.create(&instance).unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let runtime = NetworkRuntime::new().unwrap();
    let accounts = cx.new(|cx| {
        crate::accounts::Accounts::fixture(
            noxmera_core::accounts::AccountStore::new(noxmera_core::LauncherPaths::new(root)),
            runtime.clone(),
            cx,
        )
    });
    cx.open_window(gpui::size(px(720.), px(440.)), |_, cx| {
        InstanceEditor::new(
            "Fixture".into(),
            store,
            GameLauncher::default(),
            runtime,
            accounts,
            cx,
        )
    })
}
#[gpui::test]
fn modpack_update_button_uses_the_existing_mods_footer(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            this.section = Section::Mods;
            cx.notify();
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(px(650.), px(420.)));
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let reference = ["mods-table", "mods-actions", "mods-search", "editor-launch"]
        .map(|id| visual.debug_bounds(id).unwrap());
    assert!(visual.debug_bounds("check-modpack-update").is_none());

    window
        .update(cx, |this, _, cx| {
            let instance = &mut this.editor.as_mut().unwrap().document.instance;
            instance.modpack_provider = Some("modrinth".into());
            instance.modpack_id = Some("pack".into());
            instance.modpack_version = Some("release".into());
            instance.extra.insert(
                "noxmeraModpack".into(),
                serde_json::json!({
                    "schema": 1, "project": "pack", "release": "release", "fileInventory": 1
                }),
            );
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let current = ["mods-table", "mods-actions", "mods-search", "editor-launch"]
        .map(|id| visual.debug_bounds(id).unwrap());
    assert_eq!(current, reference);
    let button = visual.debug_bounds("check-modpack-update").unwrap();
    assert_eq!(button.top(), current[2].top());
    assert_eq!(button.bottom(), current[2].bottom());
    assert_eq!(button.right(), current[2].right());
    assert!(button.left() > current[2].left());
}
#[gpui::test]
async fn personal_sync_is_in_general_for_every_loader_and_preserves_the_settings_draft(
    cx: &mut gpui::TestAppContext,
) {
    cx.executor().allow_parking();
    for loader in [None, Some("fabric"), Some("forge"), Some("neoforge")] {
        let root = tempfile::tempdir().unwrap();
        let view = fixture(cx, root.path(), loader);
        cx.run_until_parked();
        if loader == Some("forge") {
            std::fs::write(root.path().join("sodium-settings.json"), b"broken profile").unwrap();
        }
        view.update(cx, |this, _, _| {
            this.section = Section::Settings;
            this.settings_page = SettingsPage::General;
            this.editor.as_mut().unwrap().draft.max_memory = Some(6144);
            assert!(this.global.is_none());
        })
        .unwrap();
        for width in [980., 640.] {
            gpui::VisualTestContext::from_window(view.into(), cx)
                .simulate_resize(gpui::size(px(width), px(600.)));
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
            let name = visual.debug_bounds("editor-instance-name").unwrap();
            let sync = visual.debug_bounds("editor-personal-sync").unwrap();
            assert!(sync.right() <= px(width));
            assert!(sync.left() >= name.right());
            assert!((sync.center().y - name.center().y).abs() < px(2.));
            visual.simulate_click(sync.center(), Default::default());
            assert!(cx.has_pending_prompt());
            let cancel = cx.update(|cx| crate::i18n::text(cx, "Cancelar").to_string());
            cx.simulate_prompt_answer(&cancel);
            cx.run_until_parked();
        }
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let sync = visual.debug_bounds("editor-personal-sync").unwrap();
        visual.simulate_click(sync.center(), Default::default());
        let apply = cx.update(|cx| {
            if crate::i18n::is_english(cx) {
                "Apply"
            } else {
                "Aplicar"
            }
        });
        cx.simulate_prompt_answer(apply);
        let entity = view.root(cx).unwrap();
        cx.condition(&entity, |this, _| !this.busy && !this.sync_prompt)
            .await;
        view.update(cx, |this, _, _| {
            assert_eq!(this.editor.as_ref().unwrap().draft.max_memory, Some(6144));
            if loader == Some("forge") {
                assert!(this.sync_report.as_ref().unwrap().contains("Sodium:"));
                assert!(this.message.as_ref().unwrap().contains('9'));
            } else {
                assert!(this.message.as_ref().unwrap().contains("10"));
            }
            assert!(
                !this
                    .store
                    .directory("Fixture")
                    .unwrap()
                    .join("options.txt")
                    .exists()
            );
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let report = gpui::VisualTestContext::from_window(view.into(), cx)
            .debug_bounds("editor-sync-report")
            .unwrap();
        assert!(
            report.size.height > px(20.),
            "The full report wraps inside General"
        );
        view.update(cx, |this, _, _| this.settings_page = SettingsPage::Java)
            .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(view.into(), cx)
                .debug_bounds("editor-personal-sync")
                .is_none()
        );
        cx.update_window(view.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}
#[gpui::test]
fn the_list_on_screen_follows_its_folder(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let folder = store.directory("Fixture").unwrap().join("resourcepacks");
    std::fs::create_dir_all(&folder).unwrap();
    let tick = |cx: &mut gpui::TestAppContext| {
        for _ in 0..3 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(500));
            cx.run_until_parked();
        }
    };
    let total = |cx: &mut gpui::TestAppContext| {
        view.read_with(cx, |this, cx| {
            this.resources.as_ref().unwrap().read(cx).list_total()
        })
        .unwrap()
    };
    // Nobody looks at it yet.
    std::fs::write(folder.join("a.zip"), b"a").unwrap();
    tick(cx);
    view.update(cx, |this, window, cx| {
        this.open_section(Section::Resources, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(total(cx), 1);
    tick(cx);
    std::fs::write(folder.join("b.zip"), b"b").unwrap();
    tick(cx);
    assert_eq!(total(cx), 2, "added from outside");
    std::fs::remove_file(folder.join("a.zip")).unwrap();
    tick(cx);
    assert_eq!(total(cx), 1, "deleted from outside");
}
#[gpui::test]
fn game_buttons_stay_fixed_across_tabs_selection_messages_languages_and_sizes(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let view = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    cx.update(crate::ui::list_search::init);
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mods = store.directory("Fixture").unwrap().join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(
        mods.join("example.jar"),
        b"metadata warning remains in the detail panel",
    )
    .unwrap();
    view.update(cx, |this, _, cx| {
        this.mods
            .update(cx, |manager, cx| manager.refresh_current(cx));
        this.resources = Some(cx.new(|cx| {
            ModManager::for_content(
                this.store.clone(),
                this.name.clone(),
                this.game.clone(),
                this.runtime.clone(),
                noxmera_core::content::ContentKind::ResourcePack,
                cx,
            )
            .with_shared_search()
        }));
        this.shaders = Some(cx.new(|cx| {
            ModManager::for_content(
                this.store.clone(),
                this.name.clone(),
                this.game.clone(),
                this.runtime.clone(),
                noxmera_core::content::ContentKind::Shader,
                cx,
            )
            .with_shared_search()
        }));
        this.worlds = Some(cx.new(|cx| {
            crate::worlds::WorldManager::new(
                this.store.clone(),
                this.name.clone(),
                this.game.clone(),
                this.runtime.clone(),
                cx,
            )
            .with_shared_search()
        }));
        this.servers = Some(cx.new(|cx| {
            crate::servers::Servers::new(
                this.store.clone(),
                this.name.clone(),
                this.game.clone(),
                cx,
            )
            .with_shared_search()
        }));
        this.screenshots = Some(cx.new(|cx| {
            crate::screenshots::Screenshots::new(this.store.clone(), this.name.clone(), cx)
                .with_shared_search()
        }));
    })
    .unwrap();
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    for language in [theme::Language::English, theme::Language::Spanish] {
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
        for (width, height) in [(960., 640.), (650., 420.)] {
            visual.simulate_resize(gpui::size(px(width), px(height)));
            let mut reference = None;
            let mut search_reference = None;
            for section in [
                Section::Console,
                Section::Mods,
                Section::Resources,
                Section::Shaders,
                Section::Worlds,
                Section::Servers,
                Section::Global,
                Section::Screenshots,
                Section::Settings,
            ] {
                view.update(cx, |this, _, cx| {
                    this.section = section;
                    this.message = Some("Status message ".repeat(100));
                    cx.notify();
                })
                .unwrap();
                cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
                let launch = visual.debug_bounds("editor-launch").unwrap();
                let kill = visual.debug_bounds("editor-kill").unwrap();
                let close = visual.debug_bounds("editor-close").unwrap();
                let played = visual.debug_bounds("editor-played").unwrap();

                let search = match section {
                    Section::Mods | Section::Resources | Section::Shaders => {
                        visual.debug_bounds("mods-search")
                    }
                    Section::Worlds => visual.debug_bounds("worlds-search"),
                    Section::Servers => visual.debug_bounds("servers-search"),
                    Section::Screenshots => visual.debug_bounds("screenshots-search"),
                    _ => None,
                };
                if let Some(search) = search {
                    assert_eq!(search.top(), launch.top());
                    assert_eq!(search.size.height, px(crate::ui::button::COMPACT_HEIGHT));
                    assert!(search.right() <= launch.left());
                    if matches!(
                        section,
                        Section::Mods | Section::Resources | Section::Shaders
                    ) {
                        let table = visual.debug_bounds("mods-table").unwrap();
                        assert_eq!(search.left(), table.left());
                        assert_eq!(search.right(), table.right());
                    }
                    if let Some(expected) = search_reference {
                        assert_eq!(search, expected);
                    } else {
                        search_reference = Some(search);
                    }
                }

                assert_eq!(launch.size.height, px(crate::ui::button::COMPACT_HEIGHT));
                assert_eq!(launch.top(), kill.top());
                assert_eq!(launch.top(), close.top());
                assert_eq!(close.bottom(), px(height - 16.));
                let columns = view.read_with(cx, |this, _| this.columns).unwrap();
                assert!(played.right() <= px(columns.navigation));
                assert!(launch.left() >= px(columns.navigation));
                assert!(close.right() <= px(width - 16.));
                let current = (launch, kill, close);
                if let Some(reference) = reference {
                    assert_eq!(current, reference);
                } else {
                    reference = Some(current);
                }
            }
            view.update(cx, |this, window, cx| {
                this.section = Section::Mods;
                this.message = None;
                this.mods.update(cx, |manager, cx| {
                    manager.select_all(&crate::ui::list_search::SelectAll, window, cx)
                });
                cx.notify();
            })
            .unwrap();
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let table = visual.debug_bounds("mods-table").unwrap();
            let detail = visual.debug_bounds("mods-details").unwrap();
            let search = visual.debug_bounds("mods-search").unwrap();
            assert_eq!(
                detail.top() - table.bottom(),
                search.top() - detail.bottom()
            );
            assert_eq!(search.top() - detail.bottom(), px(8.));
            view.update(cx, |this, window, cx| {
                this.section = Section::Mods;
                this.mods.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            })
            .unwrap();
            cx.update_window(view.into(), |_, window, cx| {
                window.activate_window();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.simulate_keystrokes(
                view.into(),
                if cfg!(target_os = "macos") {
                    "cmd-a"
                } else {
                    "ctrl-a"
                },
            );
            cx.run_until_parked();
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            assert!(visual.debug_bounds("mods-details").is_some());
            assert_eq!(
                visual.debug_bounds("editor-launch").unwrap(),
                reference.unwrap().0
            );
            view.update(cx, |this, window, cx| {
                let (_, input) = this.footer_search(cx).unwrap();
                input.update(cx, |input, cx| input.set_value("example", cx));
                this.focus.focus(window, cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let modifier = if cfg!(target_os = "macos") {
                "cmd"
            } else {
                "ctrl"
            };
            cx.simulate_keystrokes(view.into(), &format!("{modifier}-f"));
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            cx.simulate_keystrokes(view.into(), &format!("{modifier}-a"));
            cx.simulate_keystrokes(view.into(), "delete");
            cx.run_until_parked();
            assert!(
                !cx.has_pending_prompt(),
                "editing the footer search must not delete instance files"
            );
            assert!(mods.join("example.jar").is_file());
            view.read_with(cx, |this, cx| {
                assert!(
                    this.footer_search(cx)
                        .unwrap()
                        .1
                        .read(cx)
                        .value()
                        .is_empty()
                )
            })
            .unwrap();
        }
    }
}
#[gpui::test]
fn missing_java_offers_download_and_cancel_keeps_existing_settings(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), None);
    cx.run_until_parked();
    let requirement = noxmera_core::minecraft::RuntimeRequirement {
        major: 8,
        architecture: "x86_64".into(),
    };
    let (cancel, download) = window
        .update(cx, |this, window, cx| {
            let labels = (
                crate::i18n::text(cx, "Cancelar").to_string(),
                crate::i18n::localized_format!(
                    cx,
                    "Download Java {major}",
                    "Descargar Java {major}",
                    major = 8
                ),
            );
            this.offer_java_download(requirement.clone(), window, cx);
            labels
        })
        .unwrap();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&cancel);
    cx.run_until_parked();
    window
        .read_with(cx, |this, _| assert!(this.java_window.is_none()))
        .unwrap();
    window
        .update(cx, |this, window, cx| {
            this.offer_java_download(requirement, window, cx)
        })
        .unwrap();
    cx.simulate_prompt_answer(&download);
    cx.run_until_parked();
    let java_window = window
        .read_with(cx, |this, _| this.java_window.unwrap())
        .unwrap();
    java_window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    assert!(
        InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()))
            .load("Fixture")
            .unwrap()
            .instance
            .java_bin
            .is_none()
    );
}

/// After the Java download that a failed launch asked for, the instance gets
/// that Java and the launch goes on by itself.
#[gpui::test]
fn downloaded_java_is_selected_and_the_launch_continues_by_itself(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), None);
    cx.run_until_parked();
    let requirement = noxmera_core::minecraft::RuntimeRequirement {
        major: 21,
        architecture: "x86_64".into(),
    };
    let download = window
        .update(cx, |this, window, cx| {
            this.offer_java_download(requirement.clone(), window, cx);
            crate::i18n::localized_format!(
                cx,
                "Download Java {major}",
                "Descargar Java {major}",
                major = 21
            )
        })
        .unwrap();
    cx.simulate_prompt_answer(&download);
    cx.run_until_parked();
    let java_window = window
        .read_with(cx, |this, _| this.java_window.unwrap())
        .unwrap();
    // A managed runtime as the downloader leaves it: release file and binary.
    let home = root.path().join("runtimes/java-21");
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::write(
        home.join("release"),
        "JAVA_VERSION=\"21.0.5\"\nOS_ARCH=\"x86_64\"\n",
    )
    .unwrap();
    let executable = home
        .join("bin")
        .join(if cfg!(windows) { "java.exe" } else { "java" });
    std::fs::write(&executable, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // A real launch cannot run in a GPUI test (the network runtime wakes it from
    // another thread): "launching" makes the resumed launch stop at its guard.
    window
        .update(cx, |this, _, _| this.launching = true)
        .unwrap();
    java_window
        .update(cx, |_, _, cx| {
            cx.emit(crate::java_manager::JavaInstalled(executable.clone()))
        })
        .unwrap();
    for _ in 0..500 {
        cx.run_until_parked();
        if window.read_with(cx, |this, _| !this.busy).unwrap() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.run_until_parked();
    window
        .read_with(cx, |this, cx| {
            assert_eq!(this.resumed_launches, 1);
            let status = this.console.read(cx).status_text().unwrap_or_default();
            assert!(
                status.contains("Lanzando") || status.contains("Launching"),
                "{status}"
            );
            assert!(this.java_window.is_none());
        })
        .unwrap();
    let saved = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()))
        .load("Fixture")
        .unwrap()
        .instance
        .java_bin
        .unwrap();
    assert_eq!(
        std::fs::canonicalize(saved).unwrap(),
        std::fs::canonicalize(&executable).unwrap()
    );
}

#[gpui::test]
fn crash_assistant_explains_a_failed_session_and_clears_after_a_clean_one(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    let directory = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()))
        .directory("Fixture")
        .unwrap();
    std::fs::write(
        directory.join("noxmera-launch.log"),
        " - Mod 'Sodium Extra' (sodium-extra) 0.5.1 requires any version of fabric-api, which is missing!",
    )
    .unwrap();
    window
        .update(cx, |this, _, cx| this.analyze_exit(true, cx))
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |this, _| {
            assert!(matches!(
                this.crash.as_ref().and_then(|a| a.cause.as_ref()),
                Some(noxmera_core::crash_analysis::Cause::MissingDependency { dependency, .. })
                    if dependency == "fabric-api"
            ));
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("crash-assistant")
            .is_some(),
        "the card shows above the console"
    );
    // A found dependency adds the download offer next to "disable".
    window
        .update(cx, |this, _, cx| {
            let missing = this.crash.as_ref().unwrap().missing[0].clone();
            assert_eq!(missing.id, "fabric-api");
            this.crash_downloads = vec![noxmera_core::crash_analysis::Download {
                missing,
                choice: noxmera_core::mod_catalog::ChosenMod {
                    provider: noxmera_core::mod_catalog::Provider::Modrinth,
                    project: "P7dR8mSH".into(),
                    version: "fixture".into(),
                    title: "Fabric API".into(),
                    icon: None,
                },
                label: "0.116.18".into(),
            }];
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("crash-assistant-download").is_some());
    std::fs::write(directory.join("noxmera-launch.log"), "Sound engine started").unwrap();
    window
        .update(cx, |this, _, cx| this.analyze_exit(false, cx))
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |this, _| assert!(this.crash.is_none()))
        .unwrap();
}
#[gpui::test]
fn editor_sidebar_is_one_tab_stop_with_arrows(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    window
        .update(cx, |this, window, cx| window.focus(&this.nav_focus, cx))
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    window
        .update(cx, |this, window, _| {
            // Focus without a key (a click) shows no ring until a key is pressed.
            assert!(!this.nav_ring(Section::Console, window))
        })
        .unwrap();
    // Down moves the ring only; Enter opens Mods and keeps the sidebar focused.
    cx.simulate_keystrokes(window.into(), "down");
    window
        .update(cx, |this, window, _| {
            assert!(this.section == Section::Console);
            assert!(this.nav_ring(Section::Mods, window));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |this, window, _| {
            assert!(this.section == Section::Mods);
            assert!(this.nav_focus.is_focused(window));
        })
        .unwrap();
    // Tab leaves the sidebar in one step instead of walking its buttons.
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        window.focus_next(cx);
    })
    .unwrap();
    window
        .update(cx, |this, window, _| {
            assert!(!this.nav_focus.is_focused(window))
        })
        .unwrap();
}
#[gpui::test]
fn crash_assistant_calls_a_shutdown_watchdog_a_slow_close(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    let directory = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()))
        .directory("Fixture")
        .unwrap();
    std::fs::write(directory.join("noxmera-launch.log"), "Stopping!").unwrap();
    std::fs::create_dir_all(directory.join("crash-reports")).unwrap();
    std::fs::write(
        directory.join("crash-reports/crash-2026-11-22_16.23.01-client.txt"),
        "Description: Client shutdown from post-main\n\njava.lang.Error: Watchdog (Client shutdown from post-main)",
    )
    .unwrap();
    window
        .update(cx, |this, _, cx| this.analyze_exit(true, cx))
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |this, _| {
            assert_eq!(
                this.crash.as_ref().and_then(|a| a.cause.clone()),
                Some(noxmera_core::crash_analysis::Cause::ShutdownHang)
            );
            assert!(!this.crash_failed, "a notice, not an error");
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("crash-assistant")
            .is_some()
    );
}
#[gpui::test]
fn console_is_default_and_mods_follow_saved_loader(cx: &mut gpui::TestAppContext) {
    for (loader, available) in [
        (None, false),
        (Some("vanilla"), false),
        (Some("fabric"), true),
        (Some("Fabric"), true),
        (Some("FABRIC"), true),
        (Some("Quilt"), true),
        (Some("FORGE"), true),
        (Some("NeoForge"), true),
        (Some("unknown"), false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let window = fixture(cx, root.path(), loader);
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(this.section == Section::Console);
                assert_eq!(this.mods_available(), available, "{loader:?}");
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}
#[gpui::test]
fn long_java_paths_round_trip_and_unrepresentable_drafts_never_overwrite_settings(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), None);
    cx.run_until_parked();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mut settings = InstanceSettings::from(&store.load("Fixture").unwrap().instance);
    let path = format!("/java/{}/bin/java", "long-folder/".repeat(120));
    assert!(path.len() > 1024 && path.len() < 4096);
    settings.java_bin = Some(path.clone());
    let document = store.save_settings("Fixture", &settings, None).unwrap();
    window
        .update(cx, |this, _, cx| {
            this.set_document(document, cx);
            assert_eq!(this.launch_inputs[4].read(cx).value(), path);
            assert_eq!(
                this.collected_settings(cx).unwrap().java_bin.as_deref(),
                Some(path.as_str())
            );
            this.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(store.load("Fixture").unwrap().instance.java_bin, Some(path));
    let file = root.path().join("instances/Fixture/instance.json");
    let before = std::fs::read(&file).unwrap();
    window
        .update(cx, |this, _, cx| {
            this.launch_inputs[4].update(cx, |input, cx| input.set_value(&"x".repeat(4097), cx));
            assert!(this.collected_settings(cx).is_err());
            this.save(cx);
            assert!(this.message.is_some());
            this.editor.as_mut().unwrap().draft.java_bin = None;
            assert!(this.collected_settings(cx).unwrap().java_bin.is_none());
        })
        .unwrap();
    assert_eq!(std::fs::read(file).unwrap(), before);
}
#[gpui::test]
fn live_java_input_protects_new_path_and_releases_old_or_disabled_drafts(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), None);
    cx.run_until_parked();
    let a = root.path().join("runtime-a");
    let b = root.path().join("runtime-b");
    window
        .update(cx, |this, _, cx| {
            this.editor.as_mut().unwrap().draft.java_bin =
                Some(a.join("bin/java").display().to_string());
            this.launch_inputs[4].update(cx, |input, cx| {
                input.enable_value_observer(true);
                input.set_value(&a.join("bin/java").display().to_string(), cx);
            });
            assert!(noxmera_core::java::draft_references(&a));
            this.launch_inputs[4].update(cx, |input, cx| {
                input.set_value(&b.join("bin/java").display().to_string(), cx)
            });
            assert!(!noxmera_core::java::draft_references(&a));
            assert!(noxmera_core::java::draft_references(&b));
            assert_eq!(
                this.collected_settings(cx).unwrap().java_bin,
                Some(b.join("bin/java").display().to_string())
            );
            this.launch_inputs[4].update(cx, |input, _| input.enable_value_observer(false));
            assert!(!noxmera_core::java::draft_references(&b));
            this.launch_inputs[4].update(cx, |input, _| input.enable_value_observer(true));
            assert!(noxmera_core::java::draft_references(&b));
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(!noxmera_core::java::draft_references(&b));
}
#[gpui::test]
fn settings_forms_follow_window_width_in_both_tabs(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    for page in [SettingsPage::General, SettingsPage::Java] {
        view.update(cx, |this, _, _| {
            this.section = Section::Settings;
            this.settings_page = page;
        })
        .unwrap();
        for width in [1200., 640., 980.] {
            gpui::VisualTestContext::from_window(view.into(), cx)
                .simulate_resize(gpui::size(px(width), px(440.)));
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
            let content = visual.debug_bounds("editor-settings-content").unwrap();
            let form = visual.debug_bounds("editor-settings-form").unwrap();
            assert!((content.size.width - form.size.width).abs() < px(1.));
            assert!((content.right() - form.right()).abs() < px(1.));
            assert!(form.right() < px(width));
            if width == 1200. {
                assert!(form.size.width > px(760.));
            }
            view.read_with(cx, |this, cx| {
                assert!(this.settings_scroll.max_offset().x <= px(1.));
                assert!(this.settings_scroll.bounds().bottom() < px(420.));
                assert!(!this.settings_dirty(cx));
            })
            .unwrap();
        }
    }
}
#[gpui::test]
fn memory_edits_validate_persist_and_reload_without_losing_other_fields(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    let path = root.path().join("instances/Fixture/instance.json");
    let original = std::fs::read(&path).unwrap();
    window
        .update(cx, |this, _, cx| {
            assert!(!this.settings_dirty(cx));
            this.memory_inputs[0].update(cx, |input, cx| input.set_value("4096", cx));
            this.memory_inputs[1].update(cx, |input, cx| input.set_value("1024", cx));
            this.save(cx);
            assert!(this.message.is_some());
            assert!(!this.busy);
        })
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    window
        .update(cx, |this, _, cx| {
            this.memory_inputs[0].update(cx, |input, cx| input.set_value("abc", cx));
            assert!(this.collected_settings(cx).is_err());
            this.memory_inputs[0].update(cx, |input, cx| input.set_value("768", cx));
            this.memory_inputs[1].update(cx, |input, cx| input.set_value("4096", cx));
            this.editor.as_mut().unwrap().draft.java_bin =
                Some("/fixture/Java path/bin/java".into());
            this.launch_inputs[4].update(cx, |input, cx| {
                input.set_value("/fixture/Java path/bin/java", cx)
            });
            this.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let saved = store.load("Fixture").unwrap().instance;
    // A typed value goes onto the 512 MiB steps: 768 becomes 1024.
    assert_eq!(saved.min_memory, Some(1024));
    assert_eq!(saved.max_memory, Some(4096));
    assert_eq!(saved.loader.as_deref(), Some("fabric"));
    assert_eq!(
        saved.java_bin.as_deref(),
        Some("/fixture/Java path/bin/java")
    );
    window
        .update(cx, |this, _, cx| {
            assert!(!this.settings_dirty(cx));
            this.memory_inputs[0].update(cx, |input, cx| input.set_value("999", cx));
            this.reload("Fixture".into(), cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |this, cx| {
            assert_eq!(this.memory_inputs[0].read(cx).value(), "1024")
        })
        .unwrap();
    window
        .update(cx, |this, _, _| {
            this.section = Section::Settings;
            this.settings_page = SettingsPage::Java;
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    window
        .read_with(cx, |this, _| {
            let bounds = this.settings_scroll.bounds();
            assert!(bounds.size.height > px(100.));
            assert!(bounds.bottom() < px(420.));
            assert!(this.settings_scroll.max_offset().y > px(0.));
        })
        .unwrap();
}
#[gpui::test]
fn global_changes_refresh_inherited_fields_without_overwriting_unsaved_memory(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            this.memory_inputs[1].update(cx, |input, cx| input.set_value("6144", cx));
        })
        .unwrap();
    cx.update(|cx| {
        let mut preferences = cx.global::<crate::settings::Preferences>().clone();
        preferences.0.java.minimum_memory = 768;
        preferences.0.java.maximum_memory = 8192;
        preferences.0.java.arguments = "-Dglobal=inherited".into();
        preferences.0.minecraft.window.width = 1280;
        cx.set_global(preferences);
    });
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            assert_eq!(this.memory_inputs[0].read(cx).value(), "768");
            assert_eq!(this.memory_inputs[1].read(cx).value(), "6144");
            assert_eq!(this.launch_inputs[0].read(cx).value(), "1280");
            assert_eq!(this.launch_inputs[3].read(cx).value(), "-Dglobal=inherited");
            let draft = this.collected_settings(cx).unwrap();
            assert_eq!(draft.min_memory, None);
            assert_eq!(draft.max_memory, Some(6144));
            assert_eq!(draft.launch_settings.game_window, None);
            assert!(draft.launch_settings.java_arguments.is_empty());
            this.editor
                .as_mut()
                .unwrap()
                .draft
                .launch_settings
                .override_java_arguments = true;
            this.launch_inputs[3].update(cx, |input, cx| input.set_value("", cx));
            let draft = this.collected_settings(cx).unwrap();
            assert!(draft.launch_settings.override_java_arguments);
            assert!(
                cx.global::<crate::settings::Preferences>()
                    .0
                    .resolve_launch(&draft.launch_settings)
                    .java_arguments
                    .is_empty()
            );
        })
        .unwrap();
}
#[gpui::test]
fn general_and_java_drafts_validate_and_persist_together(cx: &mut gpui::TestAppContext) {
    use noxmera_core::instance_options::*;
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            let settings = &mut this.editor.as_mut().unwrap().draft.launch_settings;
            settings.game_window = Some(GameWindow {
                fullscreen: true,
                ..Default::default()
            });
            settings.console = Some(ConsoleWindow {
                show_on_launch: false,
                ..Default::default()
            });
            settings.game_time = Some(GameTime {
                show: true,
                record: false,
            });
            settings.auto_join = Some(AutoJoin::Server(String::new()));
            settings.override_java_arguments = true;
            for (index, value) in [
                (0, "1280"),
                (1, "720"),
                (2, "localhost:25566"),
                (3, "-XX:+UseG1GC"),
            ] {
                this.launch_inputs[index].update(cx, |input, cx| input.set_value(value, cx));
            }
            this.settings_page = SettingsPage::Java;
            this.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let saved = store.load("Fixture").unwrap().instance;
    assert_eq!(saved.launch_settings.window().width, 1280);
    assert!(!saved.launch_settings.console().show_on_launch);
    assert!(!saved.launch_settings.time().record);
    assert_eq!(
        saved.launch_settings.auto_join,
        Some(AutoJoin::Server("localhost:25566".into()))
    );
    assert_eq!(saved.launch_settings.java_arguments, "-XX:+UseG1GC");
    let original = std::fs::read(root.path().join("instances/Fixture/instance.json")).unwrap();
    window
        .update(cx, |this, _, cx| {
            this.section = Section::Settings;
            this.settings_page = SettingsPage::General;
            this.launch_inputs[0].update(cx, |input, cx| input.set_value("0", cx));
            this.save(cx);
            assert!(this.message.is_some());
            assert!(!this.busy);
        })
        .unwrap();
    assert_eq!(
        std::fs::read(root.path().join("instances/Fixture/instance.json")).unwrap(),
        original
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    window
        .read_with(cx, |this, _| {
            assert!(this.settings_scroll.max_offset().y > px(0.));
            assert!(this.settings_scroll.bounds().bottom() < px(420.));
        })
        .unwrap();
}
#[gpui::test]
fn tab_goes_sections_list_search_buttons_and_game_controls(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.update(|cx| {
        cx.bind_keys([
            gpui::KeyBinding::new("tab", crate::FocusNext, None),
            gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
        ])
    });
    cx.run_until_parked();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mods = store.directory("Fixture").unwrap().join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    for name in ["a.jar", "b.jar"] {
        std::fs::write(mods.join(name), b"fixture").unwrap();
    }
    window
        .update(cx, |this, window, cx| {
            this.open_section(Section::Mods, window, cx);
            this.mods.update(cx, |mods, cx| mods.folder_changed(cx));
            window.focus(&this.nav_focus, cx);
        })
        .unwrap();
    let press = |cx: &mut gpui::TestAppContext, keys: &str| {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), keys);
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(cx, |this, window, cx| {
                if this.nav_focus.is_focused(window) {
                    "sections"
                } else if this.game_focus.contains_focused(window, cx) {
                    "game"
                } else {
                    this.mods.read(cx).keyboard_spot(window, cx)
                }
            })
            .unwrap()
    };
    // As the user drew it (12/12): sections, list, search, buttons, game.
    assert_eq!(press(cx, "tab"), "rows");
    assert_eq!(
        press(cx, "up"),
        "header",
        "the titles sit above the first row"
    );
    assert_eq!(press(cx, "down"), "rows");
    assert_eq!(press(cx, "tab"), "search");
    assert_eq!(press(cx, "tab"), "buttons");
    assert_eq!(press(cx, "down"), "buttons", "arrows stay in the column");
    assert_eq!(press(cx, "tab"), "game");
    assert_eq!(press(cx, "right"), "game");
    assert_eq!(press(cx, "tab"), "sections", "and round again");
    assert_eq!(press(cx, "shift-tab"), "game");
    assert_eq!(press(cx, "shift-tab"), "buttons");
}

#[gpui::test]
fn an_open_editor_takes_a_new_loader_without_losing_its_draft(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    let path = root.path().join("instances/Fixture/instance.json");
    let mut stored: noxmera_core::Instance =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    stored.loader_version = Some("0.20.1".into());
    std::fs::write(&path, serde_json::to_vec(&stored).unwrap()).unwrap();
    window
        .update(cx, |this, _, cx| {
            this.editor.as_mut().unwrap().draft.max_memory = Some(3072);
            this.adopt_document(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |this, _| {
            let editor = this.editor.as_ref().unwrap();
            assert_eq!(
                editor.document.instance.loader_version.as_deref(),
                Some("0.20.1")
            );
            assert_eq!(editor.draft.max_memory, Some(3072));
        })
        .unwrap();
}

#[gpui::test]
fn the_loader_version_is_chosen_saved_and_never_shown_for_vanilla(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), Some("fabric"));
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            this.section = Section::Settings;
            this.settings_page = SettingsPage::General;
            this.set_loader_versions(vec!["0.20.1".into(), "0.19.5".into()], cx);
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let field = visual.debug_bounds("editor-loader-version").unwrap();
    assert!(field.left() >= px(0.) && field.right() <= px(720.));
    // Open the list (it starts at the newest, as nothing is saved) and take it.
    visual.simulate_click(field.center(), Default::default());
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    gpui::VisualTestContext::from_window(window.into(), cx).simulate_keystrokes("enter");
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            assert_eq!(
                this.editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .loader_version
                    .as_deref(),
                Some("0.20.1")
            );
            assert!(this.settings_dirty(cx));
            this.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        store
            .load("Fixture")
            .unwrap()
            .instance
            .loader_version
            .as_deref(),
        Some("0.20.1")
    );
    window
        .update(cx, |this, _, cx| assert!(!this.settings_dirty(cx)))
        .unwrap();

    let root = tempfile::tempdir().unwrap();
    let window = fixture(cx, root.path(), None);
    cx.run_until_parked();
    window
        .update(cx, |this, _, cx| {
            this.section = Section::Settings;
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    assert!(
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("editor-loader-version")
            .is_none()
    );
}
