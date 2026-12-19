//! Virtualized stdout/stderr viewer. Reading exists only while this section is visible.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{runtime::NetworkRuntime, theme, ui::button::checkbox};
use gpui::{
    Context, Render, Role, Task, UniformListScrollHandle, Window, div, prelude::*, px, rgb,
    uniform_list,
};
use noxmera_core::{
    InstanceStore,
    game::{
        GameLauncher, GameState,
        console::{LogBuffer, LogTail},
    },
};
use std::time::Duration;

fn console_preferences(cx: &gpui::App) -> noxmera_core::launcher_settings::ConsoleSettings {
    cx.try_global::<crate::settings::Preferences>()
        .map(|preferences| preferences.0.console.clone())
        .unwrap_or_default()
}

pub struct Console {
    focus: gpui::FocusHandle,
    /// Follow logs and Open full log (`render_controls`).
    controls_focus: gpui::FocusHandle,
    store: InstanceStore,
    name: String,
    game: GameLauncher,
    runtime: NetworkRuntime,
    buffer: LogBuffer,
    scroll: UniformListScrollHandle,
    follow: bool,
    visible: bool,
    waiting: bool,
    status: Option<String>,
    preparation: Option<noxmera_core::game::PreparationProgress>,
    state: Option<GameState>,
    skipped: u64,
    task: Option<Task<()>>,
}
impl Console {
    pub fn new(
        store: InstanceStore,
        name: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        cx: &mut Context<Self>,
    ) -> Self {
        let preferences = console_preferences(cx);
        let mut buffer = LogBuffer::default();
        buffer.set_policy(preferences.history_limit, preferences.stop_on_overflow);
        Self {
            focus: cx.focus_handle(),
            controls_focus: cx.focus_handle(),
            store,
            name,
            game,
            runtime,
            buffer,
            scroll: UniformListScrollHandle::new(),
            follow: true,
            visible: false,
            waiting: false,
            status: None,
            preparation: None,
            state: None,
            skipped: 0,
            task: None,
        }
    }
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.task = None;
        if visible {
            self.start(cx);
        }
        cx.notify();
    }
    pub fn preparing(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.buffer.clear();
        self.skipped = 0;
        self.waiting = true;
        self.status = Some("Preparando Minecraft…".into());
        self.preparation = Some(Default::default());
        self.follow = true;
        if self.visible {
            self.start(cx);
        }
        cx.notify();
    }
    pub fn started(&mut self, cx: &mut Context<Self>) {
        self.preparation = None;
        self.waiting = false;
        self.task = None;
        if self.visible {
            self.start(cx);
        }
        cx.notify();
    }
    #[cfg(test)]
    pub fn status_text(&self) -> Option<&str> {
        self.status.as_deref()
    }
    pub fn status(&mut self, status: String, failed: bool, cx: &mut Context<Self>) {
        self.status = Some(status);
        if failed {
            self.preparation = None;
            self.task = None;
            self.waiting = false;
            self.state = None;
        }
        cx.notify();
    }
    pub fn progress(
        &mut self,
        value: noxmera_core::game::PreparationProgress,
        cx: &mut Context<Self>,
    ) {
        self.status = None;
        self.preparation = Some(value);
        cx.notify();
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        let mut waiting = self.waiting;
        let (sender, mut events) = tokio::sync::mpsc::channel(1);
        let mut request = self.runtime.spawn(async move {
            let mut tail = LogTail::new(true);
            let mut generation = None;
            loop {
                let state = game.state(&name);
                let read = match state {
                    Some(GameState::Preparing) => {
                        waiting = true;
                        false
                    }
                    Some(GameState::Running {
                        generation: current,
                        ..
                    }) => {
                        if waiting || generation.is_some_and(|old| old != current) {
                            tail = LogTail::new(false);
                        }
                        waiting = false;
                        generation = Some(current);
                        true
                    }
                    None | Some(GameState::Modifying) => !waiting,
                };
                let result = if read {
                    let store = store.clone();
                    let name = name.clone();
                    match tokio::task::spawn_blocking(move || {
                        let result = store
                            .directory(&name)
                            .map_err(|e| e.to_string())
                            .and_then(|directory| {
                                noxmera_core::storage::safe_relative(
                                    &directory,
                                    "noxmera-launch.log",
                                )
                            })
                            .and_then(|path| tail.read(&path));
                        (tail, result)
                    })
                    .await
                    {
                        Ok((reader, result)) => {
                            tail = reader;
                            result
                        }
                        Err(_) => break,
                    }
                } else {
                    Ok(Default::default())
                };
                let failed = result.is_err();
                if sender.send((state, result)).await.is_err() || failed {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while let Some((state, result)) = events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        let state_changed = this.state != state;
                        this.state = state;
                        match result {
                            Ok(chunk) => {
                                let changed =
                                    chunk.reset || !chunk.text.is_empty() || chunk.skipped > 0;
                                if chunk.reset {
                                    this.buffer.clear();
                                    this.skipped = 0;
                                    this.scroll = UniformListScrollHandle::new();
                                }
                                this.skipped += chunk.skipped;
                                let preferences = console_preferences(cx);
                                this.buffer.set_policy(
                                    preferences.history_limit,
                                    preferences.stop_on_overflow,
                                );
                                this.buffer.push(&chunk.text);
                                if matches!(state, Some(GameState::Running { .. })) {
                                    this.waiting = false;
                                }
                                if changed && this.follow && !this.buffer.is_empty() {
                                    this.scroll.scroll_to_item(
                                        this.buffer.len() - 1,
                                        gpui::ScrollStrategy::Bottom,
                                    );
                                }
                                if changed || state_changed {
                                    cx.notify();
                                }
                            }
                            Err(error) => {
                                this.status = Some(crate::i18n::localized_format!(
                                    cx,
                                    "Could not read the log: {error}",
                                    "No se pudo leer el registro: {error}",
                                    error = error
                                ));
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = (&mut request.handle).await;
        }));
    }
}
impl Render for Console {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let preferences = console_preferences(cx);
        self.buffer
            .set_policy(preferences.history_limit, preferences.stop_on_overflow);
        let state = match self.state {
            Some(GameState::Preparing) => "Preparando Minecraft".into(),
            Some(GameState::Running { pid, .. }) => crate::i18n::localized_format!(
                cx,
                "Minecraft running | PID {pid}",
                "Minecraft en ejecución | PID {pid}",
                pid = pid
            ),
            None if self.waiting => "Preparando Minecraft".into(),
            None | Some(GameState::Modifying) => "Minecraft detenido | último registro".into(),
        };
        let list = uniform_list(
            "console-lines",
            self.buffer.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let p = theme::palette(cx);
                let preferences = console_preferences(cx);
                let line_height = preferences.font_size as f32 + 8.;
                range
                    .map(|index| {
                        let text: gpui::SharedString = this.buffer.line(index).to_owned().into();
                        div()
                            .id(("console-line", index))
                            .role(Role::Label)
                            .aria_label(text.clone())
                            .flex()
                            .h(px(line_height))
                            .px_3()
                            .text_size(px(preferences.font_size as f32))
                            .line_height(px(line_height))
                            .font_family(preferences.font_family.clone())
                            .text_color(rgb(p.text))
                            .whitespace_nowrap()
                            .child(text)
                    })
                    .collect()
            }),
        )
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
        .with_width_from_item(self.buffer.widest_line())
        .w_full()
        .min_w_0()
        .flex_1()
        .min_h_0()
        .with_tracked_scrollbars(&self.scroll);
        let mut panel = div()
            .id("minecraft-console")
            .role(Role::Group)
            .aria_label(crate::i18n::text(cx, "Registro de Minecraft"))
            .track_focus(&self.focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => px(120.),
                    "right" => px(-120.),
                    _ => return,
                };
                let state = this.scroll.0.borrow();
                let mut offset = state.base_handle.offset();
                offset.x = (offset.x + delta).clamp(-state.base_handle.max_offset().x, px(0.));
                state.base_handle.set_offset(offset);
                cx.stop_propagation();
                cx.notify();
            }))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .border_1()
            .border_color(rgb(p.border))
            .rounded_none()
            .bg(rgb(p.panel))
            .overflow_hidden()
            .flex()
            .flex_col();
        if self.buffer.is_empty() {
            panel = panel.child(
                div()
                    .p_3()
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, "Esperando los logs de Minecraft…")),
            );
        }
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .when(!crate::platform::OWN_TITLEBAR, |view| {
                view.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::localized_format!(
                            cx,
                            "Console | {}",
                            "Consola | {}",
                            self.name
                        )),
                )
            })
            .child(
                div()
                    .id("console-process-state")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, &state))
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, state)),
            )
            .child(panel.child(list));
        if let Some(value) = &self.preparation {
            let counts = value
                .completed
                .map_or(String::new(), |(done, total)| format!(" | {done}/{total}"));
            let label = format!(
                "{}{} | {:.0}%",
                crate::i18n::text(cx, value.message.as_str()),
                counts,
                value.fraction * 100.
            );
            root = root.child(
                div()
                    .flex_col()
                    .flex()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("launch-progress-label")
                            .role(Role::Label)
                            .aria_label(label.clone())
                            .text_size(crate::ui::typography::sm())
                            .child(label),
                    )
                    .when_some(value.assets, |panel, assets| {
                        panel.child(
                            div()
                                .text_size(crate::ui::typography::xs())
                                .text_color(rgb(p.muted))
                                .child(crate::i18n::localized_format!(
                                    cx,
                                    "Reused: {reused} | Downloaded: {downloaded}",
                                    "Reutilizados: {reused} | Descargados: {downloaded}",
                                    reused = assets.reused,
                                    downloaded = assets.downloaded
                                )),
                        )
                    })
                    .child(crate::ui::progress::bar(
                        "launch-progress-bar",
                        Some(value.fraction),
                        cx,
                    )),
            );
        }
        if let Some(status) = &self.status {
            // Status lines may carry values ("…código 1").
            let status = crate::i18n::shown(cx, status);
            root = root.child(
                div()
                    .id("console-status")
                    .role(Role::Label)
                    .aria_label(status.clone())
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(status),
            );
        }
        if self.skipped > 0 || self.buffer.omitted > 0 {
            root = root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(crate::i18n::text(cx, "Se muestran las líneas recientes. El registro completo se conserva en disco."),
            ));
        }
        if self.buffer.stopped {
            root = root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.warning)).child(
                crate::i18n::localized_format!(cx,
                    "Console history is full. The complete log is still saved on disk.",
                    "El historial de consola está lleno. El registro completo sigue guardándose en disco.")));
        }
        root
    }
}

