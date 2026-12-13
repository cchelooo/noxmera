use crate::{theme, ui::button::button};
use gpui::{Context, EventEmitter, FocusHandle, Render, Task, div, prelude::*, px, rgb};
use noxmera_core::{
    InstanceStore,
    game::GameLauncher,
    instance_import::{ImportProgress, export_zip},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct CloseExport;
pub struct ExportPanel {
    focus: FocusHandle,
    name: String,
    target: PathBuf,
    busy: bool,
    cancel: Arc<AtomicBool>,
    progress: ImportProgress,
    result: Option<Result<(), String>>,
    task: Option<Task<()>>,
}
impl EventEmitter<CloseExport> for ExportPanel {}
impl Drop for ExportPanel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
use crate::i18n::tr;
impl ExportPanel {
    pub fn new(
        store: InstanceStore,
        game: GameLauncher,
        name: String,
        target: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            focus: cx.focus_handle(),
            name: name.clone(),
            target: target.clone(),
            busy: true,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: ImportProgress::default(),
            result: None,
            task: None,
        };
        let control = this.cancel.clone();
        let (sender, mut progress) = tokio::sync::watch::channel(ImportProgress::default());
        let work = cx.background_executor().spawn(async move {
            let _reservation = game.reserve_modification(&name)?;
            export_zip(&store, &name, &target, &control, |state| {
                let _ = sender.send(state);
            })
        });
        this.task = Some(cx.spawn(async move |this, cx| {
            while progress.changed().await.is_ok() {
                let state = progress.borrow_and_update().clone();
                let _ = this.update(cx, |this, cx| {
                    this.progress = state;
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.result = Some(result);
                cx.notify();
            });
        }));
        this
    }
    fn close_or_cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.cancel.store(true, Ordering::Relaxed);
        } else {
            cx.emit(CloseExport);
        }
        cx.notify();
    }
}
impl Render for ExportPanel {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if window
            .focused(cx)
            .is_none_or(|focus| !self.focus.contains_focused(window, cx) && focus != self.focus)
        {
            self.focus.focus(window, cx);
        }
        let fraction = self.progress.fraction();
        let status = match &self.result {
            Some(Ok(())) => tr(
                cx,
                "ZIP exported. You can import it in Prism or Noxmera.",
                "ZIP exportado. Puedes importarlo en Prism o Noxmera.",
            ),
            Some(Err(error)) => error.clone(),
            None if self.cancel.load(Ordering::Relaxed) => tr(cx, "Cancelling…", "Cancelando…"),
            None if self.progress.total_files == 0 => {
                tr(cx, "Preparing export…", "Preparando exportación…")
            }
            None => crate::instance_import::progress_label(&self.progress, cx),
        };
        div()
            .id("export-panel")
            .track_focus(&self.focus)
            .w(px(440.))
            .max_w_full()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .text_color(rgb(palette.text))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_or_cancel(cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &crate::CloseWindow, _, cx| {
                this.close_or_cancel(cx);
                cx.stop_propagation();
            }))
            .child(div().text_size(crate::ui::typography::lg()).child(tr(
                cx,
                "Export ZIP",
                "Exportar ZIP",
            )))
            .child(div().truncate().child(self.name.clone()))
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .truncate()
                    .child(crate::ui::path_display::display(&self.target)),
            )
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .child(crate::i18n::shown(cx, &status)),
            )
            .when(self.busy, |panel| {
                panel
                    .child(crate::ui::progress::bar(
                        "export-progress",
                        Some(fraction),
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .truncate()
                            .child(self.progress.file.clone()),
                    )
            })
            .child(div().flex().justify_end().child(button(
                "export-close",
                tr(
                    cx,
                    if self.busy { "Cancel" } else { "Close" },
                    if self.busy { "Cancelar" } else { "Cerrar" },
                ),
                self.busy && self.cancel.load(Ordering::Relaxed),
                |this, _, cx| this.close_or_cancel(cx),
                cx,
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::{Instance, LauncherPaths, instance_import::inspect_zip};
    #[gpui::test]
    fn export_dialog_finishes_zip_and_cancel_is_available_in_short_window(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        store
            .create(&Instance::new("Fixture".into(), "26.3".into()))
            .unwrap();
        let target = root.path().join("Fixture.zip");
        let window = cx.open_window(gpui::size(px(480.), px(320.)), |_, cx| {
            ExportPanel::new(
                store,
                GameLauncher::default(),
                "Fixture".into(),
                target.clone(),
                cx,
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert!(matches!(this.result, Some(Ok(()))));
            })
            .unwrap();
        assert_eq!(inspect_zip(&target).unwrap().instance.version, "26.3");
        window
            .update(cx, |this, _, _| {
                this.busy = true;
                this.result = None;
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        window
            .read_with(cx, |this, _| assert!(this.cancel.load(Ordering::Relaxed)))
            .unwrap();
    }
    #[gpui::test]
    fn export_dialog_cannot_export_reserved_instance(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        store
            .create(&Instance::new("Fixture".into(), "26.3".into()))
            .unwrap();
        let game = GameLauncher::default();
        let _reservation = game.reserve_modification("Fixture").unwrap();
        let target = root.path().join("Fixture.zip");
        let window = cx.open_window(gpui::size(px(480.), px(320.)), |_, cx| {
            ExportPanel::new(store, game, "Fixture".into(), target.clone(), cx)
        });
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert!(matches!(this.result, Some(Err(_))));
            })
            .unwrap();
        assert!(!target.exists());
    }
}
