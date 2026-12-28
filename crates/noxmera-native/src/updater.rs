//! Shared update UI. Network and filesystem work never run during rendering.
use crate::updater_helper::InstallMode;
use crate::{
    runtime::{NetworkRuntime, Request},
    theme,
    ui::button::button,
};
use gpui::{App, Context, Div, Entity, Global, Render, Task, Window, div, prelude::*, rgb};
use noxmera_core::updater::{self, AvailableUpdate, CheckResult, PreparedUpdate};
use std::path::PathBuf;

pub struct Updates(pub Entity<UpdateManager>);
impl Global for Updates {}
enum Phase {
    Idle,
    Checking,
    NoRelease,
    Current,
    Available(AvailableUpdate),
    Downloading(AvailableUpdate, u64, u64),
    Ready(PreparedUpdate),
    Preparing,
    Cancelling,
    Scheduled {
        directory: PathBuf,
        version: String,
        mode: InstallMode,
    },
    Error(String),
}
pub struct UpdateManager {
    root: PathBuf,
    runtime: NetworkRuntime,
    phase: Phase,
    task: Option<Task<()>>,
}
use crate::i18n::tr_shared as tr;
pub fn init(root: PathBuf, runtime: NetworkRuntime, automatic: bool, cx: &mut App) {
    let entity = cx.new(|_| UpdateManager {
        root,
        runtime,
        phase: Phase::Idle,
        task: None,
    });
    cx.set_global(Updates(entity.clone()));
    if automatic && cfg!(target_os = "windows") {
        entity.update(cx, |manager, cx| manager.check(cx));
    }
}
pub fn panel(cx: &App) -> Div {
    div().children(cx.try_global::<Updates>().map(|updates| updates.0.clone()))
}
pub fn available(cx: &App) -> bool {
    cx.try_global::<Updates>().is_some_and(|updates| {
        matches!(
            updates.0.read(cx).phase,
            Phase::Available(_)
                | Phase::Downloading(..)
                | Phase::Ready(_)
                | Phase::Scheduled { .. }
        )
    })
}

pub fn blocks_exit(cx: &App) -> bool {
    cx.try_global::<Updates>().is_some_and(|updates| {
        matches!(
            updates.0.read(cx).phase,
            Phase::Downloading(..) | Phase::Preparing | Phase::Cancelling
        )
    })
}

pub fn action_label(cx: &App) -> gpui::SharedString {
    if cx
        .try_global::<Updates>()
        .is_some_and(|updates| matches!(updates.0.read(cx).phase, Phase::Scheduled { .. }))
    {
        tr(
            cx,
            "Update pending — view details",
            "Actualización pendiente — ver detalles",
        )
    } else {
        tr(
            cx,
            "Noxmera update available — view details",
            "Actualización de Noxmera disponible — ver detalles",
        )
    }
}