impl Console {
    pub fn render_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        crate::ui::zone::zone(div(), &self.controls_focus)
            .flex()
            .items_center()
            .flex_wrap()
            .gap_3()
            .child(checkbox(
                "console-follow",
                crate::i18n::text(cx, "Seguir logs"),
                self.follow,
                false,
                |this, _, cx| {
                    this.follow = !this.follow;
                    if this.follow && !this.buffer.is_empty() {
                        this.scroll
                            .scroll_to_item(this.buffer.len() - 1, gpui::ScrollStrategy::Bottom);
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(crate::ui::button::button(
                "console-open-log",
                crate::i18n::text(cx, "Abrir registro completo"),
                false,
                |this, _, cx| {
                    let store = this.store.clone();
                    let name = this.name.clone();
                    let work = cx.background_executor().spawn(async move {
                        store
                            .directory(&name)
                            .map_err(|e| e.to_string())
                            .and_then(|path| {
                                noxmera_core::storage::safe_relative(&path, "noxmera-launch.log")
                            })
                            .and_then(|path| {
                                if !path.is_file() {
                                    return Err("Todavía no existe un registro".into());
                                }
                                Ok(path)
                            })
                    });
                    cx.spawn(async move |this, cx| {
                        let result = match work.await {
                            Ok(path) => {
                                match this.update(cx, |_, cx| crate::platform::open_file(&path, cx))
                                {
                                    Ok(opening) => opening.await,
                                    Err(_) => return,
                                }
                            }
                            Err(error) => Err(error),
                        };
                        let _ = this.update(cx, |this, cx| {
                            if let Err(error) = result {
                                this.status = Some(crate::i18n::message(cx, &error));
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                },
                cx,
            ))
    }
}
