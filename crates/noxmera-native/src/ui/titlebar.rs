//! Windows custom chrome uses GPUI's native hit testing for drag, snap and controls.
use gpui::{
    AccessibleAction, Context, Div, Role, SharedString, Window, WindowControlArea, div, prelude::*,
    px, rgb,
};

pub fn render<T: 'static>(title: SharedString, window: &Window, cx: &mut Context<T>) -> Div {
    render_inner(
        title,
        Some(("Noxmera".into(), crate::ui::typography::grow(220.))),
        true,
        window,
        cx,
    )
}

pub fn secondary<T: 'static>(
    title: SharedString,
    sidebar: Option<(SharedString, f32)>,
    window: &Window,
    cx: &mut Context<T>,
) -> Div {
    render_inner(title, sidebar, false, window, cx)
}

fn render_inner<T: 'static>(
    title: SharedString,
    sidebar: Option<(SharedString, f32)>,
    brand: bool,
    window: &Window,
    cx: &mut Context<T>,
) -> Div {
    let p = crate::theme::palette(cx);
    let maximized = window.is_maximized();
    div()
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .w_full()
        .h(px(48.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.background))
        .map(|bar| {
            let Some((label, width)) = sidebar else {
                return bar;
            };
            bar.child(
                div()
                    .w(px(width))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_4()
                    .border_r_1()
                    .border_color(rgb(p.border))
                    .bg(rgb(p.panel))
                    .when(brand, |label| {
                        label
                            .gap_2()
                            .map(crate::ui::typography::title(
                                crate::ui::typography::DISPLAY_TITLE,
                                0.,
                                cx,
                            ))
                            .child(crate::assets::app_logo(18., window, cx))
                    })
                    .child(div().min_w_0().truncate().child(label)),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px_6()
                .truncate()
                .text_size(crate::ui::typography::lg())
                .child(title),
        )
        .children(
            [
                (
                    "window-minimize",
                    "Minimize",
                    WindowControlArea::Min,
                    "icons/window-minimize.svg",
                ),
                (
                    "window-maximize",
                    if maximized { "Restore" } else { "Maximize" },
                    WindowControlArea::Max,
                    if maximized {
                        "icons/window-restore.svg"
                    } else {
                        "icons/window-maximize.svg"
                    },
                ),
                (
                    "window-close",
                    "Close",
                    WindowControlArea::Close,
                    "icons/window-close.svg",
                ),
            ]
            .into_iter()
            .map(|(id, label, area, icon)| {
                // Mouse actions are owned by Windows non-client handling. Do not also
                // attach on_click: that can toggle maximize twice or bypass WM_CLOSE.
                div()
                    .id(id)
                    .group(id)
                    .role(Role::Button)
                    .aria_label(crate::i18n::text(cx, label))
                    .tab_index(0)
                    // Out of the Tab order: mouse and Alt+Space reach the window controls.
                    .tab_stop(false)
                    .window_control_area(area)
                    .occlude()
                    .w(px(40.))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |style| {
                        if area == WindowControlArea::Close {
                            style.bg(rgb(0xe81123)).text_color(rgb(0xffffff))
                        } else {
                            style.bg(rgb(p.hover))
                        }
                    })
                    .focus_visible(|style| style.border_1().border_color(rgb(p.focus)))
                    .on_action(|_: &crate::CloseWindow, window, cx| {
                        crate::platform::request_window_close(window);
                        cx.stop_propagation();
                    })
                    .on_action(|_: &crate::FocusNext, window, cx| {
                        crate::ui::zone::focus_next(window, cx);
                        cx.stop_propagation();
                    })
                    .on_action(|_: &crate::FocusPrevious, window, cx| {
                        crate::ui::zone::focus_previous(window, cx);
                        cx.stop_propagation();
                    })
                    .on_key_down(move |event, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            activate(area, window);
                            cx.stop_propagation();
                        }
                    })
                    .on_a11y_action(AccessibleAction::Click, move |_, window, _| {
                        activate(area, window)
                    })
                    .child(crate::assets::icon(icon, 16., p.text, cx).group_hover(
                        id,
                        move |style| {
                            if area == WindowControlArea::Close {
                                style.text_color(rgb(0xffffff))
                            } else {
                                style
                            }
                        },
                    ))
            }),
        )
}

fn activate(area: WindowControlArea, window: &mut Window) {
    match area {
        WindowControlArea::Min => window.minimize_window(),
        WindowControlArea::Max => window.zoom_window(),
        WindowControlArea::Close => crate::platform::request_window_close(window),
        WindowControlArea::Drag => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Chrome;
    impl gpui::Render for Chrome {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            super::secondary("Java installations".into(), None, window, cx)
        }
    }
    #[gpui::test]
    fn caption_controls_stay_out_of_the_tab_order(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
        });
        let view = cx.open_window(gpui::size(px(640.), px(440.)), |_, _| Chrome);
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            crate::ui::zone::focus_next(window, cx);
            // Minimize/maximize/close are reached with the mouse or Alt+Space.
            assert!(
                window.focused(cx).is_none(),
                "caption controls are not tab stops"
            );
        })
        .unwrap();
    }
}
