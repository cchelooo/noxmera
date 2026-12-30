use crate::ui::{
    closing::{Closing, bar, slot},
    motion::{self, Stretch},
    sift::{Layout, Sift, View},
};
use gpui::{
    Context, Hsla, Modifiers, Render, TestAppContext, UniformListScrollHandle, VisualTestContext,
    Window, div, point, prelude::*, px, rgb,
};
use std::time::Duration;

const NOTE: u32 = 0x123456;
const BELOW: u32 = 0x654321;

struct Host {
    note: Option<String>,
    leaving: Closing<String>,
    /// A part that folds, 60 tall.
    open: bool,
    fold: (Stretch, f32),
    clicks: usize,
}
impl Host {
    fn new(note: Option<&str>) -> Self {
        Self {
            note: note.map(str::to_owned),
            leaving: Closing::default(),
            open: true,
            fold: Default::default(),
            clicks: 0,
        }
    }
}
impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note = bar(
            self,
            "note-bar",
            slot!(note, leaving),
            10.,
            window,
            cx,
            |this, cx| {
                this.note.clone().map(|text| {
                    div()
                        .id("note")
                        .h(px(100.))
                        .flex_shrink_0()
                        .bg(rgb(NOTE))
                        .on_click(cx.listener(|this, _, _, _| this.clicks += 1))
                        .child(text)
                })
            },
        );
        let open = f32::from(u8::from(self.open));
        self.fold.1 = self.fold.0.follow(open, window, cx);
        let part = (self.fold.1 > 0.).then(|| {
            super::fold(
                "part",
                self.fold.1,
                10.,
                div().h(px(60.)).flex_shrink_0(),
                cx,
            )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(note)
            .children(part)
            .child(div().h(px(20.)).flex_shrink_0().bg(rgb(BELOW)))
    }
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}
/// Where what is painted in `color` starts and how much of it is lit.
fn seen(color: u32, cx: &mut VisualTestContext) -> Option<(f32, f32)> {
    let color: Hsla = rgb(color).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().find_map(|quad| {
            let painted = quad.background.as_solid()?;
            (painted.h == color.h).then(|| (quad.bounds.origin.y.0 / scale, painted.a))
        })
    })
}
fn below(cx: &mut VisualTestContext) -> f32 {
    seen(BELOW, cx).expect("what is below shows").0
}
/// Frames until what is below stops at `goal`, always towards it.
fn settle(goal: f32, cx: &mut VisualTestContext) -> usize {
    let mut last = below(cx);
    for frames in 1..60 {
        frame(cx);
        let now = below(cx);
        assert!(
            (goal - now).abs() <= (goal - last).abs() + 0.01,
            "{now} after {last}, on its way to {goal}"
        );
        last = now;
        if (now - goal).abs() < 0.01 {
            return frames;
        }
    }
    panic!("stopped at {last}, not at {goal}");
}

#[gpui::test]
fn a_notice_makes_room_as_it_comes_and_gives_it_back(cx: &mut TestAppContext) {
    cx.update(motion::enable);
    let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Host::new(None));
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    frame(cx);
    assert_eq!(below(cx), 70.);

    let tell = |note: Option<&str>, cx: &mut VisualTestContext| {
        let note = note.map(str::to_owned);
        view.update(cx, |host, _, cx| {
            host.note = note;
            cx.notify();
        })
        .unwrap();
    };
    tell(Some("It crashed"), cx);
    frame(cx);
    frame(cx);
    let (_, lit) = seen(NOTE, cx).expect("the notice is on its way");
    assert!(lit < 1.);
    assert!(settle(180., cx) > 3, "it takes a while");
    frame(cx);
    frame(cx);
    assert_eq!(seen(NOTE, cx), Some((0., 1.)));
    cx.simulate_click(point(px(50.), px(50.)), Modifiers::default());
    assert_eq!(view.read_with(cx, |host, _| host.clicks).unwrap(), 1);

    tell(None, cx);
    frame(cx);
    frame(cx);
    assert!(seen(NOTE, cx).is_some_and(|(_, lit)| lit > 0. && lit < 1.));
    // What is left of it answers nothing.
    cx.simulate_click(point(px(50.), px(5.)), Modifiers::default());
    assert_eq!(view.read_with(cx, |host, _| host.clicks).unwrap(), 1);
    settle(70., cx);
    frame(cx);
    assert_eq!(seen(NOTE, cx), None);
}

#[gpui::test]
fn what_is_there_from_the_start_or_with_animations_off_just_shows(cx: &mut TestAppContext) {
    for on in [true, false] {
        cx.update(if on { motion::enable } else { motion::disable });
        let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| {
            Host::new(Some("It crashed"))
        });
        let mut visual = VisualTestContext::from_window(view.into(), cx);
        frame(&mut visual);
        assert_eq!(seen(NOTE, &mut visual), Some((0., 1.)), "animations: {on}");
        assert_eq!(below(&mut visual), 180.);
        if !on {
            view.update(&mut visual, |host, _, cx| {
                (host.note, host.open) = (None, false);
                cx.notify();
            })
            .unwrap();
            frame(&mut visual);
            assert_eq!(below(&mut visual), 0.);
        }
    }
}

