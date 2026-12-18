//! Launching from the editor: the console, the start and exit states, the checks before a
//! launch and Kill.
use super::*;

impl InstanceEditor {
    pub(crate) fn present_exit(
        &mut self,
        settings: &noxmera_core::instance_options::LaunchSettings,
        result: &Result<i32, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presentation =
            settings.exit_presentation(result != &Ok(0), self.game.has_active_games());
        self.analyze_exit(result != &Ok(0), cx);
        if presentation.show_console {
            self.show_console(false, cx);
        } else if presentation.close_console && self.showing_console() {
            window.remove_window();
        }
        if presentation.quit_launcher {
            cx.quit();
        }
    }
    /// The console's status and whether the last exit is being explained.
    #[cfg(test)]
    pub(crate) fn exit_shown(&self, cx: &gpui::App) -> (Option<String>, bool) {
        let status = self.console.read(cx).status_text().map(str::to_owned);
        (status, self.crash_task.is_some())
    }
    pub(crate) fn showing_console(&self) -> bool {
        self.section == Section::Console
    }
    pub fn show_console(&mut self, preparing: bool, cx: &mut Context<Self>) {
        if let Some(screenshots) = &self.screenshots {
            screenshots.update(cx, |pane, cx| pane.visible(false, cx));
        }
        self.section = Section::Console;
        self.console.update(cx, |console, cx| {
            if preparing {
                console.preparing(cx);
            }
            console.visible(true, cx);
        });
        cx.notify();
    }
    pub fn console_started(&mut self, cx: &mut Context<Self>) {
        self.console.update(cx, |console, cx| console.started(cx));
    }
    pub fn console_status(&mut self, message: String, failed: bool, cx: &mut Context<Self>) {
        self.console
            .update(cx, |console, cx| console.status(message, failed, cx));
    }
    pub fn console_progress(
        &mut self,
        progress: noxmera_core::game::PreparationProgress,
        cx: &mut Context<Self>,
    ) {
        self.console
            .update(cx, |console, cx| console.progress(progress, cx));
    }
    pub(super) fn launch(&mut self, cx: &mut Context<Self>) {
        self.launch_target(None, cx);
    }
    pub(super) fn launch_target(&mut self, server: Option<String>, cx: &mut Context<Self>) {
        self.launch_target_checked(server, true, cx);
    }
    /// After the CurseForge files: ask once about memory when the instance has less
    /// than its modpack recommends, then launch. An answer reloads the settings view.
    fn advise_then_launch(&mut self, server: Option<String>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let read = (store.clone(), self.name.clone());
        let work = cx
            .background_executor()
            .spawn(async move { crate::memory_advice::advice(&read.0, &read.1) });
        cx.spawn(async move |this, cx| {
            let advice = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(advice) = advice else {
                    this.launch_target_checked(server, false, cx);
                    return;
                };
                let target = cx.entity().downgrade();
                crate::memory_advice::open(
                    store,
                    advice,
                    Box::new(move |cx| {
                        let _ = target.update(cx, |this, cx| {
                            this.reload(this.name.clone(), cx);
                            this.launch_target_checked(server, false, cx);
                        });
                    }),
                    cx,
                );
            });
        })
        .detach();
    }
    /// `check`: first look for CurseForge-only files a modpack still needs.
    pub(super) fn launch_target_checked(
        &mut self,
        server: Option<String>,
        check: bool,
        cx: &mut Context<Self>,
    ) {
        if self.busy
            || self.launching
            || self.game.is_active(&self.name)
            || crate::global::launch_gate::waiting(&self.name, cx)
        {
            return;
        }
        if check {
            let store = self.store.clone();
            let name = self.name.clone();
            let read = (store.clone(), name.clone());
            let work = cx
                .background_executor()
                .spawn(async move { crate::checker_window::pending(&read.0, &read.1) });
            cx.spawn(async move |this, cx| {
                let pending = work.await;
                let _ = this.update(cx, |this, cx| {
                    if pending.is_empty() {
                        this.advise_then_launch(server, cx);
                        return;
                    }
                    let target = cx.entity().downgrade();
                    crate::checker_window::open(
                        store,
                        name,
                        pending,
                        this.runtime.clone(),
                        Box::new(move |cx| {
                            let _ =
                                target.update(cx, |this, cx| this.advise_then_launch(server, cx));
                        }),
                        cx,
                    );
                });
            })
            .detach();
            return;
        }
        self.launching = true;
        self.crash = None;
        self.message = None;
        if self.editor.as_ref().is_none_or(|editor| {
            cx.global::<crate::settings::Preferences>()
                .0
                .resolve_launch(&editor.document.instance.launch_settings)
                .console()
                .show_on_launch
        }) {
            self.show_console(true, cx);
        } else {
            self.console.update(cx, |console, cx| console.preparing(cx));
        }
        let game = self.game.clone();
        let store = self.store.clone();
        let name = self.name.clone();
        let accounts = self.accounts.clone();
        let lifecycle_name = name.clone();
        let launch_policy = self
            .editor
            .as_ref()
            .map(|editor| {
                cx.global::<crate::settings::Preferences>()
                    .0
                    .resolve_launch(&editor.document.instance.launch_settings)
            })
            .unwrap_or_default();
        let (sender, mut progress) =
            tokio::sync::watch::channel(noxmera_core::game::PreparationProgress::default());
        let mut request = self.runtime.spawn(async move {
            let callback: noxmera_core::game::PreparationCallback =
                std::sync::Arc::new(move |message| {
                    let _ = sender.send(message);
                });
            if let Some(server) = server {
                game.launch_server(store, name, callback, server).await
            } else {
                game.launch(store, name, callback).await
            }
        });
        // Closing this editor does not cancel preparation or terminate its game.
        // The core reservation still prevents duplicate launches after reopening.
        cx.spawn(async move |this, cx| {
            while progress.changed().await.is_ok() {
                let message = progress.borrow_and_update().clone();
                let _ = this.update(cx, |this, cx| {
                    this.console
                        .update(cx, |console, cx| console.progress(message, cx))
                });
            }
            let started = match (&mut request.handle).await {
                Ok(Ok(started)) => started,
                result => {
                    let error = match result {
                        Ok(Err(error)) => error,
                        _ => "La preparación del juego se interrumpió".into(),
                    };
                    crate::launch_ui::failed(lifecycle_name, launch_policy, error.clone(), cx);
                    let _ = this.update(cx, |this, cx| {
                        this.launching = false;
                        this.adopt_document(cx);
                        this.message =
                            (this.section != Section::Console).then(|| error.to_string());
                        this.console_status(error.to_string(), true, cx);
                        cx.notify();
                    });
                    return;
                }
            };
            let settings = started.settings.clone();
            crate::launch_ui::started(lifecycle_name.clone(), settings.clone(), cx);
            accounts.update(cx, |accounts, cx| accounts.reload(cx));
            let _ = this.update(cx, |this, cx| {
                this.launching = false;
                // "Update & launch" may have changed the loader version.
                this.adopt_document(cx);
                this.console_started(cx);
                this.console_status(
                    crate::i18n::localized_format!(
                        cx,
                        "Minecraft started (PID {})",
                        "Minecraft iniciado (PID {})",
                        started.pid
                    ),
                    false,
                    cx,
                );
                cx.notify();
            });
            if let Ok(result) = started.exit.await {
                crate::launch_ui::exited(lifecycle_name, settings, result.clone(), cx);
                let _ = this.update(cx, |this, cx| {
                    let message = match result {
                        Ok(0) => crate::i18n::text(cx, "Minecraft cerrado").to_string(),
                        Ok(code) => crate::i18n::localized_format!(
                            cx,
                            "Minecraft exited with code {code}. Check the full log.",
                            "Minecraft terminó con código {code}. Revisa el registro completo.",
                            code = code
                        ),
                        Err(error) => error,
                    };
                    this.console_status(message, false, cx);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn kill(&mut self, cx: &mut Context<Self>) {
        if self.killing || !matches!(self.game.state(&self.name), Some(GameState::Running { .. })) {
            return;
        }
        self.killing = true;
        self.message = None;
        let game = self.game.clone();
        let name = self.name.clone();
        let mut request = self.runtime.spawn(async move { game.kill(&name).await });
        self.kill_task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.killing = false;
                this.message = Some(match result {
                    Ok(Ok(())) => "Minecraft terminado".into(),
                    Ok(Err(error)) => error,
                    Err(_) => "No se pudo terminar Minecraft".into(),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }
}
