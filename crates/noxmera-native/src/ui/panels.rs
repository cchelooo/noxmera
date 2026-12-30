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
    let colors = (p.panel, p.background);
    crate::ui::button::marked(id, label, disabled, selected, colors, action, cx)
        // Its strip is the tab stop ([`tab_keys`]).
        .tab_stop(false)
        .role(Role::Tab)
        .aria_selected(selected)
        .h(px(if selected { 38. } else { 32. }))
        .flex()
        .items_center()
        .mb(px(-1.))
        .px_4()
        .py_0()
        .flex_shrink_0()
        .when(selected, |tab| tab.border_b_0())
}
/// A strip of [`tab`]s as one tab stop: ←→ choose the tab next door, shown at
/// once; ↓ or Enter go into its content (Esc there comes back, see
/// [`crate::ui::zone::back_to`]). The tabs themselves are for the mouse.
pub fn tab_keys<T: 'static, E: InteractiveElement>(
    strip: E,
    focus: &gpui::FocusHandle,
    selected: usize,
    count: usize,
    select: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> E {
    let strip_focus = focus.clone();
    strip.track_focus(focus).on_key_down(cx.listener(
        move |this, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let target = match event.keystroke.key.as_str() {
                "left" | "h" => selected.checked_sub(1),
                "right" | "l" => Some(selected + 1).filter(|next| *next < count),
                "down" | "j" | "enter" => {
                    crate::ui::zone::focus_next(window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            };
            if let Some(index) = target {
                select(this, index, window, cx);
                // Some tabs focus their window when clicked; keys stay here.
                strip_focus.focus(window, cx);
                cx.notify();
            }
            cx.stop_propagation();
        },
    ))
}
/// The selected tab's ring while its strip has the keyboard ([`tab_keys`]).
pub fn tab_ring(tab: Stateful<Div>, selected: bool, ring: bool, cx: &App) -> Stateful<Div> {
    let focus = theme::palette(cx).focus;
    tab.when(selected && ring, |tab| tab.border_color(rgb(focus)))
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
fn modal_scrim() -> gpui::Rgba {
    gpui::rgba(0x000000aa)
}
/// That color over the whole window, fading in with its dialog. The first child of the
/// dialog's backdrop.
pub fn modal_dim(cx: &App) -> gpui::AnyElement {
    let dim = div().absolute().inset_0().bg(modal_scrim());
    crate::ui::motion::appear("modal-dim", dim, cx)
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
        .on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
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
                        .text_size(crate::ui::typography::lg())
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .child(control),
        )
}
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(crate::ui::typography::sm())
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
        // One line, at least 180 px at 100 %: a longer label pushes the control along.
        .child(
            div()
                .min_w(px(crate::ui::typography::grow(180.)))
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(label.into()),
        )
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
