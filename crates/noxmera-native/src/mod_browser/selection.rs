//! Shared result actions/status for embedded catalogs and the instance download dialog.
use super::*;
impl ModBrowser {
    pub(super) fn refresh_installed(&mut self, cx: &mut Context<Self>) {
        self.installed_generation = self.installed_generation.wrapping_add(1);
        self.installed_task = None;
        self.installed_projects.clear();
        self.installed_error = None;
        if self.name.is_empty() || (self.explorer.is_some() && !self.installs_to_instance()) {
            cx.notify();
            return;
        }
        if self.kind == ContentKind::Mod && !cfg!(test) {
            // While the user browses, read the active mods for the install check
            // (remembered in memory; unchanged JARs are not opened again).
            let mods = noxmera_core::mods::ModStore::new(self.store.clone(), self.name.clone());
            cx.background_executor()
                .spawn(async move { mods.warm_install_check() })
                .detach();
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.installed_generation;
        let provider = self.provider;
        let mods = noxmera_core::mods::ModStore::for_content(
            self.store.clone(),
            self.name.clone(),
            self.kind,
        );
        self.installed_task = Some(self.run(
            async move { api.installed_projects(provider, mods).await },
            move |this, result, cx| {
                if generation != this.installed_generation {
                    return;
                }
                this.installed_task = None;
                match result {
                    Ok(projects) => this.installed_projects = projects,
                    Err(error) => this.installed_error = Some(crate::i18n::message(cx, &error)),
                }
            },
            cx,
        ));
        cx.notify();
    }
    pub(super) fn select_latest(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.working || self.rows.get(index).is_none() {
            return;
        }
        self.select(index, cx);
        if !self.selected.as_ref().is_some_and(|project| {
            self.rows
                .get(index)
                .is_some_and(|row| row.project.id == project.id)
        }) {
            return;
        }
        if self.loading_details {
            self.select_latest_pending = true;
        } else {
            self.select_latest_release(cx);
        }
    }
    pub(super) fn toggle_result(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let project = row.project.id.clone();
        if let Some(queued) = self
            .queue
            .iter()
            .position(|choice| choice.provider == self.provider && choice.project == project)
        {
            self.queue.remove(queued);
            if self
                .selected
                .as_ref()
                .is_some_and(|selected| selected.id == project)
            {
                self.select_latest_pending = false;
            }
            let key = (self.provider, project);
            self.version_names.remove(&key);
            if let Some(image) = self.review_icons.remove(&key) {
                crate::images::release(image, cx);
            }
            self.prepare_plan(true, cx);
            cx.notify();
        } else if self.select_latest_pending
            && self
                .selected
                .as_ref()
                .is_some_and(|selected| selected.id == project)
        {
            self.select_latest_pending = false;
            cx.notify();
        } else {
            self.select_latest(index, cx);
        }
    }
    pub(super) fn select_latest_release(&mut self, cx: &mut Context<Self>) {
        self.select_latest_pending = false;
        let Some(release) = self
            .description
            .as_ref()
            .and_then(|details| details.versions.iter().find(|v| v.file.is_some()))
        else {
            return;
        };
        self.version = Some(release.id.clone());
        self.version_select.update(cx, |select, cx| {
            select.set_selected(self.version.clone(), cx)
        });
        self.version_changed(cx);
        let queued = self.selected.as_ref().is_some_and(|project| {
            self.queue.iter().any(|choice| {
                choice.provider == self.provider
                    && choice.project == project.id
                    && Some(&choice.version) == self.version.as_ref()
            })
        });
        if !queued {
            if self
                .selected
                .as_ref()
                .is_some_and(|project| self.installed_projects.contains(&project.id))
                && self
                    .compatibility
                    .as_ref()
                    .is_some_and(Compatibility::can_install)
            {
                self.confirm_installed_selection(cx);
            } else {
                self.toggle_selection(cx);
            }
        }
        cx.notify();
    }

    fn replacement_is_current(&self, request: &ReplacementRequest) -> bool {
        self.replacement_pending.as_ref() == Some(request)
            && !self.working
            && self.name == request.instance
            && self.provider == request.provider
            && self.search_generation == request.search_generation
            && self.installed_generation == request.installed_generation
            && self
                .selected
                .as_ref()
                .is_some_and(|project| project.id == request.project)
            && self.version.as_ref() == Some(&request.version)
    }

    fn confirm_installed_selection(&mut self, cx: &mut Context<Self>) {
        if self.replacement_pending.is_some() || self.replacement_task.is_some() {
            return;
        }
        let (Some(project), Some(version)) = (&self.selected, &self.version) else {
            return;
        };
        let request = ReplacementRequest {
            instance: self.name.clone(),
            provider: self.provider,
            project: project.id.clone(),
            version: version.clone(),
            search_generation: self.search_generation,
            installed_generation: self.installed_generation,
        };
        let message = crate::i18n::localized_format!(
            cx,
            "{title} is already installed in {instance}. Select it anyway?",
            "{title} ya está instalado en {instance}. ¿Seleccionarlo de todas formas?",
            title = project.title,
            instance = self.name
        );
        self.replacement_pending = Some(request.clone());
        let browser = cx.entity().downgrade();
        let window = self.window;
        // The same action can arrive from an asynchronous details response.
        // Wait until the current window and browser leases have both ended.
        cx.defer(move |cx| {
            let Some(browser) = browser.upgrade() else { return; };
            if !browser.read(cx).replacement_is_current(&request) {
                browser.update(cx, |this, _| {
                    if this.replacement_pending.as_ref() == Some(&request) { this.replacement_pending = None; }
                });
                return;
            }
            let prompt = window.update(cx, |_, window, cx| {
                window.prompt(gpui::PromptLevel::Warning, &message,
                    Some(&crate::i18n::localized_format!(cx,
                        "Another version replaces the one you have. You can review it before installing; no files are changed yet.",
                        "Si es otra versión, reemplazará a la que tienes. Podrás revisarla antes de instalar; todavía no se cambia ningún archivo.")),
                    &[crate::i18n::localized_format!(cx, "Cancel", "Cancelar").as_ref(),
                      crate::i18n::localized_format!(cx, "Select anyway", "Seleccionar igualmente").as_ref()], cx)
            });
            let Ok(prompt) = prompt else {
                browser.update(cx, |this, _| this.replacement_pending = None);
                return;
            };
            browser.update(cx, |this, cx| {
                this.replacement_task = Some(cx.spawn(async move |this, cx| {
                    let answer = prompt.await;
                    let _ = this.update(cx, |this, cx| {
                        let current = this.replacement_is_current(&request);
                        this.replacement_task = None;
                        if this.replacement_pending.as_ref() == Some(&request) { this.replacement_pending = None; }
                        let queued = this.queue.iter().any(|choice| choice.provider == request.provider
                            && choice.project == request.project && choice.version == request.version);
                        if answer == Ok(1) && current && !queued { this.toggle_selection(cx); }
                        cx.notify();
                    });
                }));
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{IntoElement, Render, div, px};
    struct Results(Entity<ModBrowser>);
    impl Render for Results {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .child(self.0.update(cx, |browser, cx| browser.results(cx)))
        }
    }
    fn release(id: &str, downloadable: bool) -> Release {
        Release {
            id: id.into(),
            project: "project".into(),
            name: id.into(),
            channel: "beta".into(),
            published: String::new(),
            game_versions: vec!["1.21.1".into()],
            loaders: vec!["fabric".into()],
            file: downloadable.then(|| mod_catalog::DownloadFile {
                name: "mod.jar".into(),
                url: "https://example.invalid/mod.jar".into(),
                sha1: "a".repeat(40),
                size: 10,
            }),
            required: vec![],
            incompatible: vec![],
        }
    }
    #[gpui::test]
    fn double_click_queues_latest_downloadable_once_in_both_browser_modes(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            let mut theme = theme::Theme::default_at(root.path());
            theme.language = theme::Language::English;
            cx.set_global(theme);
            crate::ui::input::init(cx);
        });
        for (catalog, provider) in [
            (false, Provider::Modrinth),
            (true, Provider::Modrinth),
            (false, Provider::CurseForge),
            (true, Provider::CurseForge),
        ] {
            let mut browser_entity = None;
            let window = cx.open_window(gpui::size(px(600.), px(300.)), |window, cx| {
                let browser = cx.new(|cx| {
                    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
                    let mut browser = ModBrowser::new(
                        store.clone(),
                        "missing".into(),
                        GameLauncher::default(),
                        NetworkRuntime::new().unwrap(),
                        ContentKind::Mod,
                        window,
                        cx,
                    );
                    browser.operation = None;
                    // Cached-row interaction only: do not start provider/planner work.
                    browser.api = None;
                    browser.provider = provider;
                    browser.compatibility = Some(Compatibility {
                        kind: ContentKind::Mod,
                        minecraft: "1.21.1".into(),
                        loader: "fabric".into(),
                    });
                    browser.loading = false;
                    if catalog {
                        browser.explorer = Some(Explorer::with_fixture_instance(
                            noxmera_core::Instance::new("missing".into(), "1.21.1".into()),
                            cx,
                        ));
                    }
                    let project = Project {
                        id: "project".into(),
                        title: "Example".into(),
                        author: String::new(),
                        summary: String::new(),
                        url: String::new(),
                        icon: None,
                        ..Default::default()
                    };
                    browser.rows.insert(
                        0,
                        1,
                        [Row {
                            project: project.clone(),
                            image: None,
                        }],
                    );
                    browser.selected = Some(project);
                    browser.description = Some(Description {
                        blocks: vec![],
                        versions: vec![
                            release("blocked-newest", false),
                            release("latest", true),
                            release("old", true),
                        ]
                        .into(),
                        truncated: false,
                    });
                    browser.version = Some("old".into());
                    browser
                });
                browser_entity = Some(browser.clone());
                Results(browser)
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
            let browser = browser_entity.unwrap();
            let click = |count, cx: &mut gpui::TestAppContext| {
                cx.update_window(window.into(), |_, window, cx| {
                    let position = gpui::point(px(80.), px(30.));
                    window.dispatch_event(
                        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            position,
                            click_count: count,
                            button: gpui::MouseButton::Left,
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                            position,
                            click_count: count,
                            button: gpui::MouseButton::Left,
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                cx.run_until_parked();
            };
            click(1, cx);
            browser.read_with(cx, |browser, _| {
                assert!(browser.queue.is_empty());
                assert_eq!(browser.version.as_deref(), Some("old"));
            });
            for _ in 0..2 {
                click(2, cx);
                browser.read_with(cx, |browser, _| {
                    assert_eq!(browser.version.as_deref(), Some("latest"));
                    assert_eq!(browser.queue.len(), 1);
                    assert_eq!(browser.queue[0].version, "latest");
                });
            }
            let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
            let check = visual.debug_bounds("download-check-0").unwrap();
            visual.simulate_click(check.center(), Default::default());
            cx.run_until_parked();
            browser.read_with(cx, |browser, _| assert!(browser.queue.is_empty()));
            visual.simulate_click(check.center(), Default::default());
            cx.run_until_parked();
            browser.read_with(cx, |browser, _| {
                assert_eq!(browser.queue.len(), 1);
                assert_eq!(browser.queue[0].version, "latest");
            });
            browser.update(cx, |browser, _| {
                browser.queue.clear();
                browser.installed_projects.insert("project".into());
            });
            click(2, cx);
            assert!(cx.has_pending_prompt());
            browser.read_with(cx, |browser, _| assert!(browser.queue.is_empty()));
            cx.simulate_prompt_answer("Cancel");
            cx.run_until_parked();
            browser.read_with(cx, |browser, _| assert!(browser.queue.is_empty()));
            click(2, cx);
            assert!(cx.has_pending_prompt());
            cx.simulate_prompt_answer("Select anyway");
            cx.run_until_parked();
            browser.read_with(cx, |browser, _| {
                assert_eq!(browser.queue.len(), 1);
                assert_eq!(browser.queue[0].version, "latest");
            });
            click(2, cx);
            assert!(!cx.has_pending_prompt());
            browser.read_with(cx, |browser, _| assert_eq!(browser.queue.len(), 1));
            browser.update(cx, |browser, _| browser.queue.clear());
            click(2, cx);
            assert!(cx.has_pending_prompt());
            browser.update(cx, |browser, _| browser.name = "different instance".into());
            cx.simulate_prompt_answer("Select anyway");
            cx.run_until_parked();
            browser.read_with(cx, |browser, _| assert!(browser.queue.is_empty()));
            browser.update(cx, |browser, cx| {
                browser.name = "missing".into();
                if catalog {
                    browser.compatibility = None;
                    browser.queue.clear();
                    browser.select_latest_release(cx);
                    assert!(
                        browser.queue.is_empty(),
                        "Browse-only mode cannot become an installation"
                    );
                    assert_eq!(browser.version.as_deref(), Some("latest"));
                }
                browser.description = None;
                browser.loading_details = true;
                browser.select_latest(0, cx);
                assert!(browser.select_latest_pending);
                browser.reset_search(cx);
                assert!(!browser.select_latest_pending);
            });
        }
    }
}
