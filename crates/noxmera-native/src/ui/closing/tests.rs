use super::*;
use gpui::{
    Hsla, Modifiers, Render, TestAppContext, VisualTestContext, div, point, prelude::*, px, rgb,
};
use std::time::Duration;

const PANEL: u32 = 0x123456;

struct Host {
    dialog: Option<String>,
    leaving: Closing<String>,
    clicks: (usize, usize),
    focus: FocusHandle,
    keys: usize,
    drawn: Vec<String>,
}
impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialog = draw(self, slot!(dialog, leaving), cx, |this, cx| {
            let text = this.dialog.clone()?;
            this.drawn.push(text.clone());
            Some(deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .child(motion::dialog(
                        div()
                            .id("panel")
                            .track_focus(&this.focus)
                            .on_key_down(cx.listener(|this, _, _, _| this.keys += 1))
                            .size(px(100.))
                            .bg(rgb(PANEL))
                            .on_click(cx.listener(|this, _, _, _| this.clicks.1 += 1))
                            .child(text),
                        cx,
                    )),
            ))
        });
        div()
            .size_full()
            .child(
                div()
                    .id("below")
                    .size_full()
                    .on_click(cx.listener(|this, _, _, _| this.clicks.0 += 1)),
            )
            .children(dialog)
    }
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}
/// How much of the dialog's panel shows.
fn shown(cx: &mut VisualTestContext) -> f32 {
    let color: Hsla = rgb(PANEL).into();
    cx.update(|window, _| {
        let quads = window.painted_quads();
        let solid = quads.iter().filter_map(|quad| quad.background.as_solid());
        let panel = solid.filter(|painted| painted.h == color.h);
        panel.map(|painted| painted.a).fold(0., f32::max)
    })
}
fn click(cx: &mut VisualTestContext) {
    cx.simulate_click(point(px(50.), px(50.)), Modifiers::default());
}

#[gpui::test]
fn a_closed_dialog_fades_and_leaves_the_mouse_to_what_is_below(cx: &mut TestAppContext) {
    for on in [true, false] {
        if on {
            cx.update(motion::enable);
        } else {
            cx.update(motion::disable);
        }
        let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, cx| Host {
            dialog: Some("Rename".into()),
            leaving: Closing::default(),
            clicks: (0, 0),
            focus: cx.focus_handle(),
            keys: 0,
            drawn: Vec::new(),
        });
        let mut visual = VisualTestContext::from_window(view.into(), cx);
        let cx = &mut visual;
        for _ in 0..30 {
            frame(cx);
        }
        assert_eq!(shown(cx), 1.);
        click(cx);
        view.update(cx, |view, window, cx| view.focus.focus(window, cx))
            .unwrap();
        frame(cx);
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |view, _| {
            assert_eq!((view.clicks, view.keys), ((0, 1), 1))
        })
        .unwrap();
        view.update(cx, |view, _, cx| {
            view.dialog = None;
            view.drawn.clear();
            cx.notify();
        })
        .unwrap();
        frame(cx);
        if !on {
            assert_eq!(shown(cx), 0.);
            view.read_with(cx, |view, _| assert!(view.drawn.is_empty()))
                .unwrap();
            continue;
        }
        frame(cx);
        let first = shown(cx);
        frame(cx);
        let second = shown(cx);
        assert!(
            first < 1. && second < first && second > 0.,
            "{first} {second}"
        );
        click(cx);
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |view, _| {
            assert_eq!(view.keys, 1, "a second Enter does nothing");
            // It is drawn with what it held, and the view already goes on without it.
            assert_eq!(view.drawn.first().unwrap(), "Rename");
            assert!(view.dialog.is_none());
            assert_eq!(view.clicks, (1, 1), "the click reaches what is below");
        })
        .unwrap();
        for _ in 0..12 {
            frame(cx);
        }
        assert_eq!(shown(cx), 0.);
        view.read_with(cx, |view, _| assert!(view.leaving.last.is_none()))
            .unwrap();
        // Nothing asks for more frames.
        assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0);
    }
}
