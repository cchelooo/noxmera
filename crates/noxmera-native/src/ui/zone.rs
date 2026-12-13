//! Keyboard zones: Tab jumps from one zone to the next and the arrows move
//! between the controls inside one (buttons, checkboxes, selects, text fields
//! and the lists that keep their own cursor). Shift+Tab lands on the first
//! control of the zone before.
//!
//! The controls stay ordinary tab stops: a zone only decides where Tab goes
//! next. A list or grid that handles its own arrows stops them; at its edge it
//! lets them through, and the zone moves on to the next control.
use gpui::{
    App, Bounds, FocusHandle, InteractiveElement, KeyDownEvent, ParentElement, Pixels,
    ScrollHandle, Styled, Window, actions, canvas,
};
use std::{cell::Cell, rc::Rc};

actions!(zone, [ZoneStart, SkipForward, Reveal]);

thread_local! {
    /// Where the control that answered [`Reveal`] was last drawn.
    static REVEALED: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// A control that tells a [`scrolling`] zone where it is, so the zone can
/// bring it into view when the keyboard reaches it (GPUI keeps no such
/// record). Buttons, checkboxes, selects and text fields use it.
pub fn revealable<E: ParentElement + InteractiveElement>(element: E) -> E {
    let drawn = Rc::new(Cell::new(None));
    let record = drawn.clone();
    element
        .child(
            canvas(
                move |bounds, _, _| record.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_action(move |_: &Reveal, _, _| REVEALED.set(drawn.get()))
}

/// Enough for the longest form; a guard against looping forever.
const MOST_STOPS: usize = 512;

/// `element` as one zone, tracked by `handle` (made with `cx.focus_handle()`,
/// not a tab stop itself). Every arrow moves one control.
pub fn zone<E: InteractiveElement>(element: E, handle: &FocusHandle) -> E {
    grid(element, handle, 1)
}

/// Like [`zone`] for controls laid out `columns` to a row: ↑↓ move a whole
/// row, or to the last control when the row below is shorter.
pub fn grid<E: InteractiveElement>(element: E, handle: &FocusHandle, columns: usize) -> E {
    arrows(element, handle, columns, None, None)
}

/// Like [`zone`] for a `uniform_list`, which only draws the rows on screen: at
/// the edge the arrows scroll one row and carry on.
pub fn list<E: InteractiveElement>(
    element: E,
    handle: &FocusHandle,
    scroll: &gpui::UniformListScrollHandle,
) -> E {
    arrows(element, handle, 1, Some(scroll.clone()), None)
}

/// Like [`zone`] for a scrolled panel (`scroll` tracks it): the control the
/// keyboard reaches is scrolled into view.
pub fn scrolling<E: InteractiveElement>(
    element: E,
    handle: &FocusHandle,
    scroll: &ScrollHandle,
) -> E {
    let (landed, zone) = (scroll.clone(), handle.clone());
    arrows(element, handle, 1, None, Some(scroll.clone())).on_action(
        move |_: &SkipForward, window, cx| {
            reveal(&landed, &zone, window, cx);
            cx.propagate();
        },
    )
}

/// Whether the focus is on the zone's first (or last) control.
fn at_end(zone: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) -> bool {
    let Some(start) = window.focused(cx) else {
        return false;
    };
    advance(forward, window, cx);
    let end = !zone.contains_focused(window, cx) || window.focused(cx).as_ref() == Some(&start);
    window.focus(&start, cx);
    end
}

/// Scrolls `scroll` so the focused control shows, with a small margin; the
/// first and last controls take it to the top and bottom, titles included.
fn reveal(scroll: &ScrollHandle, zone: &FocusHandle, window: &mut Window, cx: &mut App) {
    let Some(focused) = window.focused(cx) else {
        return;
    };
    let ends = [false, true].map(|forward| at_end(zone, forward, window, cx));
    if ends[0] != ends[1] {
        let mut offset = scroll.offset();
        offset.y = if ends[0] {
            gpui::px(0.)
        } else {
            -scroll.max_offset().y
        };
        scroll.set_offset(offset);
        window.refresh();
        return;
    }
    REVEALED.set(None);
    focused.dispatch_action(&Reveal, window, cx);
    let Some(control) = REVEALED.take() else {
        return;
    };
    let view = scroll.bounds();
    let margin = gpui::px(24.);
    let mut offset = scroll.offset();
    let y = if control.top() - margin < view.top() || control.size.height > view.size.height {
        offset.y + (view.top() - (control.top() - margin))
    } else if control.bottom() + margin > view.bottom() {
        offset.y - (control.bottom() + margin - view.bottom())
    } else {
        return;
    };
    offset.y = y.clamp(-scroll.max_offset().y, gpui::px(0.));
    scroll.set_offset(offset);
    window.refresh();
}

fn arrows<E: InteractiveElement>(
    element: E,
    handle: &FocusHandle,
    columns: usize,
    scroll: Option<gpui::UniformListScrollHandle>,
    panel: Option<ScrollHandle>,
) -> E {
    let shown = panel.clone();
    let (next, previous, start, keys) = (
        handle.clone(),
        handle.clone(),
        handle.clone(),
        handle.clone(),
    );
    element
        .track_focus(handle)
        .on_action(move |_: &crate::FocusNext, window, cx| leave(&next, true, window, cx))
        .on_action(move |_: &crate::FocusPrevious, window, cx| leave(&previous, false, window, cx))
        .on_action(move |_: &ZoneStart, window, cx| {
            first(&start, window, cx);
            if let Some(panel) = &shown {
                reveal(panel, &start, window, cx);
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let Some((forward, vertical)) = arrow(event, window) else {
                return;
            };
            let count = if vertical { columns.max(1) } else { 1 };
            if !step(&keys, forward, count, window, cx)
                && let Some(scroll) = &scroll
            {
                scroll_on(keys.clone(), scroll.clone(), forward, MOST_SCROLLS, window);
            }
            if let Some(panel) = &panel {
                reveal(panel, &keys, window, cx);
            }
            cx.stop_propagation();
        })
}

/// Rows a step may scroll past (titles without controls) before giving up.
const MOST_SCROLLS: usize = 4;

/// One row further in the list, then the step again once it is drawn.
fn scroll_on(
    zone: FocusHandle,
    scroll: gpui::UniformListScrollHandle,
    forward: bool,
    tries: usize,
    window: &mut Window,
) {
    let moved = {
        let state = scroll.0.borrow();
        let Some(row) = state.last_item_size.map(|size| size.item.height) else {
            return;
        };
        let handle = &state.base_handle;
        let mut offset = handle.offset();
        let lowest = -handle.max_offset().y;
        let y = if forward {
            offset.y - row
        } else {
            offset.y + row
        };
        let y = y.clamp(lowest, gpui::px(0.));
        let moved = y != offset.y;
        offset.y = y;
        handle.set_offset(offset);
        moved
    };
    if !moved || tries == 0 {
        return;
    }
    window.refresh();
    // These callbacks run before their frame is drawn: the second one sees the
    // frame with the new row.
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            if !step(&zone, forward, 1, window, cx) {
                scroll_on(zone, scroll, forward, tries - 1, window);
            }
        });
    });
}

