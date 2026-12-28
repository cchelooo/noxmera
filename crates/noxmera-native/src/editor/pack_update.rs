//! "Check update" of an instance made from a modpack, and its window: the new version, the
//! files CurseForge wants downloaded by hand, and the list of changes to accept.
use super::{InstanceEditor, NetworkRuntime, Section, settings_view::tr};
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{theme, ui::button::button, ui::panels as form};
use gpui::{
    Context, Div, FocusHandle, IntoElement, Render, Task, WeakEntity, Window, div, prelude::*, px,
    rgb,
};
use noxmera_core::{
    InstanceStore,
    game::GameLauncher,
    mod_catalog::{
        DownloadControl,
        modpack::{
            merge::Plan,
            update::{self, Available, ManualUpdate, Preparation},
        },
        safe_project_link,
    },
};
use std::{path::PathBuf, sync::Arc};

impl InstanceEditor {
    pub(super) fn pack_update_action(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        let editor = self.editor.as_ref()?;
        if self.section != Section::Mods || !update::eligible(&editor.document.instance) {
            return None;
        }
        Some(
            crate::ui::button::compact_button(
                "check-modpack-update",
                tr(cx, "Check update", "Buscar actualización"),
                self.busy,
                |this: &mut Self, _, cx| this.check_pack_update(cx),
                cx,
            )
            .debug_selector(|| "check-modpack-update".into()),
        )
    }

