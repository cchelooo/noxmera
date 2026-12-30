//! One progress bar for every slow action. A known fraction fills the track and glides
//! to each new value; an unknown amount slides a segment so the window never looks
//! frozen. Both move at the display's refresh rate, like Skins, and only while the bar
//! is on screen. With the system's animations off (`motion::refresh` tells GPUI) the
//! segment stands still in the middle.
use crate::theme;
use gpui::{
    Animation, AnimationExt, App, Div, ElementId, Role, SharedString, Stateful, div, prelude::*,
    px, relative, rgb,
};
use std::{cell::RefCell, collections::HashMap, time::Duration};

pub const HEIGHT: f32 = 6.;
const SEGMENT: f32 = 0.3;
const CYCLE: Duration = Duration::from_millis(1400);
/// How long a known bar takes to reach a new value.
const GLIDE: Duration = Duration::from_millis(280);

/// The last two values of each known bar (from, to), so a new value slides from the
/// previous one instead of jumping. Set once at startup; without it bars jump (tests).
#[derive(Default)]
pub struct Glides(RefCell<HashMap<SharedString, (f32, f32)>>);
impl gpui::Global for Glides {}

/// Where a known bar slides from and to for this frame.
fn glide(cx: &App, id: &SharedString, target: f32) -> (f32, f32) {
    let Some(glides) = cx.try_global::<Glides>() else {
        return (target, target);
    };
    let mut glides = glides.0.borrow_mut();
    if glides.len() > 512 {
        glides.clear();
    }
    let entry = glides.entry(id.clone()).or_insert((target, target));
    if (entry.1 - target).abs() > 0.0005 {
        *entry = (entry.1, target);
    }
    *entry
}

/// `fraction` is clamped to 0–1; `None` means the work has no measurable total.
pub fn bar(id: impl Into<SharedString>, fraction: Option<f32>, cx: &App) -> Stateful<Div> {
    let id: SharedString = id.into();
    let palette = theme::palette(cx);
    let selector = id.clone();
    let track = div()
        .id(ElementId::Name(id.clone()))
        .debug_selector(move || selector.to_string())
        .role(Role::ProgressIndicator)
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .flex_shrink_0()
        .rounded(px(HEIGHT / 2.))
        .overflow_hidden()
        .bg(rgb(palette.border));
    match fraction {
        Some(fraction) => {
            let target = fraction.clamp(0., 1.);
            let (from, to) = glide(cx, &id, target);
            let fill = div().h_full().bg(rgb(palette.action));
            let fill = if from == to {
                fill.w(relative(to)).into_any_element()
            } else {
                // A new id per value restarts the glide from the previous value.
                fill.with_animation(
                    ElementId::Name(format!("{id}-glide-{to:.4}").into()),
                    Animation::new(GLIDE).with_easing(gpui::ease_out_quint()),
                    move |fill, delta| fill.w(relative(from + (to - from) * delta)),
                )
                .into_any_element()
            };
            track
                .aria_label(format!("{:.0}%", target * 100.))
                .child(fill)
        }
        None if cx.reduce_motion() => track.child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .left(relative((1. - SEGMENT) / 2.))
                .w(relative(SEGMENT))
                .bg(rgb(palette.action)),
        ),
        None => track.child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(SEGMENT))
                .bg(rgb(palette.action))
                .with_animation(
                    ElementId::Name(format!("{id}-slide").into()),
                    // No frame cap: it follows the display (120/144 Hz panels too).
                    Animation::new(CYCLE)
                        .repeat()
                        .with_easing(gpui::ease_in_out),
                    // From fully hidden on the left to fully hidden on the right.
                    |segment, delta| segment.left(relative(delta * (1. + SEGMENT) - SEGMENT)),
                ),
        ),
    }
}

/// An empty-list message that gains a moving bar while its list is still loading.
pub fn busy_or(
    busy: bool,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &App,
) -> gpui::AnyElement {
    if busy {
        loading(id, text, cx).into_any_element()
    } else {
        text.into().into_any_element()
    }
}

/// A short status line above a bar, for lists and panels that are still loading.
pub fn loading(id: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> Div {
    let palette = theme::palette(cx);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .max_w(px(320.))
        .child(
            div()
                .text_size(crate::ui::typography::sm())
                .text_color(rgb(palette.muted))
                .truncate()
                .child(text.into()),
        )
        .child(bar(id, None, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bar(f32);
    impl gpui::Render for Bar {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().w(px(200.)).child(bar("glide-test", Some(self.0), cx))
        }
    }

    #[gpui::test]
    fn a_known_bar_glides_from_its_previous_value(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            cx.set_global(Glides::default());
            let id: SharedString = "a".into();
            assert_eq!(glide(cx, &id, 0.2), (0.2, 0.2), "first value: no glide");
            assert_eq!(glide(cx, &id, 0.8), (0.2, 0.8));
            assert_eq!(
                glide(cx, &id, 0.8),
                (0.2, 0.8),
                "same value keeps its glide"
            );
            assert_eq!(glide(cx, &id, 1.0), (0.8, 1.0));
        });
        // Drawing mid-glide works and settles on the new value.
        let window = cx.open_window(gpui::size(px(300.), px(60.)), |_, _| Bar(0.25));
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        draw(cx);
        window
            .update(cx, |bar, _, cx| {
                bar.0 = 0.75;
                cx.notify();
            })
            .unwrap();
        draw(cx);
        cx.executor().advance_clock(GLIDE * 2);
        draw(cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        assert!(visual.debug_bounds("glide-test").is_some());
    }
}
