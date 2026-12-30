//! Keyboard shortcuts window (Ctrl+Enter, or Settings): lists the configurable
//! shortcuts with «Change» / «Reset» and the fixed ones for reference. While a
//! new key is being recorded, keystrokes are intercepted before any binding, so
//! pressing Ctrl+Q records it instead of closing the window.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{shortcuts, theme, ui::button::button};
use gpui::{
    App, Context, Global, Render, Role, Subscription, Window, WindowHandle, div, prelude::*, px,
    rgb,
};

struct OpenWindow(WindowHandle<ShortcutsWindow>);
impl Global for OpenWindow {}

pub struct ShortcutsWindow {
    focus: gpui::FocusHandle,
    /// The shortcut waiting for its new key.
    recording: Option<&'static str>,
    interceptor: Option<Subscription>,
    message: Option<String>,
}

use crate::i18n::tr;

/// Open (or bring forward) the shortcuts window.
pub fn open(cx: &mut App) {
    if let Some(OpenWindow(handle)) = cx.try_global::<OpenWindow>().map(|w| OpenWindow(w.0))
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let title: gpui::SharedString = tr(cx, "Keyboard shortcuts", "Atajos de teclado").into();
    let bounds = gpui::Bounds::centered(None, gpui::size(px(640.), px(560.)), cx);
    crate::window_state::open(
        "keyboard-shortcuts",
        cx,
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            window_min_size: Some(gpui::size(px(460.), px(360.))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title),
                appears_transparent: crate::platform::OWN_TITLEBAR,
                ..Default::default()
            }),
            app_id: Some("com.noxmera.native".into()),
            ..Default::default()
        },
        |window, cx| {
            crate::platform::configure_window(window);
            let view = cx.new(|cx| ShortcutsWindow {
                focus: cx.focus_handle(),
                recording: None,
                interceptor: None,
                message: None,
            });
            let focus = view.read(cx).focus.clone();
            focus.focus(window, cx);
            view
        },
        |opened, cx| match opened {
            Ok(handle) => cx.set_global(OpenWindow(handle)),
            Err(error) => log::warn!("Could not open the shortcuts window: {error}"),
        },
    );
}

impl ShortcutsWindow {
    fn record(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = Some(id);
        self.message = None;
        let this = cx.entity().downgrade();
        let window_id = window.window_handle().window_id();
        self.interceptor = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != window_id {
                return;
            }
            let keystroke = event.keystroke.clone();
            // A lone modifier is the start of a combination, not the combination.
            if matches!(
                keystroke.key.as_str(),
                "shift" | "control" | "ctrl" | "alt" | "platform" | "cmd" | "fn" | "super"
            ) {
                return;
            }
            cx.stop_propagation();
            let _ = this.update(cx, |this, cx| this.captured(&keystroke, cx));
        }));
        cx.notify();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.interceptor = None;
        cx.notify();
    }

    fn captured(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(id) = self.recording else {
            return;
        };
        let modifiers = &keystroke.modifiers;
        if keystroke.key == "escape" && !modifiers.modified() {
            self.stop_recording(cx);
            return;
        }
        let key = shortcuts::from_keystroke(keystroke);
        let english = crate::i18n::is_english(cx);
        if let Err(error) = noxmera_core::shortcuts::validate(&key) {
            self.message = Some(crate::i18n::message(cx, &error));
            cx.notify();
            return;
        }
        if let Some(owner) = shortcuts::conflict(id, &key, cx) {
            self.message = Some(if english {
                format!(
                    "{} is already used by: {owner}",
                    shortcuts::display(&key, true)
                )
            } else {
                format!("{} ya lo usa: {owner}", shortcuts::display(&key, false))
            });
            cx.notify();
            return;
        }
        match shortcuts::set(id, Some(key), cx) {
            Ok(()) => self.stop_recording(cx),
            Err(error) => self.message = Some(crate::i18n::message(cx, &error)),
        }
        cx.notify();
    }

    fn reset(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        if let Err(error) = shortcuts::set(id, None, cx) {
            self.message = Some(crate::i18n::message(cx, &error));
        }
        cx.notify();
    }
}

fn badge(text: String, p: &theme::Palette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px_2()
        .py_1()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.background))
        .text_size(crate::ui::typography::sm())
        .child(text)
}