    fn check_pack_update(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        // One window per editor: bring back the open one.
        if self.pack_update_window.take().is_some_and(|window| {
            if window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                self.pack_update_window = Some(window);
                true
            } else {
                false
            }
        }) {
            return;
        }
        let store = self.store.clone();
        let target = self.name.clone();
        self.busy = true;
        self.message = Some(
            tr(
                cx,
                "Checking modpack updates…",
                "Buscando actualizaciones del modpack…",
            )
            .to_string(),
        );
        let mut request = self
            .runtime
            .spawn(async move { update::check(&store, target).await });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await.map_err(|error| error.to_string()).and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = None;
                match result {
                    Ok(Some(update)) => this.open_pack_update(update, cx),
                    Ok(None) => this.message = Some(tr(cx,
                        "No newer stable modpack version for this Minecraft version and loader.",
                        "No hay una versión estable más reciente del modpack para este Minecraft y loader.",
                    ).to_string()),
                    Err(error) => this.message = Some(crate::i18n::catalog_error(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_pack_update(&mut self, offer: Available, cx: &mut Context<Self>) {
        let editor = cx.entity().downgrade();
        let store = self.store.clone();
        let game = self.game.clone();
        let runtime = self.runtime.clone();
        cx.defer(move |cx| {
            let Some(owner) = editor.upgrade() else {
                return;
            };
            let title = tr(cx, "Modpack update", "Actualizar modpack");
            let bounds = gpui::Bounds::centered(None, gpui::size(px(640.), px(500.)), cx);
            crate::window_state::open(
                "pack-update",
                cx,
                gpui::WindowOptions {
                    window_min_size: Some(gpui::size(px(400.), px(320.))),
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        appears_transparent: crate::platform::OWN_TITLEBAR,
                        title: Some(title),
                        ..Default::default()
                    }),
                    app_id: Some("com.noxmera.native".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    crate::platform::configure_window(window);
                    let view =
                        cx.new(|cx| PackUpdateWindow::new(offer, store, game, runtime, editor, cx));
                    view.read(cx).focus.clone().focus(window, cx);
                    view
                },
                move |result, cx| {
                    owner.update(cx, |this, cx| {
                        match result {
                            Ok(handle) => this.pack_update_window = Some(handle),
                            Err(error) => this.message = Some(error.to_string()),
                        }
                        cx.notify();
                    });
                },
            );
        });
    }
}

enum Stage {
    Offer,
    Manual(Box<ManualUpdate>),
    Review(Box<Plan>),
    Done,
}

pub(super) struct PackUpdateWindow {
    offer: Available,
    store: InstanceStore,
    game: GameLauncher,
    runtime: NetworkRuntime,
    editor: WeakEntity<InstanceEditor>,
    stage: Stage,
    control: Option<DownloadControl>,
    task: Option<Task<()>>,
    error: Option<String>,
    busy: bool,
    _game_state: Task<()>,
    focus: FocusHandle,
    scroll: gpui::ScrollHandle,
}
impl PackUpdateWindow {
    fn new(
        offer: Available,
        store: InstanceStore,
        game: GameLauncher,
        runtime: NetworkRuntime,
        editor: WeakEntity<InstanceEditor>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            if let Some(control) = this.control.take() {
                control.abort();
            }
            // Its workspace has the whole new pack in it: delete it off the UI thread.
            let stage = std::mem::replace(&mut this.stage, Stage::Done);
            cx.background_executor()
                .spawn(async move { drop(stage) })
                .detach();
        })
        .detach();
        // Applying needs Minecraft closed, so the button follows it.
        let mut changes = game.subscribe();
        let state_task = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            offer,
            store,
            game,
            runtime,
            editor,
            stage: Stage::Offer,
            control: None,
            task: None,
            error: None,
            busy: false,
            _game_state: state_task,
            focus: cx.focus_handle(),
            scroll: gpui::ScrollHandle::new(),
        }
    }

    /// `work` answers with the next stage, and with an error to show in it if there is one
    /// (a wrong file picked by hand keeps the ones already accepted).
    fn start_preparation<F>(
        &mut self,
        work: impl FnOnce(DownloadControl) -> F,
        cx: &mut Context<Self>,
    ) where
        F: std::future::Future<Output = Result<(Preparation, Option<String>), String>>
            + Send
            + 'static,
    {
        self.busy = true;
        self.error = None;
        let control = DownloadControl::default();
        self.control = Some(control.clone());
        let mut request = self.runtime.spawn(work(control));
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.control = None;
                this.busy = false;
                match result {
                    Ok((preparation, error)) => {
                        this.stage = match preparation {
                            Preparation::Ready(plan) => Stage::Review(plan),
                            Preparation::Manual(pack) => Stage::Manual(pack),
                        };
                        this.error = error;
                        this.scroll = gpui::ScrollHandle::new();
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn prepare(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let offer = self.offer.clone();
        let store = self.store.clone();
        self.start_preparation(
            move |control| async move {
                offer
                    .prepare(store, control, Arc::new(|_| {}))
                    .await
                    .map(|prepared| (prepared, None))
            },
            cx,
        );
    }

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr(
                cx,
                "Select downloaded files",
                "Seleccionar archivos descargados",
            )),
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => this.add_files(paths, cx),
                    Ok(Ok(None)) => {}
                    _ => this.error = Some("No se pudieron seleccionar los archivos".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn add_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Stage::Manual(mut manual) = std::mem::replace(&mut self.stage, Stage::Offer) else {
            return;
        };
        let store = self.store.clone();
        self.start_preparation(
            move |control| async move {
                let progress = Arc::new(|_| {});
                if let Err(error) = manual
                    .add_files(paths, control.clone(), progress.clone())
                    .await
                {
                    return Ok((Preparation::Manual(manual), Some(error)));
                }
                if !manual.missing_files().is_empty() {
                    return Ok((Preparation::Manual(manual), None));
                }
                manual
                    .finish(store, control, progress)
                    .await
                    .map(|prepared| (prepared, None))
            },
            cx,
        );
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy || !matches!(&self.stage, Stage::Review(plan) if plan.errors.is_empty()) {
            return;
        }
        let Stage::Review(plan) = std::mem::replace(&mut self.stage, Stage::Offer) else {
            return;
        };
        let store = self.store.clone();
        let game = self.game.clone();
        let editor = self.editor.clone();
        let control = DownloadControl::default();
        self.control = Some(control.clone());
        self.busy = true;
        self.error = None;
        let mut request = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || {
                let _reservation = game.reserve_modification(&plan.target)?;
                let instance = plan.apply(&store, &control)?;
                store
                    .load(&instance.name)
                    .map_err(|error| error.to_string())
            })
            .await
            .map_err(|_| "No se pudo guardar la actualización")?
        });
        // Detached: once the files change, the editor has to know even if this window closed.
        cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            match result {
                Ok(document) => {
                    let _ = editor.update(cx, |editor, cx| {
                        if let Some(draft) = &mut editor.editor {
                            draft.document = document;
                        }
                        editor.message =
                            Some(tr(cx, "Modpack updated.", "Modpack actualizado.").to_string());
                        editor.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                        editor.schedule_review(cx);
                        cx.notify();
                    });
                    let _ = this.update(cx, |this, cx| {
                        this.control = None;
                        this.busy = false;
                        this.stage = Stage::Done;
                        cx.notify();
                    });
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.control = None;
                        this.busy = false;
                        this.error = Some(error);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }
}

