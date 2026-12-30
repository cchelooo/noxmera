//! One selected icon, independent of the virtual table's thumbnail cache.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

impl ModManager {
    pub(super) fn detail_row(&self) -> Option<&Row> {
        if self.selected.len() != 1 {
            return None;
        }
        self.rows
            .iter()
            .find(|row| self.selected.contains(&row.entry.file_name))
    }
    pub(super) fn clear_detail(&mut self, cx: &mut gpui::App) {
        if let Some(cancel) = self.detail_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.detail_task = None;
        self.detail_file = None;
        if let Some(image) = self.detail_icon.take() {
            images::release(image, cx);
        }
    }
    pub(super) fn update_detail(&mut self, cx: &mut Context<Self>) {
        if self.images_suspended {
            return;
        }
        let entry = self.detail_row().map(|row| row.entry.clone());
        let file = entry.as_ref().map(|entry| entry.file_name.clone());
        if self.detail_file == file {
            return;
        }
        self.clear_detail(cx);
        self.detail_file = file.clone();
        let remote = entry.as_ref().and_then(|entry| self.remote_icon(entry));
        let Some(entry) = entry.filter(|entry| entry.icon_path.is_some() || remote.is_some())
        else {
            cx.notify();
            return;
        };
        let store = self.store.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.detail_cancel = Some(cancel.clone());
        let decode = self.detail_decode.clone();
        let operation = cx.background_executor().spawn(async move {
            let _decode = decode.lock().await;
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let bytes = match remote {
                Some(path) => super::icons::read_remote_icon(&path)?,
                None => store.icon(&entry).ok()??,
            };
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            images::decode_icon(bytes, 64).ok()
        });
        self.detail_task = Some(cx.spawn(async move |this, cx| {
            if let Some(image) = operation.await {
                let _ = this.update(cx, |this, cx| {
                    if this.detail_file == file {
                        this.detail_icon =
                            Some(Arc::new(RenderImage::new([image::Frame::new(image)])));
                        cx.notify();
                    }
                });
            }
        }));
        cx.notify();
    }
    /// A catalog icon found after the detail opened: decode it now.
    pub(super) fn update_detail_icon_source(&mut self, cx: &mut Context<Self>) {
        if self.detail_icon.is_none()
            && self
                .detail_row()
                .is_some_and(|row| self.remote_icon(&row.entry).is_some())
        {
            self.detail_file = None;
            self.update_detail(cx);
        }
    }
    /// The box of the chosen mod as it comes, changes of mod and goes.
    pub(super) fn detail_box(
        &mut self,
        height: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        self.detail = self.detail_row().cloned().map(|row| {
            let own = self.detail_file.as_ref() == Some(&row.entry.file_name);
            (row, self.detail_icon.clone().filter(|_| own))
        });
        use crate::ui::closing::{bar, slot};
        bar(
            self,
            "mods-detail-box",
            slot!(detail, detail_leaving),
            8.,
            window,
            cx,
            |this, cx| this.render_detail(cx, height),
        )
    }
    fn render_detail(&self, cx: &mut Context<Self>, height: f32) -> Option<gpui::Div> {
        let (row, image) = self.detail.as_ref()?;
        let entry = &row.entry;
        let p = theme::palette(cx);
        let pack_lookup = entry
            .pack_issue
            .as_ref()
            .map(|issue| self.render_pack_lookup(&entry.file_name, &issue.minecraft, cx));
        let icon = div()
            .w(px(64.))
            .h_full()
            .max_h(px(64.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when_some(image.as_ref(), |icon, image| {
                icon.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain),
                )
            })
            .when(image.is_none(), |icon| {
                icon.text_size(crate::ui::typography::xl())
                    .text_color(rgb(p.action))
                    .child(
                        entry
                            .name
                            .chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string(),
                    )
            });
        let icon = crate::ui::motion::arrive("mods-detail-icon", image.is_some(), icon, cx);
        let text = div()
            .id("mods-detail-text")
            .min_w_0()
            .min_h_0()
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .with_scrollbars()
            .overflow_x_hidden()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(p.action))
                    .child(entry.name.clone()),
            )
            .when(
                !entry.authors.is_empty() || !entry.version.is_empty(),
                |text| {
                    let metadata = [&entry.version, &entry.authors]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" | ");
                    text.child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(metadata),
                    )
                },
            )
            .when_some(entry.pack_issue.as_ref(), |text, issue| {
                text.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.warning))
                        .child(pack_issue::explanation(issue, self.store.kind(), cx)),
                )
            })
            .children(pack_lookup)
            .when(!entry.description.trim().is_empty(), |text| {
                text.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .child(entry.description.clone()),
                )
            })
            .when(entry.description.trim().is_empty(), |text| {
                text.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(crate::i18n::text(
                            cx,
                            "No description is included in this file.",
                        )),
                )
            })
            .child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(entry.file_name.clone()),
            )
            .when_some(entry.warning.as_ref(), |text, warning| {
                text.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.warning))
                        .child(crate::i18n::shown(cx, &warning)),
                )
            });
        let content = div()
            .size_full()
            .flex()
            .items_start()
            .gap_3()
            .p_2()
            .child(icon)
            .child(text);
        Some(
            div()
                .debug_selector(|| "mods-details".into())
                .h(px(height))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(p.border))
                .bg(rgb(p.elevated))
                .child(crate::ui::motion::page(
                    format!("detail {}", entry.file_name),
                    rgb(p.elevated),
                    content,
                    cx,
                )),
        )
    }
}