impl Render for ShortcutsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let english = crate::i18n::is_english(cx);
        let changes = cx
            .try_global::<shortcuts::ShortcutState>()
            .map(|state| state.changes.clone())
            .unwrap_or_default();
        let mut list = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border));
        for (index, (definition, key)) in noxmera_core::shortcuts::effective(&changes)
            .into_iter()
            .enumerate()
        {
            let id = definition.id;
            let recording = self.recording == Some(id);
            let changed = changes.contains_key(id);
            let mut row = div()
                .id(("shortcut-row", index))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(rgb(p.border))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::ui::typography::sm())
                        .child(if english {
                            definition.english
                        } else {
                            definition.spanish
                        }),
                );
            row = if recording {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(p.action))
                        .child(tr(
                            cx,
                            "Press the new keys… (Esc cancels)",
                            "Pulsa la nueva combinación… (Esc cancela)",
                        )),
                )
            } else {
                row.child(badge(shortcuts::display(&key, english), &p))
                    .child(button(
                        ("shortcut-change", index),
                        tr(cx, "Change", "Cambiar"),
                        self.recording.is_some(),
                        move |this: &mut Self, window, cx| this.record(id, window, cx),
                        cx,
                    ))
                    .when(changed, |row| {
                        row.child(button(
                            ("shortcut-reset", index),
                            tr(cx, "Reset", "Restablecer"),
                            false,
                            move |this: &mut Self, _, cx| this.reset(id, cx),
                            cx,
                        ))
                    })
            };
            list = list.child(row);
        }
        let mut fixed = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border));
        for (index, (keys, english_label, spanish)) in shortcuts::FIXED.iter().enumerate() {
            fixed = fixed.child(
                div()
                    .id(("shortcut-fixed", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(p.muted))
                            .child(if english { *english_label } else { *spanish }),
                    )
                    .child(badge(shortcuts::display(keys, english), &p)),
            );
        }
        let body = div()
            .id("keyboard-shortcuts")
            .debug_selector(|| "keyboard-shortcuts".into())
            .role(Role::Dialog)
            .track_focus(&self.focus)
            .on_action(|_: &crate::CloseWindow, window, _| window.remove_window())
            .size_full()
            .overflow_y_scroll().with_scrollbars()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .child(div().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(tr(
                cx,
                "Change a shortcut and it works right away. A combination needs Ctrl or Alt (or an F key) so typing is never taken over.",
                "Cambia un atajo y funciona al instante. Una combinación necesita Ctrl o Alt (o una tecla F) para no quitarle teclas a la escritura.",
            )))
            .child(list)
            .children(self.message.clone().map(|message| {
                crate::ui::motion::notice(&message, div().text_size(crate::ui::typography::sm()).text_color(rgb(p.danger)).child(crate::i18n::shown(cx, &message)), cx)
            }))
            .child(div().text_size(crate::ui::typography::sm()).child(tr(cx, "Fixed", "Fijos")))
            .child(fixed);
        crate::platform::window_frame(
            tr(cx, "Keyboard shortcuts", "Atajos de teclado").into(),
            None,
            body,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn recording_saves_a_new_key_and_rejects_taken_ones(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            shortcuts::init(&noxmera_core::LauncherPaths::new(root.path()), cx);
        });
        let window = cx.open_window(gpui::size(px(640.), px(560.)), |_, cx| ShortcutsWindow {
            focus: cx.focus_handle(),
            recording: None,
            interceptor: None,
            message: None,
        });
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(window.into(), cx)
                .debug_bounds("keyboard-shortcuts")
                .is_some()
        );
        window
            .update(cx, |this, window, cx| {
                this.record("open_spotlight", window, cx);
                // Copy is Cmd+C on macOS and Ctrl+C elsewhere.
                let os = cx.platform_info().os;
                let key = |source| gpui::Keystroke::parse_with_os(source, os).unwrap();
                this.captured(&key("secondary-c"), cx);
                assert!(this.message.is_some(), "copy is taken");
                assert_eq!(this.recording, Some("open_spotlight"));
                this.captured(&key("secondary-j"), cx);
                assert!(this.recording.is_none());
            })
            .unwrap();
        cx.update(|cx| {
            assert_eq!(
                cx.global::<shortcuts::ShortcutState>().changes["open_spotlight"],
                if cfg!(target_os = "macos") {
                    "cmd-j"
                } else {
                    "ctrl-j"
                }
            );
        });
    }
}