/// Which way an unmodified arrow moves (forward, vertical); `None` for other
/// keys and for ←→ in a text field, which move its cursor.
fn arrow(event: &KeyDownEvent, window: &Window) -> Option<(bool, bool)> {
    let modifiers = &event.keystroke.modifiers;
    if modifiers.control || modifiers.alt || modifiers.shift || modifiers.platform {
        return None;
    }
    let in_text = || {
        window
            .context_stack()
            .iter()
            .any(|context| context.contains("TextInput"))
    };
    match event.keystroke.key.as_str() {
        "down" => Some((true, true)),
        "up" => Some((false, true)),
        "right" if !in_text() => Some((true, false)),
        "left" if !in_text() => Some((false, false)),
        _ => None,
    }
}

fn advance(forward: bool, window: &mut Window, cx: &mut App) {
    if forward {
        window.focus_next(cx);
    } else {
        window.focus_prev(cx);
    }
}

/// `count` controls on, stopping at the last one inside the zone.
fn step(
    zone: &FocusHandle,
    forward: bool,
    count: usize,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(start) = window.focused(cx) else {
        return false;
    };
    let mut last = start.clone();
    for _ in 0..count {
        advance(forward, window, cx);
        match window.focused(cx) {
            Some(focused) if zone.contains_focused(window, cx) && focused != last => last = focused,
            _ => break,
        }
    }
    let moved = last != start;
    window.focus(&last, cx);
    moved
}