#[gpui::test]
fn a_part_folds_and_opens_again_from_where_it_is(cx: &mut TestAppContext) {
    cx.update(motion::enable);
    let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Host::new(None));
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    frame(cx);
    let fold = |open: bool, cx: &mut VisualTestContext| {
        view.update(cx, |host, _, cx| {
            host.open = open;
            cx.notify();
        })
        .unwrap();
    };
    fold(false, cx);
    for _ in 0..4 {
        frame(cx);
    }
    let halfway = below(cx);
    assert!(halfway > 0. && halfway < 70., "{halfway}");
    fold(true, cx);
    frame(cx);
    let turned = below(cx);
    assert!((turned - halfway).abs() < 25., "{turned} from {halfway}");
    settle(70., cx);
    fold(false, cx);
    settle(0., cx);
}

#[gpui::test]
fn the_pictures_of_a_grid_change_place_without_flying_over_the_rest(cx: &mut TestAppContext) {
    struct Grid(UniformListScrollHandle);
    impl Render for Grid {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = |range: std::ops::Range<usize>, _: &mut Window, _: &mut gpui::App| {
                range.map(|_| div().h(px(100.))).collect::<Vec<_>>()
            };
            gpui::uniform_list("grid", 4, rows)
                .size_full()
                .track_scroll(&self.0)
        }
    }
    cx.update(motion::enable);
    let scroll = UniformListScrollHandle::new();
    let view = cx.open_window(gpui::size(px(300.), px(200.)), |_, _| Grid(scroll.clone()));
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    frame(&mut visual);
    let view = View::of(&scroll);
    let layout = Layout {
        row: 100.,
        columns: 3,
        step: 90.,
    };
    let old = ["a", "b", "c", "d", "e"].map(|key| (key.to_owned(), key));
    let mut sift = Sift::default();
    let mut turn = |old: &[(String, &'static str)], new: &[&str], sift: &mut Sift<_>| {
        let new = new.iter().map(|key| key.to_string()).collect();
        visual.update(|_, cx| sift.turn(layout, (view, old.to_vec()), (view.top(), new), cx));
    };
    let gone = |sift: &Sift<&'static str>| {
        let mut gone = Vec::new();
        sift.gone(|key| {
            gone.push(*key);
            div().into_any_element()
        });
        gone.sort_unstable();
        gone
    };
    // The first one does not move: it stays lit. The last one goes out and comes on up there.
    turn(&old, &["a", "e"], &mut sift);
    assert_eq!(sift.shift("a", div()).style().opacity, None);
    let mut moved = sift.shift("e", div());
    assert_eq!(moved.style().opacity, Some(0.));
    assert_eq!(moved.style().inset.left, Some(px(0.).into()));
    assert_eq!(gone(&sift), ["b", "c", "d", "e"]);
    // Another letter before the next frame goes on from there.
    let left = [old[0].clone(), old[4].clone()];
    turn(&left, &["e"], &mut sift);
    assert_eq!(gone(&sift), ["a", "b", "c", "d", "e", "e"]);
}

#[gpui::test]
fn a_rewound_list_still_knows_its_height(cx: &mut TestAppContext) {
    struct List(UniformListScrollHandle);
    impl Render for List {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = |range: std::ops::Range<usize>, _: &mut Window, _: &mut gpui::App| {
                range.map(|_| div().h(px(50.))).collect::<Vec<_>>()
            };
            let list = gpui::uniform_list("list", 20, rows).size_full();
            list.track_scroll(&self.0)
        }
    }
    cx.update(motion::enable);
    let scroll = UniformListScrollHandle::new();
    let view = cx.open_window(gpui::size(px(300.), px(200.)), |_, _| List(scroll.clone()));
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    frame(&mut visual);
    let rows = |keys: &[&'static str]| -> Vec<(String, &'static str)> {
        keys.iter().map(|key| (key.to_string(), *key)).collect()
    };
    let mut sift = Sift::default();
    // Two letters in the same frame.
    for (old, new) in [
        (&["a", "b", "c"][..], &["b", "c"][..]),
        (&["b", "c"], &["c"]),
    ] {
        let was = View::of(&scroll);
        View::rewind(&scroll);
        let new = new.iter().map(|key| key.to_string()).collect();
        let layout = Layout::rows(50.);
        visual.update(|_, cx| sift.turn(layout, (was, rows(old)), (was.top(), new), cx));
    }
    // It starts where it was seen, two rows down.
    let mut last = sift.shift("c", div());
    assert_eq!(last.style().inset.top, Some(px(100.).into()));
}
