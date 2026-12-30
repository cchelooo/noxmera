use super::*;
use crate::theme::{self, Theme};
use gpui::{Context, Render, TestAppContext, VisualTestContext, div, rgb, solid_background};

#[test]
fn automatic_follows_the_system_and_who_draws_while_a_choice_wins() {
    for (choice, system_still, software, expected) in [
        (Animations::Auto, false, false, true),
        (Animations::Auto, true, false, false),
        (Animations::Auto, false, true, false),
        (Animations::On, true, true, true),
        (Animations::Off, false, false, false),
    ] {
        assert_eq!(moves(choice, system_still, software), expected);
    }
}

#[test]
fn a_highlight_comes_on_at_once_fades_out_once_and_then_rests() {
    let (mut state, color, start) = (GlowState::default(), gpui::red(), Instant::now());
    let at = |ms: u64| start + Duration::from_millis(ms);
    assert!(state.step(false, color, at(0)).is_none());
    assert!(state.step(true, color, at(10)).is_none());
    let (_, first) = state.step(false, color, at(20)).unwrap();
    assert_eq!(first, 1.);
    let (_, later) = state.step(false, color, at(50)).unwrap();
    assert!(later < first && later > 0.);
    // Back under the pointer: the element is lit again, nothing is left over it.
    assert!(state.step(true, color, at(60)).is_none());
    let mut frames = 0;
    for ms in (70..400).step_by(16) {
        frames += usize::from(state.step(false, color, at(ms)).is_some());
    }
    assert!((5..=9).contains(&frames), "{frames} frames");
    assert!(state.fade.is_none());
}

#[test]
fn a_late_frame_does_not_skip_the_movement() {
    let start = Instant::now();
    let mut clock = Clock::default();
    assert_eq!(clock.advance(start, Duration::from_millis(160)), 0.);
    let late = clock.advance(
        start + Duration::from_millis(900),
        Duration::from_millis(160),
    );
    assert!((late - 0.2).abs() < 0.001, "{late}");
}

struct Probe;
impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = lit(
            div()
                .id("row")
                .debug_selector(|| "row".into())
                .w(px(100.))
                .h(px(40.))
                .bg(rgb(0x101010)),
            rgb(0x303030),
            cx,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .child(row.child("Row"))
            .child(dialog(
                div()
                    .debug_selector(|| "dialog".into())
                    .w(px(100.))
                    .h(px(40.)),
                cx,
            ))
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}
/// Draws frames 16 ms apart until nothing asks for another; how many it took.
fn settle(cx: &mut VisualTestContext) -> usize {
    for frame in 0..60 {
        if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
            return frame;
        }
        cx.executor().advance_clock(Duration::from_millis(16));
        draw(cx);
    }
    panic!("the animation never rests");
}

#[gpui::test]
fn movement_never_changes_the_layout_and_stops_asking_for_frames(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|cx| cx.set_global(Theme::default_at(temp.path())));
    let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Probe);
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    draw(cx);
    // Off (as before `init`): everything shows on the first frame.
    let places = |cx: &mut VisualTestContext| {
        (
            cx.debug_bounds("row").unwrap(),
            cx.debug_bounds("dialog").unwrap(),
        )
    };
    let still = places(cx);
    assert_eq!(settle(cx), 0);

    cx.update(|_, cx| {
        enable(cx);
        cx.refresh_windows();
    });
    draw(cx);
    assert_eq!(places(cx), still);
    assert!(settle(cx) > 3);
    assert_eq!(places(cx), still);
    // The same dialog drawn again rests.
    view.update(cx, |_, _, cx| cx.notify()).unwrap();
    draw(cx);
    assert_eq!(settle(cx), 0);
}

