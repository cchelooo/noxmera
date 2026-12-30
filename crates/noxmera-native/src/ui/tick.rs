//! The box of every check in the launcher, with its mark. It changes color little by little
//! when it is checked or unchecked, as Sonora's do.
use super::motion::{self, Level};
use gpui::prelude::*;
use gpui::{App, ElementId, IntoElement, RenderOnce, Rgba, SharedString, Window, div, px, rgb};

/// What a check is for, which sets its colors.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    /// An option of a form.
    Option,
    /// Something in a list that is on or picked: mods, downloads.
    Item,
}

#[derive(IntoElement)]
pub struct Tick {
    id: ElementId,
    checked: bool,
    disabled: bool,
    tone: Tone,
    size: f32,
}
/// `key` names what is checked, not its position: a list that filters or scrolls puts another
/// row in the same place, and that is not a change.
pub fn tick(key: impl Into<SharedString>, checked: bool, tone: Tone) -> Tick {
    Tick {
        id: ElementId::Name(key.into()),
        checked,
        disabled: false,
        tone,
        size: 20.,
    }
}
impl Tick {
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}
impl RenderOnce for Tick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        let (checked, disabled) = (self.checked, self.disabled);
        let flat = |on: bool| f32::from(u8::from(on));
        // The gray of a disabled one comes little by little too: changing a mod disables them
        // all for an instant, and the whole column blinked.
        let (level, gray) = if motion::on(cx) {
            let levels = window.use_keyed_state(self.id, cx, |_, _| {
                (Level::at(checked), Level::at(disabled))
            });
            levels.update(cx, |(level, gray), cx| {
                let level = level.follow(checked, window, cx);
                (level, gray.follow(disabled, window, cx))
            })
        } else {
            (flat(checked), flat(disabled))
        };
        // Each color: unchecked, checked.
        let between = |off: u32, on: u32| -> Rgba { motion::mix(rgb(off), rgb(on), level) };
        let grayed = |color: Rgba| motion::mix(color, rgb(p.disabled), gray);
        let (edge, back, mark) = match self.tone {
            Tone::Option => (
                between(p.muted, p.focus),
                between(p.elevated, p.selection),
                p.text,
            ),
            Tone::Item => (
                grayed(between(p.muted, p.action)),
                between(p.panel, p.action_bg),
                p.action,
            ),
        };
        div()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .size(px(self.size))
            .border_1()
            .border_color(edge)
            .bg(back)
            .text_size(px(self.size * 0.7))
            .line_height(px(self.size - 2.))
            .text_color(motion::mix(back, grayed(rgb(mark)), level))
            .when(level > 0., |tick| tick.child("✓"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render};
    use std::time::Duration;

    /// Colors by their lightness, in thousandths.
    fn light(color: gpui::Hsla) -> i32 {
        (color.l * 1000.).round() as i32
    }
    struct Rows(Vec<(&'static str, bool)>);
    impl Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().children(
                self.0
                    .iter()
                    .map(|(name, checked)| tick(*name, *checked, Tone::Item)),
            )
        }
    }

    #[gpui::test]
    fn a_check_changes_little_by_little_but_not_when_the_list_does(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
            motion::enable(cx);
        });
        let view = cx.open_window(gpui::size(px(200.), px(200.)), |_, _| {
            Rows(vec![("sodium", true), ("lithium", false)])
        });
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let cx = &mut visual;
        let (off, on) = cx.update(|_, cx| {
            let p = crate::theme::palette(cx);
            (light(rgb(p.panel).into()), light(rgb(p.action_bg).into()))
        });
        let mut frame = |rows: Option<Vec<(&'static str, bool)>>| -> Vec<i32> {
            if let Some(rows) = rows {
                view.update(cx, |view, _, cx| {
                    view.0 = rows;
                    cx.notify();
                })
                .unwrap();
            }
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
                window
                    .painted_quads()
                    .iter()
                    .filter(|quad| quad.bounds.size.width.as_f32() == 20. * window.scale_factor())
                    .filter_map(|quad| quad.background.as_solid())
                    .map(light)
                    // The borders are lighter than any of the backgrounds.
                    .filter(|light| *light < 400)
                    .collect()
            })
        };
        assert_eq!(frame(None), [on, off]);
        // Filtered: another row in the first place, as it is.
        assert_eq!(frame(Some(vec![("lithium", false)])), [off]);
        frame(Some(vec![("lithium", true)]));
        frame(None);
        let halfway = frame(None);
        assert!(halfway[0] != on && halfway[0] != off, "{halfway:?}");
        for _ in 0..8 {
            frame(None);
        }
        assert_eq!(frame(None), [on]);
    }
}