/// Out of the zone: forward to the first control after it, backward to the
/// first control of the zone before.
fn leave(zone: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    let start = window.focused(cx);
    for _ in 0..MOST_STOPS {
        advance(forward, window, cx);
        // Back where it started: the whole window is this zone.
        if !zone.contains_focused(window, cx) || window.focused(cx) == start {
            break;
        }
    }
    if !zone.contains_focused(window, cx) {
        landed(forward, window, cx);
    }
}

/// Shift+Tab outside every zone (a window's own handler): the previous stop,
/// or the first control of its zone when it lands in one.
pub fn focus_previous(window: &mut Window, cx: &mut App) {
    window.focus_prev(cx);
    landed(false, window, cx);
}

/// Tab outside every zone (a window's own handler): the next stop, unless it
/// lands in a [`skipped`] region.
pub fn focus_next(window: &mut Window, cx: &mut App) {
    window.focus_next(cx);
    landed(true, window, cx);
}

/// Where Tab or Shift+Tab put the focus decides the rest, once drawn: the
/// start of a zone going back, or past a skipped region either way.
fn landed(forward: bool, window: &mut Window, cx: &mut App) {
    if forward {
        window.dispatch_action(Box::new(SkipForward), cx);
    } else {
        window.dispatch_action(Box::new(ZoneStart), cx);
    }
}

/// Esc inside `element` (a tab's content) goes back to `strip` instead of
/// closing the window.
pub fn back_to<E: InteractiveElement>(element: E, strip: &FocusHandle) -> E {
    let strip = strip.clone();
    element.on_key_down(move |event: &KeyDownEvent, window, cx| {
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            strip.focus(window, cx);
            cx.stop_propagation();
        }
    })
}

/// A region Tab and Shift+Tab pass over (its controls stay for the mouse), such
/// as the catalog's project page.
pub fn skipped<E: InteractiveElement>(element: E, handle: &FocusHandle) -> E {
    let (next, previous) = (handle.clone(), handle.clone());
    element
        .track_focus(handle)
        .on_action(move |_: &SkipForward, window, cx| leave(&next, true, window, cx))
        .on_action(move |_: &ZoneStart, window, cx| leave(&previous, false, window, cx))
}

