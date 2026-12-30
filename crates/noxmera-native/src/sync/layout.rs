//! Shared layout for every settings editor opened from Sync.
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{
    App, Context, Div, ElementId, FocusHandle, SharedString, Stateful, Window, div, prelude::*, px,
    rgb,
};

pub const CONTROL_WIDTH: f32 = 138.;

/// The keyboard zones every Sync window shares: the options on top, the tabs
/// (one stop, see `panels::tab_keys`), the list and the footer's buttons
/// before Save.
pub struct Zones {
    pub options: FocusHandle,
    pub tabs: FocusHandle,
    pub list: FocusHandle,
    pub footer: FocusHandle,
}
impl Zones {
    pub fn new(cx: &mut App) -> Self {
        Self {
            options: cx.focus_handle(),
            tabs: cx.focus_handle().tab_stop(true),
            list: cx.focus_handle(),
            footer: cx.focus_handle(),
        }
    }
    /// The tab strip with its keys; `select` shows tab `index`.
    pub fn tabs<T: 'static, E: InteractiveElement>(
        &self,
        strip: E,
        selected: usize,
        count: usize,
        select: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + 'static,
        cx: &mut Context<T>,
    ) -> E {
        crate::ui::panels::tab_keys(strip, &self.tabs, selected, count, select, cx)
    }
    /// The options on top (`live::options`) as one zone.
    pub fn options(&self, block: Div) -> Div {
        crate::ui::zone::zone(block, &self.options)
    }
    /// Whether the selected tab shows its ring.
    pub fn ring(&self, window: &Window) -> bool {
        crate::ui::keyboard_focused(&self.tabs, window)
    }
    /// The list as one zone; Esc goes back to the tabs. Left alone while a key
    /// is being recorded, so Tab can be bound.
    pub fn list<E: InteractiveElement>(
        &self,
        list: E,
        scroll: &gpui::UniformListScrollHandle,
        recording: bool,
    ) -> E {
        if recording {
            return list;
        }
        crate::ui::zone::back_to(crate::ui::zone::list(list, &self.list, scroll), &self.tabs)
    }
}
pub fn body(id: &'static str, focus: &FocusHandle, cx: &App) -> Stateful<Div> {
    let palette = crate::theme::palette(cx);
    div()
        .id(id)
        .track_focus(focus)
        .size_full()
        .relative()
        .min_h_0()
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .font_family(crate::ui::typography::body(cx))
        .text_size(crate::ui::typography::text(
            crate::ui::typography::BODY_SIZE,
        ))
        .bg(rgb(palette.background))
        .text_color(rgb(palette.text))
}
pub fn row() -> Div {
    div()
        .w_full()
        .h(px(56.))
        .flex()
        .items_center()
        .gap_4()
        .pr_2()
}
pub fn label(text: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .text_size(crate::ui::typography::sm())
        .child(text.into())
}
pub fn footer() -> Div {
    div()
        .flex()
        .flex_wrap()
        .flex_shrink_0()
        .items_center()
        .gap_2()
}
/// The footer's buttons before Save: one zone, ←→ inside; Save is its own stop.
pub fn footer_zone(focus: &FocusHandle) -> Div {
    crate::ui::zone::zone(div(), focus)
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
}
pub fn save<T: 'static>(
    id: impl Into<ElementId>,
    busy: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    crate::ui::button::accent_button(id, crate::i18n::text(cx, "Guardar"), busy, action, cx)
}
/// Folder-style tabs, as in Settings; compact so up to nine fit at the default width.
pub fn tab_strip(cx: &App) -> crate::ui::scrollbars::Scrollbars<Stateful<Div>> {
    crate::ui::panels::tab_strip(cx)
        .w_full()
        .overflow_x_scroll()
        .with_scrollbars()
}
pub fn tab<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    crate::ui::panels::tab(id, label, selected, disabled, action, cx).px_3()
}
/// Tabs and their option list touching, so the list reads as the tab's panel
/// (the window body's gap would otherwise separate them).
pub fn tabbed(
    tabs: impl IntoElement,
    tab: impl Into<ElementId>,
    list: impl IntoElement,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(tabs)
        .child(crate::ui::motion::page(
            tab,
            rgb(crate::theme::palette(cx).panel),
            list,
            cx,
        ))
}
/// Default size of every Sync settings window (the user's own size is remembered).
pub const WINDOW_SIZE: (f32, f32) = (860., 640.);
/// The explanation under the title of every Sync settings window.
pub fn header(cx: &App) -> Div {
    div()
        .text_size(crate::ui::typography::sm())
        .text_color(rgb(crate::theme::palette(cx).muted))
        .child(crate::i18n::text(
            cx,
            "Save your preferences. Existing instances change only when selected below.",
        ))
}
/// Overlay shown while saved settings are applied to existing instances.
pub fn apply_progress(
    completed: usize,
    total: usize,
    instance: &str,
    cx: &App,
) -> impl IntoElement + use<> {
    let palette = crate::theme::palette(cx);
    let fraction = if total == 0 {
        0.
    } else {
        completed as f32 / total as f32
    };
    let label = crate::i18n::localized_format!(
        cx,
        "Applying settings | {}/{}",
        "Aplicando ajustes | {}/{}",
        completed,
        total
    );
    crate::ui::closing::deferred(
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(crate::ui::panels::modal_dim(cx))
            .child(crate::ui::motion::dialog(
                div()
                    .w(px(420.))
                    .max_w_full()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .bg(rgb(palette.panel))
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .id("sync-progress-label")
                            .role(gpui::Role::Label)
                            .aria_label(label.clone())
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(palette.muted))
                            .truncate()
                            .child(instance.to_owned()),
                    )
                    .child(crate::ui::progress::bar(
                        "sync-progress-bar",
                        Some(fraction),
                        cx,
                    )),
                cx,
            )),
    )
    .with_priority(30)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    struct Probe {
        focus: FocusHandle,
        bounds: Rc<RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>,
    }
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            body("probe", &self.focus, cx).child(
                gpui::uniform_list(
                    "probe-rows",
                    2,
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|index| {
                                let text = ["Short", "A much longer settings label"][index];
                                let bounds = this.bounds.clone();
                                row().child(label(text)).child(
                                    gpui::canvas(
                                        move |rect, _, _| bounds.borrow_mut().push(rect),
                                        |_, _, _, _| {},
                                    )
                                    .w(px(CONTROL_WIDTH))
                                    .h(px(24.))
                                    .flex_shrink_0(),
                                )
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0(),
            )
        }
    }
    #[gpui::test]
    fn settings_controls_align_to_the_right_at_both_window_widths(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(crate::theme::Theme::default_at(temp.path())));
        for width in [560., 760.] {
            let bounds = Rc::new(RefCell::new(Vec::new()));
            let measured = bounds.clone();
            let view = cx.open_window(gpui::size(px(width), px(400.)), |_, cx| Probe {
                focus: cx.focus_handle(),
                bounds,
            });
            cx.update_window(view.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
            let values = measured.borrow();
            let rows = &values[values.len() - 2..];
            assert_eq!(rows[0].origin.x, rows[1].origin.x);
            assert!((f32::from(rows[0].right()) - (width - 24.)).abs() < 1.); // 16 px window padding + 8 px row inset
            assert_eq!(rows[1].origin.y - rows[0].origin.y, px(56.));
        }
    }
}
