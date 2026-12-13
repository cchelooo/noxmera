//! In-place screenshot viewer; one bounded image shares the gallery decoder.
use super::*;

impl Screenshots {
    pub(super) fn clear_preview(&mut self, cx: &mut gpui::App) {
        if let Some(image) = self.preview.take() {
            crate::images::release(image, cx);
        }
        self.preview_failed = false;
    }
    pub(super) fn cancel_decode(&self) {
        if let Some(cancel) = &self.decode_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
    pub(super) fn show_preview(
        &mut self,
        index: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.visible || index >= self.rows.len() {
            return;
        }
        self.cancel_decode();
        self.clear_preview(cx);
        self.selected = Some(index);
        self.message = None;
        self.focus.focus(window, cx);
        self.load_images(cx);
        cx.notify();
    }
    fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.cancel_decode();
        self.selected = None;
        self.clear_preview(cx);
        self.message = None;
        self.load_images(cx);
        cx.notify();
    }
    fn step_preview(&mut self, delta: isize, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected.and_then(|i| i.checked_add_signed(delta)) {
            self.show_preview(index, window, cx);
        }
    }
    /// Right-clicking the open picture offers the thumbnail menu for it.
    fn open_viewer_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.rename.is_some() {
            return;
        }
        let Some(name) = self
            .selected
            .and_then(|index| self.rows.get(index))
            .map(|row| row.name.clone())
        else {
            return;
        };
        self.selection.clear();
        self.selection.insert(name);
        self.anchor = self.selected;
        self.menu = Some(crate::ui::list_menu::ListMenu::at(position));
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    /// The picture with its actions in a column on the right, like the other editor
    /// pages (a bottom row sat next to the editor's own Close button).
    pub(super) fn viewer(&self, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        let index = self.selected.unwrap();
        let mut image = div()
            .id("screenshot-viewer-image")
            .debug_selector(|| "screenshot-viewer-image".into())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.background))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.open_viewer_menu(event.position, window, cx);
                    cx.stop_propagation();
                }),
            );
        image = if let Some(preview) = &self.preview {
            image.child(
                img(preview.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            )
        } else {
            image.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(
                        cx,
                        if self.preview_failed {
                            "Preview unavailable"
                        } else {
                            "Cargando…"
                        },
                    )),
            )
        };
        let action = |button: gpui::Stateful<gpui::Div>| button.w_full().flex_shrink_0();
        let actions = div()
            .id("screenshot-viewer-actions")
            .debug_selector(|| "screenshot-viewer-actions".into())
            .w(px(VIEWER_ACTIONS_WIDTH))
            .flex_shrink_0()
            // A low window scrolls the column instead of hiding its last buttons.
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(action(
                button(
                    "screenshot-back",
                    crate::i18n::text(cx, "Back"),
                    false,
                    |this, _, cx| this.close_preview(cx),
                    cx,
                )
                .debug_selector(|| "screenshot-back".into()),
            ))
            .child(action(button(
                "screenshot-previous",
                crate::i18n::text(cx, "Anterior"),
                index == 0,
                |this, window, cx| this.step_preview(-1, window, cx),
                cx,
            )))
            .child(action(button(
                "screenshot-next",
                crate::i18n::text(cx, "Siguiente"),
                index + 1 >= self.rows.len(),
                |this, window, cx| this.step_preview(1, window, cx),
                cx,
            )))
            .child(div().h(px(1.0)).my_2().bg(rgb(p.border)))
            .child(action(
                button(
                    "screenshot-external",
                    crate::i18n::text(cx, "Open"),
                    false,
                    |this, _, cx| this.open(this.selected, cx),
                    cx,
                )
                .debug_selector(|| "screenshot-external".into()),
            ))
            .child(action(
                button(
                    "screenshot-viewer-folder",
                    crate::i18n::text(cx, "Open folder"),
                    false,
                    |this, _, cx| this.open(None, cx),
                    cx,
                )
                .debug_selector(|| "screenshot-viewer-folder".into()),
            ));
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .gap_3()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.close_preview(cx),
                    "left" => this.step_preview(-1, window, cx),
                    "right" => this.step_preview(1, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .gap_3()
                    .child(image)
                    .child(actions.with_scrollbars()),
            )
            .child(
                div()
                    .debug_selector(|| "screenshot-viewer-footer".into())
                    .flex_shrink_0()
                    .min_w_0()
                    .text_size(crate::ui::typography::sm())
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(format!(
                        "{} | {} / {}",
                        self.rows[index].name,
                        index + 1,
                        self.rows.len()
                    )),
            )
            .when(self.message.is_some(), |root| {
                root.child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(p.warning))
                        .child(crate::i18n::text(cx, self.message.as_deref().unwrap())),
                )
            })
            .children(self.render_menu(cx))
            .children(self.render_rename(window, cx))
    }
}

