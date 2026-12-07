//! Layers over the whole main window: Ctrl+K, Export ZIP and New instance.
use super::*;

impl Launcher {
    /// Ctrl+K over a dimmed window; a click outside closes it.
    pub(super) fn spotlight_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        self.spotlight.as_ref().map(|(spotlight, _)| {
            gpui::deferred(
                div()
                    .id("spotlight-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(crate::ui::panels::modal_scrim())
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
                            this.restore_focus = true;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(spotlight.clone()),
                    ),
            )
            .priority(2)
        })
    }

    /// Export ZIP progress, blocking the window.
    pub(super) fn export_overlay(&self) -> Option<gpui::Deferred> {
        self.exporting.as_ref().map(|panel| {
            gpui::deferred(
                div()
                    .id("export-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(crate::ui::panels::modal_scrim())
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(panel.clone()),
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
            gpui::deferred(
                div()
                    .id("create-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(crate::ui::panels::modal_scrim())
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
                    .child(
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
                    ),
            )
            .priority(0)
        })
    }
}
