use gpui::{
    AccessibleAction, Context, Div, ElementId, Role, SharedString, Stateful, Window, div,
    prelude::*, px, rgb,
};
use std::rc::Rc;
#[cfg(test)]
mod tests;

pub const COMPACT_HEIGHT: f32 = 32.;

fn label_without_ellipsis(label: impl Into<SharedString>) -> SharedString {
    let label = label.into();
    let value = label.trim_end();
    match value
        .strip_suffix('…')
        .or_else(|| value.strip_suffix("..."))
    {
        Some(value) => value.trim_end().to_owned().into(),
        None => label,
    }
}

pub fn compact_button<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    compact(button(id, label, disabled, action, cx))
}
pub fn compact_accent_button<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    compact(accent_button(id, label, disabled, action, cx))
}
fn compact(button: Stateful<Div>) -> Stateful<Div> {
    button
        .h(px(COMPACT_HEIGHT))
        .flex_shrink_0()
        .px_2()
        .text_size(crate::ui::typography::text(
            crate::ui::typography::COMPACT_SIZE,
        ))
        .line_height(crate::ui::typography::text(18.))
}

pub fn button<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let label = label_without_ellipsis(label);
    sized(control(id, label.clone(), disabled, action, cx), label)
}
/// An entry of a side menu: marked while it is the chosen one, and the mark fades out when
/// another one is.
pub fn menu_entry<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    chosen: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let p = crate::theme::palette(cx);
    let colors = (p.selection, p.panel);
    marked(id, label, disabled, chosen, colors, action, cx)
}
/// A button among several where one is the choice (a loader, a skin model): marked like
/// [`menu_entry`].
pub fn choice<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    chosen: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let p = crate::theme::palette(cx);
    let colors = (p.selection, p.elevated);
    marked(id, label, disabled, chosen, colors, action, cx)
}
/// `colors`: while it is the chosen one, and while it is not.
pub fn marked<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    chosen: bool,
    (mark, rest): (u32, u32),
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let label = label_without_ellipsis(label);
    let entry = control(id, label.clone(), disabled, action, cx);
    sized(
        crate::ui::motion::chosen(entry, chosen, rgb(mark), cx),
        label,
    )
    .bg(rgb(if chosen { mark } else { rest }))
}
fn sized(button: Stateful<Div>, label: SharedString) -> Stateful<Div> {
    button
        .h(px(crate::ui::input::FIELD_HEIGHT))
        // A constrained vertical menu must scroll instead of flattening controls.
        .flex_shrink_0()
        .py_0()
        .flex()
        .items_center()
        .line_height(crate::ui::typography::text(
            crate::ui::input::FIELD_LINE_HEIGHT,
        ))
        .text_size(crate::ui::typography::text(
            crate::ui::input::FIELD_TEXT_SIZE,
        ))
        .whitespace_nowrap()
        .child(label)
}

pub fn accent_button<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    action_button(id, label, disabled, true, action, cx)
}
/// Select a button's palette before registering its single hover style.
pub fn action_button<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    highlighted: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    if !highlighted {
        return button(id, label, disabled, action, cx);
    }
    let p = crate::theme::palette(cx);
    let label = label_without_ellipsis(label);
    sized(
        control_with_colors(
            id,
            label.clone(),
            disabled,
            action,
            (p.action_bg, p.action_hover),
            cx,
        ),
        label,
    )
    .text_color(rgb(if disabled { p.disabled } else { p.action }))
}

pub fn control<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let palette = crate::theme::palette(cx);
    control_with_colors(
        id,
        label,
        disabled,
        action,
        (palette.elevated, palette.hover),
        cx,
    )
}

/// Result lists can pair each installed/queued surface with its hover color.
pub fn control_with_colors<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    backgrounds: (u32, u32),
    cx: &mut Context<T>,
) -> Stateful<Div> {
    styled_control(id, label, disabled, action, Some(backgrounds), cx)
}

/// An inline control inherits its row's surface, including the row hover.
pub fn bare_control<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    styled_control(id, label, disabled, action, None, cx)
}

fn styled_control<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    backgrounds: Option<(u32, u32)>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let palette = crate::theme::palette(cx);
    let label = label_without_ellipsis(label);
    let mut button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .px_3()
        .py_1p5()
        .rounded_none()
        .border_1()
        .border_color(rgb(palette.border))
        .when_some(backgrounds, |button, colors| button.bg(rgb(colors.0)))
        .text_color(rgb(if disabled {
            palette.disabled
        } else {
            palette.text
        }));
    if disabled {
        button = button.aria_description(crate::i18n::text(cx, "No disponible"));
    }
    if !disabled {
        let action = Rc::new(action);
        let click = action.clone();
        let keyboard = action.clone();
        button = button
            .tab_index(0)
            .cursor_pointer()
            .when_some(backgrounds, |button, colors| {
                crate::ui::motion::lit(button, rgb(colors.1), cx)
            })
            .focus_visible(|style| style.border_color(rgb(palette.focus)))
            .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        keyboard(this, window, cx);
                        cx.stop_propagation();
                    }
                }),
            );
        let entity = cx.entity().downgrade();
        button = button.on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            let _ = entity.update(cx, |this, cx| action(this, window, cx));
        });
        // A scrolled panel brings it into view when the keyboard reaches it.
        button = crate::ui::zone::revealable(button);
    }
    button
}

/// Draw the checkbox instead of using a font glyph, whose size varies by platform.
pub fn checkbox<T: 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let label = label.into();
    checkbox_with(id, label.clone(), label, checked, disabled, action, cx)
}

/// A checkbox that shows `content`, such as an icon and a name; `label` is what it is called.
pub fn checkbox_with<T: 'static>(
    id: impl Into<ElementId>,
    label: SharedString,
    content: impl IntoElement,
    checked: bool,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let palette = crate::theme::palette(cx);
    control(id, label.clone(), disabled, action, cx)
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_description(crate::i18n::text(
            cx,
            if checked { "Activado" } else { "Desactivado" },
        ))
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py_1()
        // Invisible until the keyboard reaches it: the ring goes around the box
        // and its label (the box's own border already means "checked").
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |style| style.border_color(rgb(palette.focus)))
        // On whatever it sits on: a window, a card or a footer.
        .bg(gpui::transparent_black())
        .child(
            crate::ui::tick::tick("tick", checked, crate::ui::tick::Tone::Option)
                .disabled(disabled),
        )
        .child(content)
}
