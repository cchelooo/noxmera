//! Result of adding files: what already was in the list (or could not be added)
//! does not keep the rest out, and a note over the table names it.
use super::*;
use crate::i18n;
use noxmera_core::mods::Added;

/// Lines of the note before "and N more".
const MAX_REFUSED: usize = 4;
/// Names of files that were already there, before "and N more".
const MAX_EXISTING: usize = 6;

/// The first `max` items and how many are left out.
fn first<T>(items: &[T], max: usize) -> (&[T], usize) {
    let shown = items.len().min(max);
    (&items[..shown], items.len() - shown)
}

impl ModManager {
    pub(super) fn apply_added(&mut self, result: Added, cx: &mut Context<Self>) {
        let skipped = result.existing.len() + result.refused.len();
        if skipped == 0 {
            if !result.unpacked.is_empty() {
                self.message = Some(i18n::localized_format!(
                    cx,
                    "Added: {} | Extracted from {}",
                    "Añadidos: {} | Extraído de {}",
                    result.added,
                    result.unpacked.join(", ")
                ));
            }
            return;
        }
        self.message = Some(i18n::localized_format!(
            cx,
            "Added: {} | Skipped: {}",
            "Añadidos: {} | Omitidos: {}",
            result.added,
            skipped
        ));
        self.skipped = Some(result);
    }

    /// One line per reason; built when drawn so it follows the UI language.
    pub(super) fn skipped_lines(&self, cx: &gpui::App) -> Vec<String> {
        let Some(result) = &self.skipped else {
            return vec![];
        };
        let mut lines = Vec::new();
        if !result.existing.is_empty() {
            let (names, more) = first(&result.existing, MAX_EXISTING);
            let mut names = names.join(", ");
            if more > 0 {
                names += &i18n::localized_format!(cx, " and {} more", " y {} más", more);
            }
            lines.push(i18n::localized_format!(
                cx,
                "Already in the list: {}",
                "Ya estaban: {}",
                names
            ));
        }
        let (refused, more) = first(&result.refused, MAX_REFUSED);
        lines.extend(
            refused
                .iter()
                .map(|(name, reason)| format!("{name}: {}", i18n::message(cx, reason))),
        );
        if more > 0 {
            lines.push(i18n::localized_format!(cx, "And {} more", "Y {} más", more));
        }
        lines
    }

    /// The note as it comes and goes.
    pub(super) fn skipped_notice(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use crate::ui::closing::{bar, slot};
        bar(
            self,
            "mods-skipped-notice",
            slot!(skipped, skipped_leaving),
            0.,
            window,
            cx,
            |this, cx| this.render_skipped(cx),
        )
    }
    fn render_skipped(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let result = self.skipped.as_ref()?;
        let palette = theme::palette(cx);
        let count = result.existing.len() + result.refused.len();
        let title = if count == 1 {
            i18n::localized_format!(cx, "1 file was not added", "1 archivo no se añadió")
        } else {
            i18n::localized_format!(
                cx,
                "{} files were not added",
                "{} archivos no se añadieron",
                count
            )
        };
        let lines = self.skipped_lines(cx);
        Some(
            div()
                .debug_selector(|| "mods-skipped".into())
                .flex_shrink_0()
                .w_full()
                .px_3()
                .py_2()
                .flex()
                .items_start()
                .gap_2()
                .border_b_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.elevated))
                .text_size(crate::ui::typography::xs())
                .child(
                    div()
                        .id("mods-skipped-text")
                        .role(Role::Status)
                        .aria_label(format!("{title}. {}", lines.join(". ")))
                        .flex_1()
                        .min_w_0()
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_color(rgb(palette.warning)).child(title))
                        .children(
                            lines
                                .into_iter()
                                .map(|line| div().text_color(rgb(palette.muted)).child(line)),
                        )
                        .with_scrollbars()
                        .hide_scrollbars(true),
                )
                .child(
                    crate::ui::button::bare_control(
                        "mods-skipped-close",
                        i18n::localized_format!(cx, "Close", "Cerrar"),
                        false,
                        |this: &mut Self, _, cx| {
                            this.skipped = None;
                            cx.notify();
                        },
                        cx,
                    )
                    .debug_selector(|| "mods-skipped-close".into())
                    .flex_shrink_0()
                    .child("✕"),
                ),
        )
    }
}