impl Render for PackUpdateWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let title = tr(cx, "Modpack update", "Actualizar modpack");
        let mut content = div().flex().flex_col().gap_2();
        if !matches!(self.stage, Stage::Done) {
            content = content.child(div().text_size(crate::ui::typography::lg()).child(format!("{} → {}", self.offer.current, self.offer.latest)))
                .child(form::note(tr(cx,
                    "The author may add or remove mods. Review the official release notes and the changes before updating.",
                    "El autor puede añadir o retirar mods. Revisa las notas oficiales y los cambios antes de actualizar.",
                ), cx))
                .child(button("pack-update-official", tr(cx, "Open official release", "Abrir versión oficial"), false,
                    |this: &mut Self, _, cx| {
                        if safe_project_link(&this.offer.official_url) {
                            cx.open_url(&this.offer.official_url);
                        }
                    }, cx));
            if !self.offer.compatible {
                content = content.child(form::note(tr(cx,
                    "This release requires another Minecraft version or loader. Use a separate instance to try it.",
                    "Esta versión requiere otro Minecraft o loader. Usa una instancia aparte para probarla.",
                ), cx));
            }
        }
        if let Some(error) = &self.error {
            content = content.child(
                div()
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::catalog_error(cx, error)),
            );
        }
        if self.busy {
            content = content.child(form::note(
                tr(
                    cx,
                    "Working on the modpack update…",
                    "Preparando la actualización del modpack…",
                ),
                cx,
            ));
        }
        match &self.stage {
            Stage::Offer => {}
            Stage::Manual(manual) => {
                content = content.child(form::note(tr(cx,
                    "CurseForge requires browser downloads for these files. Select them here after downloading.",
                    "CurseForge requiere descargar estos archivos desde el navegador. Después, selecciónalos aquí.",
                ), cx));
                for (index, file) in manual.missing_files().iter().enumerate() {
                    let url = file.url.clone();
                    content = content.child(button(
                        ("pack-update-manual", index),
                        gpui::SharedString::from(file.name.clone()),
                        !safe_project_link(&url),
                        move |_: &mut Self, _, cx| cx.open_url(&url),
                        cx,
                    ));
                }
            }
            Stage::Review(plan) => {
                if self.game.is_active(&plan.target) {
                    content = content.child(form::note(
                        tr(
                            cx,
                            "Close Minecraft to apply the update.",
                            "Cierra Minecraft para aplicar la actualización.",
                        ),
                        cx,
                    ));
                }
                if plan.details.is_empty() && plan.errors.is_empty() {
                    content = content.child(form::note(
                        tr(
                            cx,
                            "The pack files are already present.",
                            "Los archivos del pack ya están presentes.",
                        ),
                        cx,
                    ));
                }
            }
            Stage::Done => {
                content = content.child(form::note(
                    tr(cx, "Modpack updated.", "Modpack actualizado."),
                    cx,
                ));
            }
        }
        let mut actions = div().flex().flex_wrap().justify_end().gap_2().child(button(
            "pack-update-close",
            if matches!(self.stage, Stage::Done) {
                tr(cx, "Close", "Cerrar")
            } else {
                tr(cx, "Cancel", "Cancelar")
            },
            false,
            |_: &mut Self, window, _| window.remove_window(),
            cx,
        ));
        actions = match &self.stage {
            Stage::Offer if self.offer.compatible => actions.child(button(
                "pack-update-prepare",
                tr(cx, "Prepare review", "Preparar revisión"),
                self.busy,
                |this: &mut Self, _, cx| this.prepare(cx),
                cx,
            )),
            Stage::Manual(_) => actions.child(button(
                "pack-update-add",
                tr(
                    cx,
                    "Select downloaded files",
                    "Seleccionar archivos descargados",
                ),
                self.busy,
                |this: &mut Self, _, cx| this.choose_files(cx),
                cx,
            )),
            Stage::Review(plan) => actions.child(button(
                "pack-update-apply",
                tr(cx, "Update modpack", "Actualizar modpack"),
                self.busy || !plan.errors.is_empty() || self.game.is_active(&plan.target),
                |this: &mut Self, _, cx| this.apply(cx),
                cx,
            )),
            Stage::Offer | Stage::Done => actions,
        };
        let review = match &self.stage {
            Stage::Review(plan) if !plan.errors.is_empty() || !plan.details.is_empty() => Some(
                gpui::uniform_list(
                    "pack-update-changes",
                    plan.errors.len() + plan.details.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let Stage::Review(plan) = &this.stage else {
                            return vec![];
                        };
                        let palette = theme::palette(cx);
                        range
                            .filter_map(|index| {
                                let (line, color) = if let Some(error) = plan.errors.get(index) {
                                    (error, palette.warning)
                                } else {
                                    (plan.details.get(index - plan.errors.len())?, palette.text)
                                };
                                let text = crate::i18n::catalog_error(cx, line);
                                let description = text.clone();
                                Some(
                                    div()
                                        .id(("pack-update-change", index))
                                        .h(px(29.))
                                        .w_full()
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .text_size(crate::ui::typography::xs())
                                        .text_color(rgb(color))
                                        .tooltip(crate::ui::tooltip::description(description))
                                        .tooltip_show_delay(crate::ui::tooltip::DELAY)
                                        .child(div().min_w_0().truncate().child(text)),
                                )
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .min_w_0()
                .with_scrollbars(),
            ),
            _ => None,
        };
        let header = div()
            .id("pack-update-review")
            .when(review.is_none(), |header| {
                header.flex_1().min_h_0().overflow_y_scroll()
            })
            .child(content)
            .with_tracked_scrollbars(&self.scroll);
        let body = div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .font_family(crate::ui::typography::body(cx))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .child(header)
            .children(review)
            .child(actions);
        crate::platform::window_frame(title, None, body, window, cx)
    }
}
