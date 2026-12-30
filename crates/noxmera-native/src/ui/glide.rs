//! The mouse wheel gliding instead of jumping. GPUI (or the page, as in Skins) moves the
//! scroll by a whole notch at once; [`Glide`] puts it back where it was and carries it there
//! over the next frames, always covering the same share of what is left. More notches move
//! the target further, so a quick spin is one movement.
//!
//! Touchpads already send every pixel and are left alone. Whatever else moves the scroll
//! meanwhile (the bar, the keyboard, a new list) wins and ends the glide.
use gpui::{
    App, DispatchPhase, Element, ElementId, EntityId, GlobalElementId, InspectorElementId,
    LayoutId, ListState, Pixels, Point, ScrollEvent, ScrollHandle, Style, Window, point, px,
};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

/// The share of the distance left that is covered 180 times per second: a notch is almost
/// there in 0.1 s and rests in under 0.3 s, whatever the screen's rate.
const SHARE: f32 = 0.12;
const RATE: f32 = 180.;
/// The longest step in one frame, so a late frame does not jump.
const LONGEST_STEP: Duration = Duration::from_millis(64);

/// A scroll position that can glide.
pub trait Scrolled: Clone + 'static {
    fn offset(&self) -> Point<Pixels>;
    fn set_offset(&self, offset: Point<Pixels>);
    fn max_offset(&self) -> Point<Pixels>;
}
impl Scrolled for ScrollHandle {
    fn offset(&self) -> Point<Pixels> {
        ScrollHandle::offset(self)
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        ScrollHandle::set_offset(self, offset);
    }
    fn max_offset(&self) -> Point<Pixels> {
        ScrollHandle::max_offset(self)
    }
}
impl Scrolled for ListState {
    fn offset(&self) -> Point<Pixels> {
        self.scroll_px_offset_for_scrollbar()
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        self.set_offset_from_scrollbar(offset);
    }
    fn max_offset(&self) -> Point<Pixels> {
        self.max_offset_for_scrollbar()
    }
}

#[derive(Default)]
struct Drift {
    /// Where the glide is, with its fraction of a pixel, and where it goes.
    shown: Point<Pixels>,
    target: Point<Pixels>,
    /// What the glide last wrote. Finding anything else there means someone moved it.
    placed: Point<Pixels>,
    gliding: bool,
    last: Option<Instant>,
    /// A frame is on its way.
    waiting: bool,
    /// A wheel event is being handled.
    hearing: bool,
}

/// The glide of one scroll area. It lives as long as the area does.
#[derive(Clone, Default)]
pub struct Glide(Rc<RefCell<Drift>>);

impl Glide {
    /// Follows the wheel over `scroll`. Call it while painting; without animations the
    /// wheel stays as GPUI has it.
    pub fn listen<S: Scrolled>(&self, scroll: &S, window: &mut Window, cx: &App) {
        if !super::motion::on(cx) {
            return;
        }
        let (glide, scroll, view) = (self.clone(), scroll.clone(), window.current_view());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture
                || event.delta.precise()
                || std::mem::replace(&mut glide.0.borrow_mut().hearing, true)
            {
                return;
            }
            // Once everyone has handled the event, the difference is what the wheel moved.
            let (glide, scroll, before) = (glide.clone(), scroll.clone(), scroll.offset());
            window.defer(cx, move |window, cx| {
                glide.0.borrow_mut().hearing = false;
                glide.moved(&scroll, before, view, window, cx);
            });
        });
    }

    fn moved<S: Scrolled>(
        &self,
        scroll: &S,
        before: Point<Pixels>,
        view: EntityId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let step = scroll.offset() - before;
        if step == Point::default() {
            return;
        }
        let mut drift = self.0.borrow_mut();
        if !drift.gliding || !near(before, drift.placed) {
            drift.shown = before;
            drift.target = before;
            drift.last = None;
        }
        drift.target = within(drift.target + step, scroll);
        drift.placed = before;
        drift.gliding = drift.target != drift.shown;
        scroll.set_offset(before);
        if drift.gliding && !std::mem::replace(&mut drift.waiting, true) {
            drop(drift);
            self.next_frame(scroll, view, window);
        }
        cx.notify(view);
    }

    fn next_frame<S: Scrolled>(&self, scroll: &S, view: EntityId, window: &mut Window) {
        let (glide, scroll) = (self.clone(), scroll.clone());
        window.on_next_frame(move |window, cx| glide.step(&scroll, view, window, cx));
    }

    fn step<S: Scrolled>(&self, scroll: &S, view: EntityId, window: &mut Window, cx: &mut App) {
        let mut drift = self.0.borrow_mut();
        drift.waiting = false;
        if !drift.gliding {
            return;
        }
        if !near(scroll.offset(), drift.placed) {
            drift.gliding = false;
            return;
        }
        let now = cx.background_executor().now();
        let elapsed = drift
            .last
            .replace(now)
            .map_or(Duration::from_secs_f32(1. / RATE), |last| {
                now.saturating_duration_since(last).min(LONGEST_STEP)
            });
        // The content may have changed size on the way.
        drift.target = within(drift.target, scroll);
        let left = drift.target - drift.shown;
        let share = 1. - (1. - SHARE).powf(elapsed.as_secs_f32() * RATE);
        drift.shown += point(left.x * share, left.y * share);
        // Less than half a pixel away it already looks like it is there.
        let left = drift.target - drift.shown;
        let rest = px(0.5 / window.scale_factor());
        drift.gliding = left.x.abs() >= rest || left.y.abs() >= rest;
        let place = if drift.gliding {
            drift
                .shown
                .map(|at| window.pixel_snap(at))
                // Rounding must not pass the end of the content.
                .max(&-scroll.max_offset())
        } else {
            drift.target
        };
        if place != drift.placed {
            drift.placed = place;
            scroll.set_offset(place);
            cx.notify(view);
        }
        if drift.gliding {
            drift.waiting = true;
            drop(drift);
            self.next_frame(scroll, view, window);
        }
    }
}

fn near(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs() < px(1.) && (a.y - b.y).abs() < px(1.)
}
fn within(at: Point<Pixels>, scroll: &impl Scrolled) -> Point<Pixels> {
    let max = scroll.max_offset();
    point(
        at.x.clamp(-max.x.max(px(0.)), px(0.)),
        at.y.clamp(-max.y.max(px(0.)), px(0.)),
    )
}

/// Makes the wheel glide in an area without the shared scrollbars: an element without size
/// to put next to it (or last inside it).
pub fn over<S: Scrolled>(id: impl Into<ElementId>, scroll: &S) -> impl gpui::IntoElement {
    Listener {
        id: id.into(),
        scroll: scroll.clone(),
    }
}
struct Listener<S> {
    id: ElementId,
    scroll: S,
}
impl<S: Scrolled> Element for Listener<S> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: gpui::Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: gpui::Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: gpui::Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let glide = window.with_element_state(id, |glide: Option<Glide>, _| {
            let glide = glide.unwrap_or_default();
            (glide.clone(), glide)
        });
        glide.listen(&self.scroll, window, cx);
    }
}
