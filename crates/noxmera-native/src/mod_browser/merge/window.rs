//! Separate instance picker/review. The catalog retains one bounded operation owner.
use super::*;
use gpui::{Render, div, px, rgb};

pub(in crate::mod_browser) struct MergeWindow {
    browser: Entity<ModBrowser>,
    focus: FocusHandle,
    _observer: Subscription,
}
impl MergeWindow {
    pub(super) fn new(browser: Entity<ModBrowser>, cx: &mut Context<Self>) -> Self {
        let observer = cx.observe(&browser, |_, _, cx| cx.notify());
        cx.on_release(|this, cx| {
            this.browser.update(cx, |browser, cx| {
                if browser.merge.is_some() {
                    browser.cancel_merge(cx);
                }
            });
        })
        .detach();
        Self {
            browser,
            focus: cx.focus_handle(),
            _observer: observer,
        }
    }
}
impl Focusable for MergeWindow {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for MergeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self
            .browser
            .update(cx, |browser, cx| browser.render_merge_window(window, cx));
        let root = div()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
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
            .child(body);
        crate::platform::window_frame(
            crate::i18n::localized_format!(
                cx,
                "Add modpack to instance",
                "Añadir modpack a instancia"
            )
            .into(),
            None,
            root,
            window,
            cx,
        )
    }
}
impl ModBrowser {
    pub(super) fn show_merge_window(&mut self, cx: &mut Context<Self>) {
        let browser = cx.entity();
        cx.defer(move |cx| {
            if browser.read(cx).merge.is_none() {
                return;
            }
            let source = browser.clone();
            let title: gpui::SharedString = crate::i18n::localized_format!(
                cx,
                "Add modpack to instance",
                "Añadir modpack a instancia"
            )
            .into();
            let bounds = gpui::Bounds::centered(None, gpui::size(px(820.), px(620.)), cx);
            crate::window_state::open(
                "pack-merge",
                cx,
                gpui::WindowOptions {
                    kind: gpui::WindowKind::Normal,
                    is_resizable: true,
                    window_min_size: Some(gpui::size(px(380.), px(480.))),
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
                    let view = cx.new(|cx| MergeWindow::new(source, cx));
                    view.focus_handle(cx).focus(window, cx);
                    view
                },
                move |result, cx| {
                    browser.update(cx, |this, cx| {
                        match result {
                            Ok(handle) => this.merge_window = Some(handle),
                            Err(error) => {
                                this.dismiss_merge(cx);
                                this.status = Some(crate::i18n::message(cx, &error));
                            }
                        }
                        cx.notify();
                    });
                },
            );
        });
    }
    fn render_merge_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let width = (f32::from(window.viewport_size().width) - 32.).max(140.);
        let mut body = div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ));
        if self.merge.is_none() {
            return body;
        }
        body = body.child(if self.pending_pack.is_some() {
            self.manual_pack_panel(cx)
        } else {
            self.merge_panel(width, cx)
        });
        if let Some(progress) = self.download_panel(cx) {
            body = body.child(progress);
        }
        if let Some(status) = &self.status {
            body = body.child(
                div()
                    .id("merge-status")
                    .role(gpui::Role::Status)
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::shown(cx, &status)),
            );
        }
        let mut actions = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .min_w_0()
            .max_w_full();
        if self.pending_pack.is_some() {
            actions = actions.child(
                button(
                    "merge-manual-files",
                    crate::i18n::localized_format!(
                        cx,
                        "Select downloaded files",
                        "Seleccionar archivos descargados"
                    ),
                    self.download_control.is_some(),
                    |this, _, cx| this.choose_manual_pack_files(cx),
                    cx,
                )
                .map(view::compact_action),
            );
        }
        actions = actions.child(self.merge_actions(cx));
        if self.download_control.is_some() {
            actions = actions.child(
                button(
                    "merge-abort",
                    crate::i18n::text(cx, "Abort"),
                    !self.can_abort_download(),
                    |this, _, cx| this.abort_download(cx),
                    cx,
                )
                .map(view::compact_action),
            );
        }
        body.child(actions).children(crate::ui::closing::draw(
            self,
            crate::ui::closing::Slot {
                swap: |this, open| {
                    let session = this.merge.as_mut()?;
                    std::mem::replace(&mut session.conflicts_open, open.is_some()).then_some(())
                },
                closing: |this| &mut this.conflicts_leaving,
            },
            cx,
            |this, cx| this.merge_conflicts_dialog(window, cx),
        ))
    }
}
