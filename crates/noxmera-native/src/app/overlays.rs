//! Layers over the whole main window: Ctrl+K, Export ZIP and New instance.
use super::*;

impl Launcher {
    /// Ctrl+K over a dimmed window; a click outside closes it.
    pub(super) fn spotlight_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        self.spotlight.as_ref().map(|spotlight| {
            crate::ui::closing::deferred(
                div()
                    .id("spotlight-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(96.))
                    .px_4()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            // A click outside the box closes it.
                            this.spotlight = None;
                            this.spotlight_subscription = None;
                            this.restore_focus = true;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(crate::ui::motion::dialog(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(spotlight.clone()),
                        cx,
                    )),
            )
            .priority(2)
        })
    }

    /// Export ZIP progress, blocking the window.
    pub(super) fn export_overlay(&self, cx: &gpui::App) -> Option<gpui::Deferred> {
        self.exporting.as_ref().map(|panel| {
            crate::ui::closing::deferred(
                div()
                    .id("export-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(crate::ui::motion::dialog(
                        div().w_full().flex().justify_center().child(panel.clone()),
                        cx,
                    )),
            )
            .priority(3)
        })
    }

    /// New instance, closed with Escape.
    pub(super) fn creation_overlay(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Deferred> {
        self.creation.as_ref().map(|creation| {
            crate::ui::closing::deferred(
                div()
                    .id("create-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            if let Some(creation) = this.creation.clone() {
                                creation.update(cx, |creation, cx| creation.cancel(cx));
                            }
                            cx.stop_propagation();
                        }
                    }))
                    .child(crate::ui::motion::dialog(
                        div()
                            .id("create-modal-scroll")
                            .role(Role::Dialog)
                            .aria_label(crate::i18n::text(cx, "Nueva instancia"))
                            .tab_group()
                            .w((window.viewport_size().width - px(32.)).min(px(620.)))
                            .max_h(window.viewport_size().height - px(32.))
                            .overflow_y_scroll()
                            .with_scrollbars()
                            .child(creation.clone()),
                        cx,
                    )),
            )
            .priority(0)
        })
    }
}