#[gpui::test]
fn the_pointer_lights_presses_and_leaves_a_fading_row(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        cx.set_global(Theme::default_at(temp.path()));
        cx.set_global(Motion {
            on: true,
            software: false,
        });
    });
    let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Probe);
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    draw(cx);
    settle(cx);
    let painted = |cx: &mut VisualTestContext, color: Hsla| {
        cx.update(|window, _| {
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.background == solid_background(color))
        })
    };
    let center = cx.debug_bounds("row").unwrap().center();
    let hover: Hsla = rgb(0x303030).into();
    let pressed: Hsla =
        cx.update(|_, cx| mix(rgb(0x303030), rgb(theme::palette(cx).text), PRESS).into());
    cx.simulate_mouse_move(center, None, Default::default());
    draw(cx);
    assert!(painted(cx, hover));
    assert_eq!(settle(cx), 0, "a lit row rests");

    cx.simulate_mouse_down(center, MouseButton::Left, Default::default());
    draw(cx);
    assert!(painted(cx, pressed));
    cx.simulate_mouse_up(center, MouseButton::Left, Default::default());
    draw(cx);
    assert!(settle(cx) > 3, "the press goes back slowly");
    assert!(painted(cx, hover) && !painted(cx, pressed));

    cx.simulate_mouse_move(gpui::point(px(290.), px(290.)), None, Default::default());
    draw(cx);
    // The first frame out still shows the whole highlight, then it goes.
    assert!(painted(cx, hover));
    assert!(settle(cx) > 3);
    assert!(!painted(cx, hover));
}

struct Pages(usize);
impl Render for Pages {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(page(
            ("page", self.0),
            rgb(0x123456),
            div()
                .debug_selector(|| "page".into())
                .w(px(100.))
                .h(px(40.)),
            cx,
        ))
    }
}

#[gpui::test]
fn a_page_comes_out_of_its_background_without_moving(cx: &mut TestAppContext) {
    cx.update(enable);
    let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Pages(0));
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    // How much of the cover the last frame painted.
    let cover = |cx: &mut VisualTestContext| {
        cx.update(|window, _| {
            let back: Hsla = rgb(0x123456).into();
            window
                .painted_quads()
                .iter()
                .filter_map(|quad| quad.background.as_solid())
                .find(|color| color.h == back.h && color.s == back.s)
                .map_or(0., |color| color.a)
        })
    };
    draw(cx);
    let place = cx.debug_bounds("page").unwrap();
    assert_eq!(cover(cx), 1.);
    // A quarter of the way in, most of the page already shows.
    for _ in 0..4 {
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.executor().advance_clock(Duration::from_millis(16));
        draw(cx);
        assert_eq!(cx.debug_bounds("page").unwrap(), place);
    }
    let left = cover(cx);
    assert!(left > 0. && left < 0.25, "{left}");
    settle(cx);
    assert_eq!(cover(cx), 0.);
    // Drawing the same page again shows it at once; another one is covered again.
    view.update(cx, |_, _, cx| cx.notify()).unwrap();
    draw(cx);
    assert_eq!(cover(cx), 0.);
    view.update(cx, |pages, _, cx| {
        pages.0 = 1;
        cx.notify();
    })
    .unwrap();
    draw(cx);
    assert_eq!(cover(cx), 1.);
    settle(cx);
    // Back to a page already seen: it comes out again.
    view.update(cx, |pages, _, cx| {
        pages.0 = 0;
        cx.notify();
    })
    .unwrap();
    draw(cx);
    assert_eq!(cover(cx), 1.);
    assert!(settle(cx) > 3);
    assert_eq!(cover(cx), 0.);
}

/// Two entries of 100 × 40, one of them marked: with a fill or with a border.
struct Marks {
    marked: usize,
    border: bool,
}
impl Render for Marks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().children((0..2).map(|index| {
            let on = self.marked == index;
            let entry = div().id(index).w(px(100.)).h(px(40.)).border_1();
            let color = rgb(0x123456);
            if self.border {
                let edges = Edges::all(px(1.));
                outlined(entry, on, color, edges, cx).border_color(if on {
                    color.into()
                } else {
                    gpui::transparent_black()
                })
            } else {
                chosen(entry, on, color, cx).when(on, |entry| entry.bg(color))
            }
        }))
    }
}

