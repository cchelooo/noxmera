//! Hover descriptions shown after resting the cursor on a label, so long
//! explanations do not take space in every row.
use crate::theme;
use gpui::{
    AnyView, App, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px, rgb,
};
use std::time::Duration;

/// Long enough not to flash while moving across a list.
pub const DELAY: Duration = Duration::from_millis(800);

struct Description {
    text: SharedString,
}
impl Render for Description {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        div()
            .max_w(px(460.))
            .px_3()
            .py_2()
            .bg(rgb(palette.elevated))
            .border_1()
            .border_color(rgb(palette.border))
            // A tooltip is drawn outside its window's text style.
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::sm())
            .text_color(rgb(palette.text))
            .child(self.text.clone())
    }
}
/// A tooltip builder for `.tooltip(...)`.
pub fn description(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Description { text: text.clone() }).into()
}

/// Full name on hover for a label that is cut with an ellipsis once it is longer
/// than `visible` characters (an estimate of what fits; short names get none).
pub fn full_name<E: gpui::StatefulInteractiveElement>(element: E, name: &str, visible: usize) -> E {
    if name.chars().count() <= visible {
        return element;
    }
    element
        .tooltip(description(name.to_owned()))
        .tooltip_show_delay(DELAY)
}