/// The viewer's action column (the gallery's buttons are about this wide).
const VIEWER_ACTIONS_WIDTH: f32 = 150.;

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn rapid_navigation_refresh_and_hide_discard_obsolete_previews(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances.clone(), "test".into());
        let folder = store.folder().unwrap();
        std::fs::create_dir(&folder).unwrap();
        image::RgbaImage::new(64, 36)
            .save(folder.join("valid.png"))
            .unwrap();
        std::fs::write(folder.join("invalid.png"), b"not a PNG").unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let view = cx.open_window(gpui::size(px(520.), px(360.)), |_, cx| {
            Screenshots::new(instances, "test".into(), cx)
        });
        cx.run_until_parked();
        let (valid, invalid) = view
            .update(cx, |this, _, _| {
                (
                    this.rows
                        .iter()
                        .position(|row| row.name == "valid.png")
                        .unwrap(),
                    this.rows
                        .iter()
                        .position(|row| row.name == "invalid.png")
                        .unwrap(),
                )
            })
            .unwrap();
        view.update(cx, |this, window, cx| {
            this.show_preview(valid, window, cx);
            this.show_preview(invalid, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(this.selected, Some(invalid));
            assert!(this.preview_failed && this.preview.is_none());
            this.open(this.selected, cx);
            this.show_preview(valid, window, cx);
            this.visible(false, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            cx.opened_url().unwrap().ends_with("invalid.png"),
            "Invalid previews still allow an external app"
        );
        view.update(cx, |this, window, cx| {
            assert!(this.preview.is_none() && this.selected.is_none());
            assert!(this.images.is_empty() && this.image_task.is_none());
            this.visible(true, cx);
            this.show_preview(valid, window, cx);
            this.refresh(cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(this.preview.is_none() && this.selected.is_none());
            assert!(!this.busy);
        })
        .unwrap();
    }

    #[gpui::test]
    fn the_open_picture_has_its_actions_on_the_right_and_a_context_menu(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances.clone(), "test".into());
        let folder = store.folder().unwrap();
        std::fs::create_dir(&folder).unwrap();
        image::RgbaImage::new(64, 36)
            .save(folder.join("shot.png"))
            .unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let view = cx.open_window(gpui::size(px(720.), px(420.)), |_, cx| {
            Screenshots::new(instances, "test".into(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, window, cx| this.show_preview(0, window, cx))
            .unwrap();
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let picture = visual.debug_bounds("screenshot-viewer-image").unwrap();
        let actions = visual.debug_bounds("screenshot-viewer-actions").unwrap();
        let back = visual.debug_bounds("screenshot-back").unwrap();
        assert!(
            actions.left() >= picture.right(),
            "{actions:?} beside {picture:?}"
        );
        assert!(back.top() < picture.center().y);
        visual.simulate_mouse_down(
            picture.center(),
            gpui::MouseButton::Right,
            Default::default(),
        );
        visual.run_until_parked();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("list-context-menu").is_some());
        view.update(cx, |this, _, _| {
            assert!(this.menu.is_some());
            assert_eq!(this.single().as_deref(), Some("shot.png"));
        })
        .unwrap();
    }
}
