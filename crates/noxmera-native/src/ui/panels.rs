//! Shared form primitives for launcher and instance settings.
use crate::{theme, ui::input::TextInput};
use gpui::{
    App, Context, Div, ElementId, Entity, IntoElement, Role, SharedString, Stateful, Window, div,
    prelude::*, px, rgb,
};

/// Tabs share the panel's top edge; the selected tab extends into the panel.
pub fn tab_strip(cx: &App) -> Stateful<Div> {
    div()
        .id("settings-tab-strip")
        .flex()
        .items_end()
        .flex_shrink_0()
        .h(px(38.))
        .border_b_1()
        .border_color(rgb(theme::palette(cx).border))
        .role(Role::TabList)
}
pub fn tab<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let p = theme::palette(cx);
    crate::ui::button::button(id, label, disabled, action, cx)
        .role(Role::Tab)
        .aria_selected(selected)
        .h(px(if selected { 38. } else { 32. }))
        .flex()
        .items_center()
        .mb(px(-1.))
        .px_4()
        .py_0()
        .flex_shrink_0()
        .bg(rgb(if selected { p.panel } else { p.background }))
        .when(selected, |tab| tab.border_b_0())
}
pub fn tab_panel(cx: &App) -> Stateful<Div> {
    div()
        .id("settings-tab-panel")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .border_1()
        .border_t_0()
        .border_color(rgb(theme::palette(cx).border))
        .bg(rgb(theme::palette(cx).panel))
        .role(Role::TabPanel)
}
/// The one dimming color behind every dialog, progress overlay and popup window.
pub fn modal_scrim() -> gpui::Rgba {
    gpui::rgba(0x000000aa)
}
pub fn modal_blocker<T: 'static>(
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id("java-parent-blocker")
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            action(this, window, cx);
            cx.stop_propagation();
        }))
        .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
}

pub fn card(title: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    let p = theme::palette(cx);
    let title = title.into();
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.panel))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .id(title.clone())
                        .role(Role::Heading)
                        .aria_label(title.clone())
                        .text_lg()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .child(control),
        )
}
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(rgb(theme::palette(cx).muted))
        .child(text.into())
}
pub fn row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .min_w_0()
        .child(div().w(px(180.)).flex_shrink_0().child(label.into()))
        .child(control)
}
pub fn field(input: &Entity<TextInput>, enabled: bool, cx: &App) -> Div {
    if enabled {
        div().min_w_0().child(input.clone())
    } else {
        div()
            .min_w_0()
            .h(px(crate::ui::input::FIELD_HEIGHT))
            .px_3()
            .flex()
            .items_center()
            .border_1()
            .border_color(rgb(theme::palette(cx).border))
            .text_color(rgb(theme::palette(cx).disabled))
            .overflow_hidden()
            .child(input.read(cx).value())
    }
}
pub fn step_button<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    crate::ui::button::button(id, label, disabled, action, cx)
        .w(px(32.))
        .h(px(crate::ui::input::FIELD_HEIGHT))
        .p_0()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
}
pub fn format_duration(seconds: u64, always_hours: bool) -> String {
    if !always_hours && seconds < 3600 {
        format!("{} min", seconds / 60)
    } else if !always_hours && seconds >= 86400 {
        format!(
            "{} d {} h {:02} min",
            seconds / 86400,
            seconds / 3600 % 24,
            seconds / 60 % 60
        )
    } else {
        format!("{} h {:02} min", seconds / 3600, seconds / 60 % 60)
    }
}