/// Close through normal window callbacks, including Java cancellation. A parent
/// blocked by a child gets another close request when that child actually exits.
pub fn continue_restart(cx: &mut App) {
    if !cx.try_global::<Updates>().is_some_and(|updates| {
        matches!(
            updates.0.read(cx).phase,
            Phase::Scheduled {
                mode: InstallMode::Restart,
                ..
            }
        )
    }) {
        return;
    }
    cx.defer(|cx| {
        if !cx.try_global::<Updates>().is_some_and(|updates| {
            matches!(
                updates.0.read(cx).phase,
                Phase::Scheduled {
                    mode: InstallMode::Restart,
                    ..
                }
            )
        }) {
            return;
        }
        for handle in cx.windows().into_iter().rev() {
            let _ = handle.update(cx, |_, window, _| {
                #[cfg(target_os = "windows")]
                crate::platform::request_window_close(window);
                #[cfg(not(target_os = "windows"))]
                window.remove_window();
            });
        }
        crate::launch_ui::quit_if_idle(cx);
    });
}
impl UpdateManager {
    fn changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.refresh_windows();
    }
    fn check(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.phase,
            Phase::Checking
                | Phase::Downloading(..)
                | Phase::Preparing
                | Phase::Cancelling
                | Phase::Scheduled { .. }
        ) {
            return;
        }
        if !cfg!(target_os = "windows") {
            self.phase = Phase::Error("Las actualizaciones integradas requieren Windows".into());
            self.changed(cx);
            return;
        }
        let mut request = self.runtime.spawn(updater::check(updater::CURRENT_VERSION));
        self.phase = Phase::Checking;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "No se pudo terminar la consulta de actualizaciones".into())
                .and_then(|r| r);
            let _ = this.update(cx, |this, cx| {
                this.phase = match result {
                    Ok(CheckResult::NoRelease) => Phase::NoRelease,
                    Ok(CheckResult::UpToDate) => Phase::Current,
                    Ok(CheckResult::Available(update)) => Phase::Available(*update),
                    Err(error) => {
                        log::warn!("Updater check: {error}");
                        Phase::Error(error)
                    }
                };
                this.changed(cx);
            });
        }));
        self.changed(cx);
    }
    fn download(&mut self, mode: InstallMode, cx: &mut Context<Self>) {
        let Phase::Available(update) = &self.phase else {
            return;
        };
        let update = update.clone();
        let root = self.root.clone();
        let (send, mut receive) = tokio::sync::mpsc::channel(1);
        let mut request: Request<_> = self.runtime.spawn(async move {
            updater::download(&root, update, move |done, total| {
                let _ = send.try_send((done, total));
            })
            .await
        });
        let Phase::Available(update) = &self.phase else {
            return;
        };
        self.phase = Phase::Downloading(update.clone(), 0, update.manifest.size);
        self.task = Some(cx.spawn(async move |this, cx| {
            while let Some((done, total)) = receive.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if let Phase::Downloading(_, current, size) = &mut this.phase {
                        *current = done;
                        *size = total;
                        this.changed(cx);
                    }
                });
            }
            let result = (&mut request.handle)
                .await
                .map_err(|_| "No se pudo terminar la descarga".into())
                .and_then(|r| r);
            let _ = this.update(cx, |this, cx| {
                this.phase = match result {
                    Ok(prepared) => Phase::Ready(prepared),
                    Err(error) => Phase::Error(error),
                };
                if matches!(this.phase, Phase::Ready(_)) {
                    this.prepare_install(mode, cx);
                }
                this.changed(cx);
                cx.defer(crate::launch_ui::quit_if_idle);
            });
        }));
        self.changed(cx);
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.phase,
            Phase::Preparing
                | Phase::Cancelling
                | Phase::Scheduled {
                    mode: InstallMode::Restart,
                    ..
                }
        ) {
            return;
        }
        if let Phase::Scheduled { directory, .. } = &self.phase {
            let directory = directory.clone();
            self.phase = Phase::Cancelling;
            let work = cx.background_executor().spawn(async move {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(directory.join("cancel"))
                    .map(|_| ())
            });
            self.task = Some(cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.phase = match result {
                        Ok(()) => Phase::Idle,
                        Err(_) => {
                            Phase::Error("No se pudo cancelar la actualización preparada".into())
                        }
                    };
                    this.changed(cx);
                    cx.defer(crate::launch_ui::quit_if_idle);
                });
            }));
        } else {
            self.task = None;
            self.phase = match std::mem::replace(&mut self.phase, Phase::Idle) {
                Phase::Downloading(update, ..) => Phase::Available(update),
                _ => Phase::Idle,
            };
        }
        self.changed(cx);
    }
    fn schedule(&mut self, mode: InstallMode, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Available(_) | Phase::Ready(_)) {
            return;
        }
        let (title, description, confirm) = match mode {
            InstallMode::OnExit => (
                tr(
                    cx,
                    "Update Noxmera when you close it?",
                    "¿Actualizar Noxmera al cerrar?",
                ),
                tr(
                    cx,
                    "The update will be downloaded and remain pending until you close Noxmera and finish your games. Noxmera will stay closed after installation.",
                    "La actualización se descargará y quedará pendiente hasta que cierres Noxmera y termines tus partidas. Noxmera permanecerá cerrado después de instalarla.",
                ),
                tr(cx, "Update on exit", "Actualizar al cerrar"),
            ),
            InstallMode::Restart => (
                tr(
                    cx,
                    "Update and restart Noxmera?",
                    "¿Actualizar y reiniciar Noxmera?",
                ),
                tr(
                    cx,
                    "After downloading, Noxmera will close, install the update and reopen. If Minecraft is running, installation will wait until it finishes. Your instances and settings will be kept.",
                    "Tras la descarga, Noxmera se cerrará, instalará la actualización y volverá a abrirse. Si Minecraft está abierto, la instalación esperará a que termine. Se conservarán tus instancias y ajustes.",
                ),
                tr(cx, "Update and restart", "Actualizar y reiniciar"),
            ),
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some(&description),
            &[tr(cx, "Cancel", "Cancelar").as_ref(), confirm.as_ref()],
            cx,
        );
        self.task = Some(cx.spawn(async move |this, cx| {
            if !matches!(answer.await, Ok(1)) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if matches!(this.phase, Phase::Available(_)) {
                    this.download(mode, cx);
                } else {
                    this.prepare_install(mode, cx);
                }
            });
        }));
    }
    fn prepare_install(&mut self, mode: InstallMode, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Ready(_)) {
            return;
        }
        let Phase::Ready(prepared) = std::mem::replace(&mut self.phase, Phase::Preparing) else {
            return;
        };
        let version = prepared.update.manifest.version.clone();
        let english = crate::i18n::is_english(cx);
        let work = cx
            .background_executor()
            .spawn(async move { crate::updater_helper::prepare(prepared, mode, english) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.phase = match result {
                    Ok(directory) => Phase::Scheduled {
                        directory,
                        version,
                        mode,
                    },
                    Err(error) => Phase::Error(error),
                };
                this.changed(cx);
                cx.defer(|cx| {
                    continue_restart(cx);
                    crate::launch_ui::quit_if_idle(cx);
                });
            });
        }));
        self.changed(cx);
    }
    fn install_actions(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(
                button(
                    "updates-on-exit",
                    tr(cx, "Update on exit", "Actualizar al cerrar"),
                    false,
                    |this: &mut Self, window, cx| this.schedule(InstallMode::OnExit, window, cx),
                    cx,
                )
                .debug_selector(|| "updates-on-exit".into()),
            )
            .child(
                button(
                    "updates-restart",
                    tr(cx, "Update and restart", "Actualizar y reiniciar"),
                    false,
                    |this: &mut Self, window, cx| this.schedule(InstallMode::Restart, window, cx),
                    cx,
                )
                .debug_selector(|| "updates-restart".into()),
            )
    }
}
impl Render for UpdateManager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let busy = matches!(
            self.phase,
            Phase::Checking | Phase::Downloading(..) | Phase::Preparing | Phase::Cancelling
        );
        let mut view = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(crate::ui::typography::sm())
            .child(format!("Noxmera {}", updater::CURRENT_VERSION));
        let message = match &self.phase {
            Phase::Idle => tr(
                cx,
                "Updates are downloaded from the official Noxmera releases.",
                "Las actualizaciones se descargan de las publicaciones oficiales de Noxmera.",
            ),
            Phase::Checking => tr(cx, "Checking for updates…", "Buscando actualizaciones…"),
            Phase::NoRelease => tr(
                cx,
                "There are no published versions yet.",
                "Todavía no hay versiones publicadas.",
            ),
            Phase::Current => tr(cx, "Noxmera is up to date.", "Noxmera está actualizado."),
            Phase::Available(update) => format!(
                "{} {}",
                tr(cx, "New version:", "Nueva versión:"),
                update.manifest.version
            )
            .into(),
            Phase::Downloading(_, done, total) => format!(
                "{} {}%",
                tr(cx, "Downloading:", "Descargando:"),
                done.saturating_mul(100) / (*total).max(1)
            )
            .into(),
            Phase::Ready(prepared) => format!(
                "{} {}",
                tr(cx, "Download verified:", "Descarga verificada:"),
                prepared.update.manifest.version
            )
            .into(),
            Phase::Preparing => tr(cx, "Preparing the installer…", "Preparando el instalador…"),
            Phase::Cancelling => tr(
                cx,
                "Cancelling the pending update…",
                "Cancelando la actualización pendiente…",
            ),
            Phase::Scheduled {
                mode: InstallMode::Restart,
                ..
            } => tr(
                cx,
                "Closing Noxmera to update and restart…",
                "Cerrando Noxmera para actualizar y reiniciar…",
            ),
            Phase::Scheduled {
                version,
                mode: InstallMode::OnExit,
                ..
            } => format!(
                "{} {version}. {}",
                tr(cx, "Update pending:", "Actualización pendiente:"),
                tr(
                    cx,
                    "It will be installed when you close Noxmera. Noxmera will stay closed.",
                    "Se instalará al cerrar Noxmera. Noxmera permanecerá cerrado."
                )
            )
            .into(),
            Phase::Error(error) => error.clone().into(),
        };
        view = view.child(
            div()
                .id("updates-status")
                .role(gpui::Role::Label)
                .aria_label(message.clone())
                .debug_selector(|| "updates-status".into())
                .text_color(rgb(if matches!(self.phase, Phase::Error(_)) {
                    palette.warning
                } else {
                    palette.muted
                }))
                .child(crate::i18n::shown(cx, &message)),
        );
        let progress = match &self.phase {
            Phase::Checking | Phase::Preparing | Phase::Cancelling => Some(None),
            Phase::Downloading(_, done, total) if *total > 0 => {
                Some(Some(*done as f32 / *total as f32))
            }
            Phase::Downloading(..) => Some(None),
            _ => None,
        };
        if let Some(fraction) = progress {
            view = view.child(crate::ui::progress::bar("updates-progress", fraction, cx));
        }
        let notes = match &self.phase {
            Phase::Available(update) => Some(&update.manifest.notes),
            Phase::Ready(prepared) => Some(&prepared.update.manifest.notes),
            _ => None,
        };
        if let Some(notes) = notes.filter(|notes| !notes.is_empty()) {
            view = view.child(
                div()
                    .max_h(gpui::px(120.))
                    .overflow_hidden()
                    .child(notes.clone()),
            );
        }
        let scheduled = matches!(self.phase, Phase::Scheduled { .. });
        let mut controls = div().flex().flex_wrap().justify_end().gap_2().child(
            button(
                "updates-check",
                tr(cx, "Check now", "Comprobar ahora"),
                busy || scheduled,
                |this: &mut Self, _, cx| this.check(cx),
                cx,
            )
            .debug_selector(|| "updates-check".into()),
        );
        let release_url = match &self.phase {
            Phase::Available(update) => Some(update.release_url()),
            Phase::Ready(prepared) => Some(prepared.update.release_url()),
            _ => None,
        };
        if let Some(url) = release_url {
            controls = controls.child(button(
                "updates-notes",
                tr(cx, "Release notes", "Notas de la versión"),
                false,
                move |_: &mut Self, _, cx| cx.open_url(&url),
                cx,
            ));
        }
        if matches!(self.phase, Phase::Available(_) | Phase::Ready(_)) {
            controls = controls.child(self.install_actions(cx));
        }
        if matches!(
            self.phase,
            Phase::Checking
                | Phase::Downloading(..)
                | Phase::Scheduled {
                    mode: InstallMode::OnExit,
                    ..
                }
        ) {
            controls = controls.child(button(
                "updates-cancel",
                tr(cx, "Cancel", "Cancelar"),
                false,
                |this: &mut Self, _, cx| this.cancel(cx),
                cx,
            ));
        }
        view.child(controls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct ActionsView {
        manager: Entity<UpdateManager>,
    }
    impl Render for ActionsView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().w_full().text_size(crate::ui::typography::sm()).child(
                self.manager
                    .update(cx, |manager, cx| manager.install_actions(cx)),
            )
        }
    }
    #[gpui::test]
    fn update_actions_keep_exit_left_and_restart_right_in_both_languages(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let window = cx.open_window(gpui::size(gpui::px(560.), gpui::px(160.)), |_, cx| {
            ActionsView {
                manager: cx.new(|_| UpdateManager {
                    root: root.path().into(),
                    runtime: NetworkRuntime::new().unwrap(),
                    phase: Phase::Idle,
                    task: None,
                }),
            }
        });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        for language in [theme::Language::English, theme::Language::Spanish] {
            cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
            for width in [560., 420., 360.] {
                visual.simulate_resize(gpui::size(gpui::px(width), gpui::px(160.)));
                cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
                let left = visual.debug_bounds("updates-on-exit").unwrap();
                let right = visual.debug_bounds("updates-restart").unwrap();
                if width >= 420. {
                    assert_eq!(left.top(), right.top());
                    assert!(left.right() <= right.left(), "{width}: {left:?} {right:?}");
                } else {
                    assert!(
                        left.top() <= right.top(),
                        "Exit stays before restart when wrapping"
                    );
                }
                assert!(left.left() >= gpui::px(0.) && left.right() <= gpui::px(width));
                assert!(right.right() <= gpui::px(width));
            }
        }
    }
    #[gpui::test]
    fn restart_closes_windows_but_exit_mode_keeps_them_open(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            crate::application_lifecycle::configure(cx);
            cx.set_global(theme::Theme::default_at(root.path()));
            init(
                root.path().into(),
                NetworkRuntime::new().unwrap(),
                false,
                cx,
            );
        });
        let manager = cx.read(|cx| cx.global::<Updates>().0.clone());
        let _first = cx.add_window(|_, _| gpui::Empty);
        let _second = cx.add_window(|_, _| gpui::Empty);
        manager.update(cx, |manager, _| {
            manager.phase = Phase::Scheduled {
                directory: root.path().into(),
                version: "9.0.0".into(),
                mode: InstallMode::OnExit,
            }
        });
        cx.update(continue_restart);
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| cx.windows().len()), 2);
        manager.update(cx, |manager, _| manager.phase = Phase::Preparing);
        assert!(cx.read(blocks_exit));
        manager.update(cx, |manager, _| {
            manager.phase = Phase::Scheduled {
                directory: root.path().into(),
                version: "9.0.0".into(),
                mode: InstallMode::Restart,
            }
        });
        cx.update(continue_restart);
        cx.run_until_parked();
        assert!(cx.read(|cx| cx.windows().is_empty()));
    }
    #[gpui::test]
    fn disabled_startup_is_idle_and_scheduled_cancellation_preserves_user_files(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            init(
                root.path().into(),
                NetworkRuntime::new().unwrap(),
                false,
                cx,
            );
        });
        let manager = cx.read(|cx| cx.global::<Updates>().0.clone());
        manager.read_with(cx, |manager, _| {
            assert!(matches!(manager.phase, Phase::Idle));
            assert!(manager.task.is_none());
        });
        let window = cx.open_window(gpui::size(gpui::px(600.), gpui::px(260.)), |_, _| {
            UpdateManager {
                root: root.path().into(),
                runtime: NetworkRuntime::new().unwrap(),
                phase: Phase::NoRelease,
                task: None,
            }
        });
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(window.into(), cx)
                .debug_bounds("updates-check")
                .is_some()
        );
        std::fs::write(root.path().join("keep.txt"), "user data").unwrap();
        manager.update(cx, |manager, cx| {
            manager.phase = Phase::Scheduled {
                directory: root.path().into(),
                version: "0.1.2".into(),
                mode: InstallMode::OnExit,
            };
            manager.check(cx);
            assert!(matches!(manager.phase, Phase::Scheduled { .. }));
            manager.cancel(cx);
        });
        cx.run_until_parked();
        assert!(root.path().join("cancel").is_file());
        assert_eq!(
            std::fs::read_to_string(root.path().join("keep.txt")).unwrap(),
            "user data"
        );
        manager.read_with(cx, |manager, _| {
            assert!(matches!(manager.phase, Phase::Idle))
        });
    }
}
