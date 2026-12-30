//! Every way out of a crash, one row per mod.
use super::{Fix, fixes::Row};
use crate::{
    editor::InstanceEditor,
    i18n::{localized_format, tr},
    theme,
    ui::{
        button::{accent_button, button, compact_accent_button, compact_button},
        scrollbars::ScrollbarExt as _,
    },
};
use gpui::{
    Context, FocusHandle, Focusable, Role, ScrollHandle, Subscription, WeakEntity, Window, div,
    prelude::*, px, rgb,
};

impl InstanceEditor {
    pub(super) fn open_crash(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.crash.window
            && handle.entity(cx).is_ok()
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
            return;
        }
        let editor = cx.entity();
        let title = window_title(&self.name, cx);
        let bounds = gpui::Bounds::centered(None, gpui::size(px(720.), px(420.)), cx);
        crate::window_state::open_in(
            "crash",
            cx,
            gpui::WindowOptions {
                window_min_size: Some(gpui::size(px(480.), px(300.))),
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    title: Some(title.into()),
                    ..Default::default()
                }),
                app_id: Some("com.noxmera.native".into()),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let view = cx.new(|cx| CrashWindow::new(&editor, cx));
                view.focus_handle(cx).focus(window, cx);
                view
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.crash.window = Some(handle),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }
}
fn window_title(name: &str, cx: &gpui::App) -> String {
    localized_format!(cx, "Why it closed: {name}", "Por qué se cerró: {name}")
}

pub(in crate::editor) struct CrashWindow {
    editor: WeakEntity<InstanceEditor>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _observer: Subscription,
}
impl Focusable for CrashWindow {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl CrashWindow {
    fn new(editor: &gpui::Entity<InstanceEditor>, cx: &mut Context<Self>) -> Self {
        Self {
            editor: editor.downgrade(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _observer: cx.observe(editor, |_, _, cx| cx.notify()),
        }
    }
    fn ask(&self, fix: Fix, cx: &mut Context<Self>) {
        let _ = self
            .editor
            .update(cx, |editor, cx| editor.fix_crash(fix, cx));
    }

    fn row(
        &self,
        index: usize,
        row: Row,
        icon: Option<&std::sync::Arc<gpui::RenderImage>>,
        main: bool,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = theme::palette(cx);
        let label = format!("{} {} | {}", row.name, row.version, row.notes.join(" | "));
        // A row without a mod keeps the place of the logo, so that the names line up.
        let tile = if row.icon.is_some() {
            crate::images::catalog_tile(&row.name, icon, px(32.), cx)
        } else {
            div().size(px(32.)).flex_shrink_0()
        };
        let texts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_baseline()
                    .child(div().truncate().child(row.name.clone()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(row.version),
                    ),
            )
            .children(row.notes.into_iter().map(|note| {
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(note)
            }));
        let last = row.actions.len().saturating_sub(1);
        let name = row.name;
        div()
            .id(("crash-option", index))
            .role(Role::ListItem)
            .aria_label(label)
            .flex()
            .items_center()
            .gap_3()
            .p_2()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(tile)
            .child(texts)
            .children(row.actions.into_iter().enumerate().map(|(place, action)| {
                let id = ("crash-fix", index * 4 + place);
                let main = main && place == last;
                // Looking at the changes is always possible.
                let blocked = blocked && !matches!(action.fix, Fix::Changes);
                let fix = action.fix;
                let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.ask(fix.clone(), cx)
                };
                let control = if main {
                    compact_accent_button(id, action.label, blocked, act, cx)
                } else {
                    compact_button(id, action.label, blocked, act, cx)
                };
                control
                    .aria_description(name.clone())
                    .debug_selector(move || format!("crash-fix-{index}-{place}"))
            }))
    }
}

impl Render for CrashWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let Some(editor) = self.editor.upgrade() else {
            window.remove_window();
            return div().into_any_element();
        };
        let editor = editor.read(cx);
        let state = &editor.crash;
        let Some(analysis) = &state.analysis else {
            window.remove_window();
            return div().into_any_element();
        };
        let report = analysis.report.is_some();
        let icons = state.icons.clone();
        let (status, cancel) = (state.status.clone(), editor.can_cancel_fix());
        let progress = editor.crash_progress(cx);
        let blocked = editor.crash_blocked();
        let title = window_title(&editor.name, cx);
        let (head, line) = editor.crash_notes(cx);
        let options = editor.crash_options(cx);

        let small = |id: &'static str, text: String, color: u32| {
            div()
                .id(id)
                .role(Role::Status)
                .aria_label(text.clone())
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(color))
                .child(text)
        };
        // Those that open Minecraft; the others only show something.
        let opens = options
            .rows
            .iter()
            .flat_map(|row| &row.actions)
            .any(|action| {
                matches!(
                    action.fix,
                    Fix::Return(_) | Fix::Download(_) | Fix::Disable(_)
                )
            });
        let several = options.best.filter(|best| {
            options.main.is_none() && matches!(best.fix, Fix::Return(_) | Fix::Download(_))
        });
        let mut rows = vec![];
        for (index, row) in options.rows.into_iter().enumerate() {
            let icon = row.icon.as_ref().and_then(|icon| icons.get(icon)).cloned();
            let main = options.main == Some(index);
            rows.push(self.row(index, row, icon.as_ref(), main, blocked, cx));
        }
        let mut footer = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_2()
            .flex_shrink_0();
        if report {
            footer = footer.child(button(
                "crash-report",
                tr(cx, "Open crash report", "Abrir informe de error"),
                false,
                |this: &mut Self, _, cx| {
                    let _ = this.editor.update(cx, InstanceEditor::open_report);
                },
                cx,
            ));
        }
        if cancel {
            footer = footer.child(button(
                "crash-cancel",
                tr(cx, "Cancel", "Cancelar"),
                false,
                |this: &mut Self, _, cx| {
                    let _ = this.editor.update(cx, InstanceEditor::cancel_fix);
                },
                cx,
            ));
        }
        footer = footer.child(
            button(
                "crash-close",
                tr(cx, "Close", "Cerrar"),
                false,
                |_: &mut Self, window, _| window.remove_window(),
                cx,
            )
            .debug_selector(|| "crash-close".into()),
        );
        if let Some(best) = several {
            let fix = best.fix;
            footer = footer.child(
                accent_button(
                    "crash-fix-all",
                    best.label,
                    blocked,
                    move |this: &mut Self, _, cx| this.ask(fix.clone(), cx),
                    cx,
                )
                .debug_selector(|| "crash-fix-all".into()),
            );
        }
        let told = if let Some(text) = progress {
            Some(small("crash-working", text, p.muted))
        } else if let Some(text) = status {
            Some(small("crash-status", text, p.warning))
        } else {
            opens.then(|| {
                let text = tr(
                    cx,
                    "Once it is fixed, Minecraft opens by itself.",
                    "Al arreglarlo, Minecraft se abre solo.",
                );
                small("crash-note", text, p.muted)
            })
        };
        let root = div()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .font_family(crate::ui::typography::body(cx))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(crate::ui::typography::sm()).child(head))
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(line),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "crash-list".into())
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(rgb(p.border))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("crash-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .with_tracked_scrollbars(&self.scroll)
                            .child(div().flex().flex_col().w_full().children(rows)),
                    ),
            )
            .children(told)
            .child(footer);
        crate::platform::window_frame(title.into(), None, root, window, cx).into_any_element()
    }
}
