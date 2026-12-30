use super::*;
use crate::{theme::Theme, ui::scrollbars::ScrollbarExt};
use gpui::{
    Context, Render, TestAppContext, UniformListScrollHandle, VisualTestContext, div, prelude::*,
    uniform_list,
};

struct Lists {
    rows: UniformListScrollHandle,
    page: ScrollHandle,
    cards: ListState,
}
impl Render for Lists {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row = |_| div().h(px(50.)).w_full();
        div()
            .size_full()
            .child(
                div().h(px(200.)).child(
                    uniform_list("rows", 40, move |range, _, _| {
                        range.map(row).collect::<Vec<_>>()
                    })
                    .h_full()
                    .with_tracked_scrollbars(&self.rows),
                ),
            )
            .child(
                div()
                    .id("page")
                    .h(px(200.))
                    .overflow_y_scroll()
                    .with_tracked_scrollbars(&self.page)
                    .child(div().h(px(2000.))),
            )
            .child(
                div().h(px(200.)).child(over("cards", &self.cards)).child(
                    gpui::list(self.cards.clone(), move |_, _, _| row(0).into_any_element())
                        .size_full(),
                ),
            )
    }
}

fn open(cx: &mut TestAppContext) -> (Lists, VisualTestContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|cx| cx.set_global(Theme::default_at(temp.path())));
    let lists = || Lists {
        rows: UniformListScrollHandle::new(),
        page: ScrollHandle::new(),
        cards: ListState::new(40, gpui::ListAlignment::Top, px(4000.)),
    };
    let kept = lists();
    let shown = Lists {
        rows: kept.rows.clone(),
        page: kept.page.clone(),
        cards: kept.cards.clone(),
    };
    let view = cx.open_window(gpui::size(px(300.), px(600.)), |_, _| shown);
    let mut visual = VisualTestContext::from_window(view.into(), cx);
    draw(&mut visual);
    // The scrollbars lay out once more the first time they show.
    settle(&mut visual, &kept.page);
    (kept, visual)
}
fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}
fn wheel(cx: &mut VisualTestContext, y: f32, delta: gpui::ScrollDelta) {
    cx.simulate_event(ScrollEvent {
        position: point(px(50.), px(y)),
        delta,
        ..Default::default()
    });
    draw(cx);
}
fn notch(lines: f32) -> gpui::ScrollDelta {
    gpui::ScrollDelta::Lines(point(0., lines))
}
/// Draws frames until nothing asks for another; the offsets seen on the way.
fn settle(cx: &mut VisualTestContext, scroll: &impl Scrolled) -> Vec<Pixels> {
    let mut seen = vec![scroll.offset().y];
    for _ in 0..200 {
        cx.executor().advance_clock(Duration::from_millis(7));
        if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
            return seen;
        }
        draw(cx);
        seen.push(scroll.offset().y);
    }
    panic!("the glide never rests");
}

fn glides_to_the_same_place<S: Scrolled>(
    cx: &mut TestAppContext,
    y: f32,
    pick: impl Fn(&Lists) -> S,
) {
    // Without animations: where the wheel has always gone.
    let (lists, mut plain) = open(cx);
    wheel(&mut plain, y, notch(-3.));
    let jumped = pick(&lists).offset().y;
    assert!(jumped < px(-20.));
    assert_eq!(settle(&mut plain, &pick(&lists)).len(), 1);

    cx.update(crate::ui::motion::enable);
    let (lists, mut visual) = open(cx);
    let (cx, scroll) = (&mut visual, pick(&lists));
    wheel(cx, y, notch(-3.));
    let seen = settle(cx, &scroll);
    assert_eq!(seen[0], px(0.), "nothing jumps");
    assert!(seen.windows(2).all(|pair| pair[1] <= pair[0]), "{seen:?}");
    assert!((8..60).contains(&seen.len()), "{} frames", seen.len());
    assert!((scroll.offset().y - jumped).abs() < px(0.01));

    // Two quick notches are one longer movement.
    wheel(cx, y, notch(-3.));
    cx.executor().advance_clock(Duration::from_millis(7));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    draw(cx);
    wheel(cx, y, notch(-3.));
    settle(cx, &scroll);
    assert!((scroll.offset().y - jumped * 3.).abs() < px(0.01));

    // It ends with the content, and then the wheel asks for nothing more.
    wheel(cx, y, notch(-900.));
    settle(cx, &scroll);
    assert!((scroll.offset().y + scroll.max_offset().y).abs() < px(0.01));
    wheel(cx, y, notch(-3.));
    assert_eq!(settle(cx, &scroll).len(), 1);
}

#[gpui::test]
fn the_wheel_glides_over_rows(cx: &mut TestAppContext) {
    glides_to_the_same_place(cx, 100., |lists| lists.rows.0.borrow().base_handle.clone());
}
#[gpui::test]
fn the_wheel_glides_over_a_page(cx: &mut TestAppContext) {
    glides_to_the_same_place(cx, 300., |lists| lists.page.clone());
}
#[gpui::test]
fn the_wheel_glides_over_the_cards(cx: &mut TestAppContext) {
    glides_to_the_same_place(cx, 500., |lists| lists.cards.clone());
}

#[gpui::test]
fn a_touchpad_lands_at_once_and_other_movements_win(cx: &mut TestAppContext) {
    cx.update(crate::ui::motion::enable);
    let (lists, mut visual) = open(cx);
    let cx = &mut visual;
    let pixels = |y| gpui::ScrollDelta::Pixels(point(px(0.), px(y)));
    wheel(cx, 300., pixels(-40.));
    assert_eq!(lists.page.offset().y, px(-40.));
    assert_eq!(settle(cx, &lists.page).len(), 1);

    // The bar, the keyboard or a touchpad move it during a glide: it stays there.
    wheel(cx, 300., notch(-3.));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    lists.page.set_offset(point(px(0.), px(-700.)));
    settle(cx, &lists.page);
    assert_eq!(lists.page.offset().y, px(-700.));
}
