//! Instance context menu, dialogs, and native launch status.
use super::{ContextMenu, InstanceDialog, Launcher, MenuOn};
use crate::theme;
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{ui::button::button, ui::input::TextInput};
use gpui::{Context, Focusable, Window, div, prelude::*, px, rgb};
use std::sync::Arc;

impl Launcher {
    fn open_icon_picker(&mut self, name: String, cx: &mut Context<Self>) {
        self.menu = None;
        let loader = self
            .page
            .instances
            .iter()
            .find(|instance| instance.name == name)
            .and_then(|instance| instance.loader.clone());
        if let Some(handle) = self.icon_window
            && handle
                .update(cx, |picker, window, cx| {
                    picker.retarget(name.clone(), loader.clone(), window, cx)
                })
                .is_ok()
        {
            return;
        }
        let store = self.store.clone();
        let title: gpui::SharedString = format!(
            "{}: {name}",
            if crate::i18n::is_english(cx) {
                "Change icon"
            } else {
                "Cambiar icono"
            }
        )
        .into();
        let bounds = gpui::Bounds::centered(None, gpui::size(px(660.), px(480.)), cx);
        crate::window_state::open_in(
            "instance-icons",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(420.), px(320.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title),
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    ..Default::default()
                }),
                app_id: Some("com.noxmera.native".into()),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let view = cx
                    .new(|cx| crate::icon_picker::IconPicker::new(store, name, loader, window, cx));
                view.read(cx).focus_handle(cx).focus(window, cx);
                view
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.icon_window = Some(handle),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }
    pub(super) fn launch(&mut self, name: String, cx: &mut Context<Self>) {
        self.launch_checked(name, true, cx);
    }
    /// After the CurseForge files: what there is to ask about memory, then launch.
    fn advise_then_launch(&mut self, name: String, cx: &mut Context<Self>) {
        let target = cx.entity().downgrade();
        let launching = name.clone();
        let launch = move |_, cx: &mut gpui::App| {
            let _ = target.update(cx, |this, cx| this.launch_checked(launching, false, cx));
        };
        let (store, game) = (self.store.clone(), self.game.clone());
        crate::memory_advice::before_launch(store, game, name, launch, cx);
    }
    /// `check`: first look for CurseForge-only files a modpack still needs.
    pub(crate) fn launch_checked(&mut self, name: String, check: bool, cx: &mut Context<Self>) {
        self.menu = None;
        // Shortcuts and menus reach here too: a linked copy waits for the opening
        // check like its greyed card.
        if self.busy || self.launching.is_some() || crate::global::launch_gate::waiting(&name, cx) {
            self.message = None;
            cx.notify();
            return;
        }
        if self.game.is_active(&name) {
            self.open_editor(name.clone(), Some(false), cx);
            self.message = None;
            cx.notify();
            return;
        }
        if check {
            let store = self.store.clone();
            let read = (store.clone(), name.clone());
            let work = cx
                .background_executor()
                .spawn(async move { crate::checker_window::pending(&read.0, &read.1) });
            cx.spawn(async move |this, cx| {
                let pending = work.await;
                let _ = this.update(cx, |this, cx| {
                    if pending.is_empty() {
                        this.advise_then_launch(name, cx);
                        return;
                    }
                    let target = cx.entity().downgrade();
                    let launch_name = name.clone();
                    crate::checker_window::open(
                        store,
                        name,
                        pending,
                        this.runtime.clone(),
                        Box::new(move |cx| {
                            let _ = target
                                .update(cx, |this, cx| this.advise_then_launch(launch_name, cx));
                        }),
                        cx,
                    );
                });
            })
            .detach();
            return;
        }
        self.launching = Some(name.clone());
        self.launch_fraction = 0.;
        self.message = None;
        let game = self.game.clone();
        let store = self.store.clone();
        let read = store.clone();
        let read_name = name.clone();
        let policy = cx.background_executor().spawn(async move {
            let document = read.load(&read_name).map_err(|error| error.to_string())?;
            let defaults =
                noxmera_core::launcher_settings::LauncherSettings::load(read.paths().root())?;
            Ok::<_, String>(defaults.resolve_launch(&document.instance.launch_settings))
        });
        let (sender, mut progress) =
            tokio::sync::watch::channel(noxmera_core::game::PreparationProgress::default());
        let launching_name = name.clone();
        let runtime = self.runtime.clone();
        self.launch_task = Some(cx.spawn(async move |this, cx| {
            let settings = match policy.await {
                Ok(settings) => settings,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.launching = None;
                        this.message = Some(crate::i18n::message(cx, &error));
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                if settings.console().show_on_launch {
                    this.open_editor(name.clone(), Some(true), cx);
                }
            });
            let mut request = runtime.spawn(async move {
                let report = Arc::new(move |message| {
                    let _ = sender.send(message);
                });
                game.launch(store, launching_name, report).await
            });
            while progress.changed().await.is_ok() {
                let message = progress.borrow_and_update().clone();
                let shown = this.update(cx, |this, cx| {
                    this.launch_fraction = message.fraction;
                    if let Some(handle) = this.editors.get(&name) {
                        let _ = handle.update(cx, |editor, _, cx| {
                            editor.console_progress(message, cx);
                        });
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = (&mut request.handle).await;
            let started = match result {
                Ok(Ok(started)) => Some(started),
                result => {
                    let error = match result {
                        Ok(Err(error)) => error,
                        _ => "La preparación del juego se interrumpió".into(),
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.launching = None;
                        this.launch_failed(name.clone(), settings.clone(), error, cx);
                    });
                    None
                }
            };
            if let Some(started) = started {
                let settings = started.settings.clone();
                crate::launch_ui::started(name.clone(), settings.clone(), cx);
                let _ = this.update(cx, |this, cx| {
                    this.launching = None;
                    if let Some(handle) = this.editors.get(&name) {
                        let _ = handle.update(cx, |editor, _, cx| editor.console_started(cx));
                    }
                    let message = crate::i18n::localized_format!(
                        cx,
                        "Minecraft started (PID {})",
                        "Minecraft iniciado (PID {})",
                        started.pid
                    );
                    this.console_message(&name, message, false, cx);
                    cx.notify();
                });
                cx.spawn(async move |cx| {
                    if let Ok(result) = started.exit.await {
                        crate::launch_ui::exited(name.clone(), settings, result.clone(), cx);
                        let _ = this.update(cx, |this, cx| {
                            let message = match result {
                                Ok(0) => format!("{name} cerrado"),
                                Ok(code) => crate::i18n::localized_format!(
                                    cx,
                                    "{name} exited with code {code}. {hint}",
                                    "{name} terminó con código {code}. {hint}",
                                    hint = crate::i18n::tr(
                                        cx,
                                        "Check noxmera-launch.log in its folder",
                                        "Revisa noxmera-launch.log en su carpeta"
                                    )
                                ),
                                Err(error) => error,
                            };
                            this.console_message(&name, message, false, cx);
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }));
        cx.notify();
    }

    pub(crate) fn launch_presented(
        &mut self,
        name: String,
        settings: noxmera_core::instance_options::LaunchSettings,
        cx: &mut Context<Self>,
    ) {
        self.reload_library(cx);
        self.accounts.update(cx, |accounts, cx| accounts.reload(cx));
        if settings.console().show_on_launch {
            self.open_editor(name.clone(), Some(false), cx);
        }
        if settings.window().close_launcher {
            crate::launch_ui::close_main_window_for(name, cx);
        } else if settings.window().hide_launcher {
            for handle in cx.windows() {
                if handle.downcast::<Launcher>().is_some() {
                    let _ = handle.update(cx, |_, window, _| window.minimize_window());
                }
            }
        }
    }
    pub(crate) fn launch_failed(
        &mut self,
        name: String,
        settings: noxmera_core::instance_options::LaunchSettings,
        error: noxmera_core::game::LaunchError,
        cx: &mut Context<Self>,
    ) {
        let requirement = error.java_requirement().cloned();
        let message = error.to_string();
        if settings.console().show_on_crash || requirement.is_some() {
            self.open_editor(name.clone(), Some(false), cx);
        }
        if let Some(requirement) = requirement {
            self.with_editor(&name, cx, move |editor, window, cx| {
                editor.offer_java_download(requirement, window, cx)
            });
        }
        self.console_message(&name, message.clone(), true, cx);
        self.message = Some(message);
        cx.notify();
    }
    pub(crate) fn launch_finished(
        &mut self,
        name: String,
        settings: noxmera_core::instance_options::LaunchSettings,
        result: Result<i32, String>,
        cx: &mut Context<Self>,
    ) {
        let failed = result != Ok(0);
        let presentation = settings.exit_presentation(failed, self.game.has_active_games());
        // An editor showing this game's console stays in front of the launcher that
        // comes back (a reopened, maximized main window otherwise hid it).
        let console_name = (presentation.show_console
            || (!presentation.close_console && self.has_editor(&name, cx)))
        .then(|| name.clone());
        if presentation.show_console {
            self.open_editor(name.clone(), Some(false), cx);
            self.console_message(
                &name,
                match result {
                    Ok(code) => format!("Minecraft terminó con código {code}"),
                    Err(error) => error,
                },
                false,
                cx,
            );
        } else if presentation.close_console
            && let Some(handle) = self.editors.get(&name)
        {
            let _ = handle.update(cx, |editor, window, _| {
                if editor.showing_console() {
                    window.remove_window();
                }
            });
        }
        // Crash assistant: explain the exit (or a Mojang 429) in the editor's console.
        if self.has_editor(&name, cx) && !presentation.close_console {
            self.with_editor(&name, cx, move |editor, _, cx| {
                editor.analyze_exit(failed, cx)
            });
        } else if !failed && let Ok(directory) = self.store.directory(&name) {
            // Fabric/Forge error windows may close with 0 and no console open:
            // a loader error still deserves the explanation.
            let work = cx.background_executor().spawn(async move {
                noxmera_core::crash_analysis::analyze(&directory, false).failed(false)
            });
            cx.spawn(async move |this, cx| {
                if work.await {
                    let _ = this.update(cx, |this, cx| {
                        this.open_editor(name.clone(), Some(false), cx);
                        this.with_editor(&name, cx, |editor, _, cx| editor.analyze_exit(false, cx));
                    });
                }
            })
            .detach();
        }
        self.reload_library(cx);
        self.accounts.update(cx, |accounts, cx| accounts.reload(cx));
        if presentation.restore_launcher {
            for handle in cx.windows() {
                if handle.downcast::<Launcher>().is_some() {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
            }
            if let Some(name) = console_name {
                self.with_editor(&name, cx, |_, window, _| window.activate_window());
            }
        }
        if presentation.quit_launcher {
            cx.quit();
        }
    }

    fn console_message(
        &mut self,
        name: &str,
        message: String,
        failed: bool,
        cx: &mut Context<Self>,
    ) {
        self.with_editor(name, cx, move |editor, _, cx| {
            editor.console_status(message, failed, cx)
        });
    }

    pub(super) fn open_menu(
        &mut self,
        name: String,
        on: MenuOn,
        position: crate::ui::list_menu::ListMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.menu = Some(ContextMenu { name, on, position });
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    /// Whether the menu of this card or row is open.
    pub(super) fn holds_menu(&self, name: &str, on: MenuOn) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.on == on && menu.name == name)
    }

    pub(super) fn open_directory(&mut self, name: String, cx: &mut Context<Self>) {
        self.menu = None;
        let store = self.store.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.directory(&name).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => match gpui::http_client::Url::from_directory_path(path) {
                        Ok(url) => cx.open_url(url.as_str()),
                        Err(_) => {
                            this.message =
                                Some("No se pudo abrir la carpeta de la instancia".into())
                        }
                    },
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn export_instance(&mut self, name: String, cx: &mut Context<Self>) {
        if self.busy || self.exporting.is_some() || self.game.is_active(&name) {
            return;
        }
        self.menu = None;
        let directory = self.store.paths().downloads();
        let chooser = cx.prompt_for_new_path(&directory, Some(&format!("{name}.zip")));
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(target))) => {
                        let store = this.store.clone();
                        let game = this.game.clone();
                        let panel = cx.new(|cx| {
                            crate::instance_archive::ExportPanel::new(store, game, name, target, cx)
                        });
                        this.export_subscription = Some(cx.subscribe(
                            &panel,
                            |this, _, _: &crate::instance_archive::CloseExport, cx| {
                                this.exporting = None;
                                this.export_subscription = None;
                                this.restore_focus = true;
                                cx.notify();
                            },
                        ));
                        this.exporting = Some(panel);
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.message = Some(crate::i18n::message(cx, &error)),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn rename_dialog(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let input = cx.new(|cx| TextInput::new("Nuevo nombre", 255, cx));
        input.update(cx, |input, cx| input.set_value(&name, cx));
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.dialog = Some(InstanceDialog::Rename { name, input });
        self.message = None;
        cx.notify();
    }

    fn group_dialog(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new("Nombre del grupo", 256, cx));
        let group = self
            .page
            .instances
            .iter()
            .find(|instance| instance.name == name)
            .and_then(|instance| instance.group.as_deref())
            .unwrap_or(noxmera_core::instances::DEFAULT_GROUP);
        let group = super::instance_groups::group_label(group, cx);
        input.update(cx, |input, cx| input.set_value(&group, cx));
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.dialog = Some(InstanceDialog::Group {
            name,
            input,
            expanded: false,
        });
        self.menu = None;
        self.message = None;
        cx.notify();
    }

    pub(super) fn mutate_instance(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(dialog) = &self.dialog else {
            return;
        };
        if let InstanceDialog::Disconnect(target) = dialog {
            let target = target.clone();
            let store = self.store.clone();
            self.busy = true;
            self.message = None;
            let mut request = self
                .runtime
                .spawn(async move { target.execute(store).await });
            self.task = Some(cx.spawn(async move |this, cx| {
                let result = (&mut request.handle)
                    .await
                    .map_err(|_| "Global operation interrupted".to_owned())
                    .and_then(|v| v);
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    match result {
                        Ok(()) => {
                            this.dialog = None;
                            this.global.update(cx, |panel, cx| panel.refresh(cx));
                            this.reload_library(cx);
                        }
                        Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                    }
                    cx.notify();
                });
            }));
            cx.notify();
            return;
        }
        if let InstanceDialog::Group { name, input, .. } = dialog {
            let name = name.clone();
            let mut group = input.read(cx).value().trim().to_owned();
            let default = noxmera_core::instances::DEFAULT_GROUP;
            if group == super::instance_groups::group_label(default, cx) {
                group = default.to_owned();
            }
            let store = self.store.clone();
            self.job(
                move || {
                    store.set_group(&name, &group).map_err(|e| e.to_string())?;
                    Self::library_page(&store)
                },
                |this, (page, total, times), _| {
                    this.total_play_time = total;
                    this.instance_times = times;
                    this.set_page(page);
                    this.dialog = None;
                    this.message = None;
                },
                cx,
            );
            return;
        }
        let (name, rename) = match dialog {
            InstanceDialog::Rename { name, input } => {
                (name.clone(), Some(input.read(cx).value().trim().to_owned()))
            }
            InstanceDialog::Delete { name } => (name.clone(), None),
            InstanceDialog::Group { .. } | InstanceDialog::Disconnect(_) => unreachable!(),
        };
        if self.game.is_active(&name) || self.launching.as_ref() == Some(&name) {
            self.message = Some("Cierra Minecraft antes de modificar esta instancia".into());
            cx.notify();
            return;
        }
        if rename.as_ref() == Some(&name) {
            self.dialog = None;
            cx.notify();
            return;
        }
        let store = self.store.clone();
        let close_name = name.clone();
        let renamed = rename.clone();
        self.job(
            move || {
                if let Some(new_name) = rename {
                    store.rename(&name, &new_name)
                } else {
                    store.delete(&name)
                }
                .map_err(|e| e.to_string())?;
                Self::library_page(&store)
            },
            move |this, (page, total, times), cx| {
                this.total_play_time = total;
                this.instance_times = times;
                this.set_page(page);
                if let Some(handle) = this.editors.remove(&close_name) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                if let Some(handle) = this.icon_window {
                    let closed = handle
                        .update(cx, |picker, window, _| {
                            if picker.is_instance(&close_name) {
                                window.remove_window();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(true);
                    if closed {
                        this.icon_window = None;
                    }
                }
                // A shared instance that is deleted stops being shared (its
                // files leave the service); a renamed one keeps its share.
                match renamed {
                    Some(new_name) => noxmera_core::global::rename_shared_instance(
                        &this.store,
                        &close_name,
                        &new_name,
                    ),
                    None if noxmera_core::global::shared_instance(&this.store).as_deref()
                        == Some(close_name.as_str()) =>
                    {
                        let mut request = this
                            .runtime
                            .spawn(noxmera_core::global::stop_sharing(this.store.clone()));
                        cx.background_executor()
                            .spawn(async move {
                                if let Ok(Err(error)) = (&mut request.handle).await {
                                    log::warn!(
                                        "Could not stop sharing a deleted instance: {error}"
                                    );
                                }
                            })
                            .detach();
                    }
                    None => {}
                }
                this.dialog = None;
                this.message = Some("Biblioteca actualizada".into());
            },
            cx,
        );
    }

    /// The instance menu, as in Prism: launch/kill and edit first, then the
    /// folder and sharing actions, Global's disconnect when linked, Delete last.
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        use crate::ui::list_menu::{Entry, ListAction};
        let menu = self.menu.as_ref()?;
        let name = menu.name.clone();
        let blocked = self.game.is_active(&name) || self.launching.as_ref() == Some(&name);
        let waiting = crate::global::launch_gate::waiting(&name, cx);
        let running = matches!(
            self.game.state(&name),
            Some(noxmera_core::game::GameState::Running { .. })
        );
        let disconnect = self.global.read(cx).local_disconnect(&name, cx);
        let mut entries = vec![
            Entry::item(
                "context-launch",
                ListAction::Extra(0),
                crate::global::launch_gate::launch_label(&name, cx),
                !blocked && !waiting && self.launching.is_none(),
            ),
            Entry::item("context-kill", ListAction::Extra(6), "Parar", running),
            Entry::item("context-edit", ListAction::Open, "Editar", !self.busy),
            Entry::item("context-rename", ListAction::Rename, "Renombrar", !blocked),
            Entry::item(
                "context-icon",
                ListAction::Extra(3),
                "Cambiar icono",
                !self.busy,
            ),
            Entry::item(
                "context-group",
                ListAction::Extra(4),
                "Change group",
                !self.busy,
            ),
            Entry::Separator,
            Entry::open_folder(true),
            Entry::item(
                "context-export",
                ListAction::Extra(1),
                "Exportar ZIP",
                !blocked && !self.busy,
            ),
            Entry::item(
                "context-share",
                ListAction::Extra(2),
                "Compartir enlace",
                !self.busy,
            ),
            Entry::copy(!self.busy),
            Entry::Separator,
        ];
        if let Some(target) = &disconnect {
            entries.push(Entry::item(
                "context-disconnect",
                ListAction::Extra(5),
                target.label(crate::i18n::is_english(cx)),
                !blocked && !self.busy && !self.global.read(cx).working(),
            ));
        }
        entries.push(Entry::delete(!blocked && !self.busy));
        crate::ui::list_menu::render(
            menu.position.clone(),
            &self.menu_focus,
            entries,
            crate::i18n::text(cx, "Acciones de la instancia"),
            move |this: &mut Self, action, window, cx| {
                this.run_instance_action(name.clone(), action, disconnect.clone(), window, cx)
            },
            |this: &mut Self, _, cx| {
                this.menu = None;
                cx.notify();
            },
            cx,
        )
    }

    fn run_instance_action(
        &mut self,
        name: String,
        action: crate::ui::list_menu::ListAction,
        disconnect: Option<crate::global::Disconnect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_menu::ListAction;
        self.menu = None;
        match action {
            ListAction::Open => self.select(name, cx),
            ListAction::OpenFolder => self.open_directory(name, cx),
            ListAction::Rename => self.rename_dialog(name, window, cx),
            ListAction::Copy => {
                let result = self
                    .store
                    .directory(&name)
                    .map_err(|error| error.to_string())
                    .and_then(|path| crate::file_clipboard::write_paths(vec![path], cx));
                if let Err(error) = result {
                    self.message = Some(error);
                }
            }
            ListAction::Delete => {
                self.message = None;
                // The system confirmation; the dialog only shows the progress
                // (or the error, to retry) once the user confirms.
                let prompt = crate::ui::delete_prompt::confirm(window, Some(&name), 1, cx);
                cx.spawn_in(window, async move |this, cx| {
                    if prompt.await == Ok(crate::ui::delete_prompt::DELETE) {
                        let _ = this.update_in(cx, |this, window, cx| {
                            if this.busy {
                                return;
                            }
                            this.dialog = Some(InstanceDialog::Delete { name });
                            this.dialog_focus.focus(window, cx);
                            this.mutate_instance(cx);
                        });
                    }
                })
                .detach();
            }
            ListAction::Extra(0) => self.launch(name, cx),
            ListAction::Extra(1) => self.export_instance(name, cx),
            ListAction::Extra(2) => {
                crate::share_window::open(self.store.clone(), self.runtime.clone(), name, cx)
            }
            ListAction::Extra(3) => self.open_icon_picker(name, cx),
            ListAction::Extra(4) => self.group_dialog(name, window, cx),
            ListAction::Extra(5) => {
                if let Some(target) = disconnect {
                    self.message = None;
                    self.dialog = Some(InstanceDialog::Disconnect(target));
                    self.dialog_focus.focus(window, cx);
                }
            }
            ListAction::Extra(6) => {
                let game = self.game.clone();
                let mut request = self.runtime.spawn(async move { game.kill(&name).await });
                cx.spawn(async move |this, cx| {
                    if let Ok(Err(error)) = (&mut request.handle).await {
                        let _ = this.update(cx, |this, cx| {
                            this.message = Some(error);
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            ListAction::Paste | ListAction::Extra(_) => {}
        }
        cx.notify();
    }

    pub(super) fn render_dialog(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        let dialog = self.dialog.as_ref()?;
        let palette = theme::palette(cx);
        let title = match dialog {
            InstanceDialog::Disconnect(target) => target.label(crate::i18n::is_english(cx)),
            InstanceDialog::Rename { .. } => "Renombrar instancia",
            InstanceDialog::Delete { .. } => "Eliminar instancia",
            InstanceDialog::Group { .. } => "Change group",
        };
        let mut panel = div()
            .w(px(360.0))
            .max_w_full()
            .id("instance-dialog-scroll")
            .max_h(gpui::relative(0.9))
            .overflow_y_scroll()
            .with_scrollbars()
            .p_5()
            .rounded_none()
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_size(crate::ui::typography::xl())
                    .child(crate::i18n::text(cx, title)),
            );
        match dialog {
            InstanceDialog::Disconnect(target) => {
                panel = panel
                    .child(div().child(target.description(crate::i18n::is_english(cx))))
                    .when(self.busy, |panel| {
                        panel.child(crate::ui::progress::bar(
                            "instance-global-progress",
                            None,
                            cx,
                        ))
                    })
            }
            InstanceDialog::Rename { input, .. } => {
                panel = panel.child(input.clone()).when(self.busy, |panel| {
                    panel.child(crate::ui::progress::bar(
                        "instance-rename-progress",
                        None,
                        cx,
                    ))
                })
            }
            InstanceDialog::Group {
                input, expanded, ..
            } => {
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_0()
                        .child(div().flex_1().min_w_0().child(input.clone()))
                        .child(
                            crate::ui::button::control(
                                "expand-group-selector",
                                crate::i18n::text(cx, "Seleccionar grupo"),
                                self.busy,
                                |this, _, cx| {
                                    if let Some(InstanceDialog::Group { expanded, .. }) =
                                        &mut this.dialog
                                    {
                                        *expanded = !*expanded;
                                        cx.notify();
                                    }
                                },
                                cx,
                            )
                            .h(px(crate::ui::input::FIELD_HEIGHT))
                            .w(px(36.))
                            .p_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::assets::icon(
                                if *expanded {
                                    "icons/triangleup.svg"
                                } else {
                                    "icons/triangledown.svg"
                                },
                                14.,
                                palette.muted,
                                cx,
                            )),
                        ),
                );
                if *expanded {
                    let count = 1 + self
                        .groups
                        .iter()
                        .filter(|group| group.name != noxmera_core::instances::DEFAULT_GROUP)
                        .count();
                    panel = panel.child(
                        gpui::uniform_list(
                            "existing-groups",
                            count,
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                let Some(InstanceDialog::Group { input, .. }) = &this.dialog else {
                                    return vec![];
                                };
                                let has_default = this.groups.first().is_some_and(|g| {
                                    g.name == noxmera_core::instances::DEFAULT_GROUP
                                });
                                let input = input.clone();
                                range
                                    .map(|index| {
                                        let name = if index == 0 {
                                            noxmera_core::instances::DEFAULT_GROUP.to_owned()
                                        } else {
                                            this.groups[index - usize::from(!has_default)]
                                                .name
                                                .clone()
                                        };
                                        let name = super::instance_groups::group_label(&name, cx);
                                        let input = input.clone();
                                        div().h(px(34.)).w_full().child(
                                            button(
                                                ("choose-group", index),
                                                format!("<{name}>"),
                                                this.busy,
                                                move |this, window, cx| {
                                                    input.update(cx, |input, cx| {
                                                        input.set_value(&name, cx)
                                                    });
                                                    if let Some(InstanceDialog::Group {
                                                        expanded,
                                                        ..
                                                    }) = &mut this.dialog
                                                    {
                                                        *expanded = false;
                                                    }
                                                    input
                                                        .read(cx)
                                                        .focus_handle(cx)
                                                        .focus(window, cx);
                                                    cx.notify();
                                                },
                                                cx,
                                            )
                                            .w_full()
                                            .h_full()
                                            .py_0(),
                                        )
                                    })
                                    .collect()
                            }),
                        )
                        .h(px(count.min(5) as f32 * 34.))
                        .with_scrollbars(),
                    );
                }
            }
            InstanceDialog::Delete { name } => {
                panel = if self.busy {
                    panel
                        .child(div().text_size(crate::ui::typography::sm()).child(
                            if crate::i18n::is_english(cx) {
                                format!("Deleting “{name}”…")
                            } else {
                                format!("Eliminando «{name}»…")
                            },
                        ))
                        .child(crate::ui::progress::bar(
                            "instance-delete-progress",
                            None,
                            cx,
                        ))
                } else {
                    panel.child(div().child(crate::i18n::localized_format!(
                        cx,
                        "Delete “{name}”? It will be moved to the {trash}.",
                        "¿Eliminar «{name}»? Se moverá a la {trash}.",
                        name = name,
                        trash = crate::platform::trash(cx)
                    )))
                }
            }
        }
        if let Some(message) = &self.message {
            panel = panel.child(crate::ui::motion::notice(
                message,
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.danger))
                    .child(crate::i18n::text(cx, message.as_str())),
                cx,
            ));
        }
        // A deletion in progress cannot be cancelled: only its bar is shown.
        let deleting = self.busy && matches!(dialog, InstanceDialog::Delete { .. });
        panel = panel.when(!deleting, |panel| {
            panel.child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        button(
                            "cancel-instance-dialog",
                            crate::i18n::text(cx, "Cancelar"),
                            self.busy,
                            |this, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            },
                            cx,
                        )
                        .flex_1(),
                    )
                    .child(
                        button(
                            "confirm-instance-dialog",
                            crate::i18n::text(
                                cx,
                                if matches!(dialog, InstanceDialog::Disconnect(_)) {
                                    if crate::i18n::is_english(cx) {
                                        "Confirm"
                                    } else {
                                        "Confirmar"
                                    }
                                } else if matches!(
                                    dialog,
                                    InstanceDialog::Rename { .. } | InstanceDialog::Group { .. }
                                ) {
                                    "Guardar"
                                } else {
                                    "Eliminar"
                                },
                            ),
                            self.busy,
                            |this, _, cx| this.mutate_instance(cx),
                            cx,
                        )
                        .flex_1()
                        .text_color(rgb(
                            if matches!(dialog, InstanceDialog::Delete { .. }) {
                                palette.danger
                            } else {
                                palette.action
                            },
                        )),
                    ),
            )
        });
        Some(
            crate::ui::closing::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .track_focus(&self.dialog_focus)
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" && !this.busy {
                            this.dialog = None;
                            cx.notify();
                            cx.stop_propagation();
                        }
                        if event.keystroke.key == "enter" && !this.busy {
                            this.mutate_instance(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(crate::ui::motion::dialog(panel, cx)),
            )
            .priority(3),
        )
    }
}

/// What a card or library row shows about its game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PlayState {
    Idle,
    /// Downloading/installing before Java starts; 0–1 when measurable.
    Preparing(f32),
    Running,
}

impl Launcher {
    pub(crate) fn play_state(&self, name: &str) -> PlayState {
        if self.launching.as_deref() == Some(name) {
            PlayState::Preparing(self.launch_fraction)
        } else if matches!(
            self.game.state(name),
            Some(noxmera_core::game::GameState::Running { .. })
        ) {
            PlayState::Running
        } else {
            PlayState::Idle
        }
    }
}

/// Short status text for a card, or `None` to keep the version line.
pub(crate) fn play_label(state: PlayState, cx: &gpui::App) -> Option<String> {
    match state {
        PlayState::Idle => None,
        PlayState::Preparing(fraction) if fraction > 0. => Some(crate::i18n::localized_format!(
            cx,
            "Preparing… {percent}%",
            "Preparando… {percent}%",
            percent = (fraction.clamp(0., 1.) * 100.).round() as u32
        )),
        PlayState::Preparing(_) => Some(
            if crate::i18n::is_english(cx) {
                "Preparing…"
            } else {
                "Preparando…"
            }
            .into(),
        ),
        PlayState::Running => Some(
            if crate::i18n::is_english(cx) {
                "Playing"
            } else {
                "En juego"
            }
            .into(),
        ),
    }
}

/// The measured fraction, or `None` while the first step has no total yet.
pub(crate) fn play_fraction(state: PlayState) -> Option<f32> {
    match state {
        PlayState::Preparing(fraction) if fraction > 0. => Some(fraction),
        _ => None,
    }
}