#[gpui::test]
fn the_new_mark_shows_at_once_while_the_old_one_fades(cx: &mut TestAppContext) {
    cx.update(enable);
    for border in [false, true] {
        let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Marks {
            marked: 0,
            border,
        });
        let mut visual = VisualTestContext::from_window(view.into(), cx);
        let cx = &mut visual;
        // How strong the mark of each entry is.
        let marks = |cx: &mut VisualTestContext| {
            cx.update(|window, _| {
                let color: Hsla = rgb(0x123456).into();
                let middle = 40. * window.scale_factor();
                let mut marks = [0.; 2];
                for quad in window.painted_quads().iter() {
                    let painted = if border {
                        Some(quad.border_color)
                    } else {
                        quad.background.as_solid()
                    };
                    if let Some(painted) = painted.filter(|painted| painted.h == color.h) {
                        let index = usize::from(quad.bounds.origin.y.as_f32() >= middle);
                        marks[index] = painted.a.max(marks[index]);
                    }
                }
                marks
            })
        };
        draw(cx);
        assert_eq!(settle(cx), 0);
        assert_eq!(marks(cx), [1., 0.]);
        view.update(cx, |view, _, cx| {
            view.marked = 1;
            cx.notify();
        })
        .unwrap();
        draw(cx);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.executor().advance_clock(Duration::from_millis(16));
        draw(cx);
        let [old, new] = marks(cx);
        assert_eq!(new, 1.);
        assert!(old > 0. && old < 1., "{old}");
        settle(cx);
        assert_eq!(marks(cx), [0., 1.]);
    }
}

struct Rows {
    names: Vec<&'static str>,
    chosen: &'static str,
}
impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.names.iter().enumerate().map(|(index, name)| {
                let view = div().id(("row", index)).w_full().h(px(40.)).border_1();
                card(view, name, *name == self.chosen, 0x010203, cx).child(*name)
            }))
    }
}

#[gpui::test]
fn a_row_fades_when_it_is_left_and_not_when_the_list_changes_under_it(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        cx.set_global(Theme::default_at(temp.path()));
        enable(cx);
    });
    let view = cx.open_window(gpui::size(px(300.), px(300.)), |_, _| Rows {
        names: vec!["a", "b", "c"],
        chosen: "a",
    });
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    // The frames until nothing moves, after `change`.
    let mut frames = |change: fn(&mut Rows)| {
        view.update(cx, |view, _, cx| {
            change(view);
            cx.notify();
        })
        .unwrap();
        draw(cx);
        settle(cx)
    };
    assert_eq!(frames(|_| ()), 0);
    assert!(frames(|view| view.chosen = "b") > 0);
    // Sorted and filtered: the chosen one is somewhere else, and nothing was left.
    assert_eq!(frames(|view| view.names = vec!["b", "c", "a"]), 0);
    assert_eq!(frames(|view| view.names = vec!["b"]), 0);
}

struct Lamp {
    level: Level,
    held: bool,
    seen: Vec<f32>,
}
impl Render for Lamp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let level = self.level.follow(self.held, window, cx);
        self.seen.push(level);
        div()
    }
}

#[gpui::test]
fn a_level_goes_there_and_turns_back_from_where_it_stands(cx: &mut TestAppContext) {
    let view = cx.open_window(gpui::size(px(100.), px(100.)), |_, _| Lamp {
        level: Level::default(),
        held: false,
        seen: vec![],
    });
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    let cx = &mut visual;
    let turn = |cx: &mut VisualTestContext, held: bool| {
        view.update(cx, |lamp, _, cx| {
            lamp.held = held;
            lamp.seen.clear();
            cx.notify();
        })
        .unwrap();
        draw(cx);
    };
    let seen =
        |cx: &mut VisualTestContext| view.update(cx, |lamp, _, _| lamp.seen.clone()).unwrap();
    // Off, it is there at once.
    turn(cx, true);
    assert_eq!(seen(cx).last(), Some(&1.));
    turn(cx, false);
    cx.update(|_, cx| enable(cx));
    turn(cx, true);
    for _ in 0..4 {
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.executor().advance_clock(Duration::from_millis(16));
        draw(cx);
    }
    let halfway = *seen(cx).last().unwrap();
    assert!(halfway > 0.2 && halfway < 0.9, "{halfway}");
    turn(cx, false);
    assert!((seen(cx)[0] - halfway).abs() < 0.3, "{:?}", seen(cx));
    assert!(settle(cx) > 3);
    let way_back = seen(cx);
    assert!(
        way_back.windows(2).all(|pair| pair[1] <= pair[0]),
        "{way_back:?}"
    );
    assert_eq!(way_back.last(), Some(&0.));
}