/// The first control of the zone that holds the focus.
fn first(zone: &FocusHandle, window: &mut Window, cx: &mut App) {
    let start = window.focused(cx);
    for _ in 0..MOST_STOPS {
        window.focus_prev(cx);
        if window.focused(cx) == start {
            return;
        }
        if !zone.contains_focused(window, cx) {
            window.focus_next(cx);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Context, Entity, FocusHandle, Render, TestAppContext, VisualTestContext, div, prelude::*,
    };

    struct Form {
        zones: [FocusHandle; 3],
        input: Entity<crate::ui::input::TextInput>,
        clicks: Vec<&'static str>,
    }
    impl Form {
        fn button(&self, id: &'static str, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
            crate::ui::button::button(
                id,
                id,
                false,
                move |this: &mut Self, _, _| this.clicks.push(id),
                cx,
            )
        }
    }
    impl Render for Form {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .on_action(|_: &crate::FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &crate::FocusPrevious, window, cx| focus_previous(window, cx))
                .child(zone(
                    div()
                        .child(self.button("a1", cx))
                        .child(self.button("a2", cx)),
                    &self.zones[0],
                ))
                .child(zone(
                    div()
                        .child(self.button("b1", cx))
                        .child(self.input.clone())
                        .child(crate::ui::button::button(
                            "off",
                            "off",
                            true,
                            |_: &mut Self, _, _| {},
                            cx,
                        ))
                        .child(self.button("b2", cx)),
                    &self.zones[1],
                ))
                // A lone control outside every zone.
                .child(self.button("c", cx))
                .child(zone(div().child(self.button("d1", cx)), &self.zones[2]))
        }
    }

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn tab_jumps_between_zones_and_arrows_move_inside(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(temp.path()));
            crate::ui::typography::init(cx);
            crate::ui::input::init(cx);
        });
        cx.update(|cx| {
            cx.bind_keys([
                gpui::KeyBinding::new("tab", crate::FocusNext, None),
                gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
            ])
        });
        let (view, cx) = cx.add_window_view(|_, cx| Form {
            zones: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            input: cx.new(|cx| crate::ui::input::TextInput::new("", 64, cx)),
            clicks: Vec::new(),
        });
        cx.update(|window, _| window.activate_window());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        let enter = |cx: &mut VisualTestContext, expect: &'static str| {
            press(cx, "enter");
            let last = view.read_with(cx, |form, _| form.clicks.last().copied());
            assert_eq!(last, Some(expect));
        };
        // Nothing has the focus yet: the first stop, as the window does it.
        cx.update(|window, cx| window.focus_next(cx));
        enter(cx, "a1");
        press(cx, "right");
        enter(cx, "a2");
        // Past the end of the zone nothing moves.
        press(cx, "down");
        enter(cx, "a2");
        press(cx, "tab");
        enter(cx, "b1");
        // Into the text field: ←→ move its cursor, ↓ leaves it, the disabled
        // button is skipped.
        press(cx, "down");
        cx.simulate_input("ab");
        press(cx, "left");
        cx.simulate_input("X");
        let text = view.read_with(cx, |form, cx| form.input.read(cx).value().to_owned());
        assert_eq!(text, "aXb");
        press(cx, "down");
        enter(cx, "b2");
        // A text field still lets Tab out of the zone, to the lone control.
        press(cx, "up");
        press(cx, "tab");
        enter(cx, "c");
        press(cx, "tab");
        enter(cx, "d1");
        // Back: the lone control, then the first control of the zone before.
        press(cx, "shift-tab");
        enter(cx, "c");
        press(cx, "shift-tab");
        enter(cx, "b1");
        press(cx, "shift-tab");
        enter(cx, "a1");
    }

    struct Grid {
        zones: [FocusHandle; 2],
        clicks: Vec<&'static str>,
    }
    const CELLS: [&str; 5] = ["g1", "g2", "g3", "g4", "g5"];
    impl Render for Grid {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let button = |id: &'static str, cx: &mut Context<Self>| {
                crate::ui::button::button(
                    id,
                    id,
                    false,
                    move |this: &mut Self, _, _| this.clicks.push(id),
                    cx,
                )
            };
            div()
                .on_action(|_: &crate::FocusNext, window, cx| focus_next(window, cx))
                .on_action(|_: &crate::FocusPrevious, window, cx| focus_previous(window, cx))
                .child(grid(
                    div().children(CELLS.map(|id| button(id, cx))),
                    &self.zones[0],
                    3,
                ))
                .child(skipped(div().child(button("page", cx)), &self.zones[1]))
                .child(button("after", cx))
        }
    }

    #[gpui::test]
    fn grids_move_by_rows_and_skipped_regions_are_passed_over(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(temp.path()));
            crate::ui::typography::init(cx);
            cx.bind_keys([
                gpui::KeyBinding::new("tab", crate::FocusNext, None),
                gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
            ]);
        });
        let (view, cx) = cx.add_window_view(|_, cx| Grid {
            zones: [cx.focus_handle(), cx.focus_handle()],
            clicks: Vec::new(),
        });
        cx.update(|window, _| window.activate_window());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.focus_next(cx));
        let enter = |cx: &mut VisualTestContext, expect: &'static str| {
            press(cx, "enter");
            let last = view.read_with(cx, |grid, _| grid.clicks.last().copied());
            assert_eq!(last, Some(expect));
        };
        enter(cx, "g1");
        // g1 g2 g3 / g4 g5: ↓ a row, ↓ again stops at the last one.
        press(cx, "down");
        enter(cx, "g4");
        press(cx, "right");
        press(cx, "up");
        enter(cx, "g2");
        press(cx, "right");
        press(cx, "down");
        enter(cx, "g5");
        // Tab passes over the project page to the next control, and back.
        press(cx, "tab");
        enter(cx, "after");
        press(cx, "shift-tab");
        enter(cx, "g1");
    }
}
