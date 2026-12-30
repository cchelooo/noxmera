//! The small movements of the interface: a highlight that comes on at once and fades out,
//! a press that shows, pages that come out of their background and menus and dialogs that fade
//! in where they stand, as in Sonora. Nothing slides or bounces, and only what is appearing or
//! leaving is ever see-through.
//! The wheel's glide is in `ui::glide` and the travelling picture in `ui::flight`. Settings → Advanced → Animations turns them
//! off; until [`init`] runs (tests) they are off too, and nothing here adds an element.
//!
//! Nothing asks for frames at rest: only while something moves.
use gpui::{
    AnyElement, App, BorderStyle, Bounds, DispatchPhase, Edges, Element, ElementId, Global,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Pixels, Rgba,
    StatefulInteractiveElement, Style, Styled, Window, fill, prelude::*, px, quad,
};
use noxmera_core::launcher_settings::Animations;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

/// How long a highlight takes to go out.
const FADE: Duration = Duration::from_millis(120);
/// How long a press takes to go back to the highlight.
const RELEASE: Duration = Duration::from_millis(160);
/// How much of the text color a pressed surface takes over its highlight.
const PRESS: f32 = 0.1;
/// The longest step in one frame: opening something heavy delays its first frames, and the
/// movement should still be seen instead of jumping to its end.
const LONGEST_STEP: Duration = Duration::from_millis(32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Motion {
    on: bool,
    /// The processor draws the windows, so every extra frame is expensive.
    software: bool,
}
impl Global for Motion {}

/// Whether the interface moves right now.
pub fn on(cx: &App) -> bool {
    cx.try_global::<Motion>().is_some_and(|motion| motion.on)
}

#[cfg(test)]
pub fn enable(cx: &mut App) {
    cx.set_global(Motion {
        on: true,
        software: false,
    });
}

#[cfg(test)]
pub fn disable(cx: &mut App) {
    cx.set_global(Motion::default());
}

/// Starts the animations as the settings say.
pub fn init(cx: &mut App) {
    cx.set_global(Motion::default());
    cx.on_window_closed(|cx, window| {
        super::list_menu::forget(window, cx);
    })
    .detach();
    refresh(cx);
}

/// Reads the settings and the system's preference again (at startup and on Apply).
pub fn refresh(cx: &mut App) {
    let choice = cx
        .try_global::<crate::settings::Preferences>()
        .map(|preferences| preferences.0.animations)
        .unwrap_or_default();
    apply(choice, crate::platform::animations_disabled(), cx);
}

/// Learns from the first window whether the processor draws.
pub fn drawn_by(window: &Window, cx: &mut App) {
    let software = window
        .gpu_specs()
        .is_some_and(|specs| specs.is_software_emulated);
    if let Some(motion) = cx.try_global::<Motion>().copied()
        && motion.software != software
    {
        cx.set_global(Motion { software, ..motion });
        refresh(cx);
    }
}

fn apply(choice: Animations, system_still: bool, cx: &mut App) {
    let Some(motion) = cx.try_global::<Motion>().copied() else {
        return;
    };
    let on = moves(choice, system_still, motion.software);
    log::info!(
        "Animations: {on} (choice={choice:?}, system off={system_still}, processor draws={})",
        motion.software
    );
    // Loading bars and moving images belong to GPUI. They follow the system's preference,
    // not "Off": a bar that stands still looks like a launcher that hangs.
    cx.set_reduce_motion(system_still && choice != Animations::On);
    if motion.on != on {
        cx.set_global(Motion { on, ..motion });
        cx.refresh_windows();
    }
}

fn moves(choice: Animations, system_still: bool, software: bool) -> bool {
    match choice {
        Animations::On => true,
        Animations::Off => false,
        Animations::Auto => !system_still && !software,
    }
}

/// `from` with `amount` (0–1) of `to` in it, opaque.
pub fn mix(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    Rgba {
        r: blend(from.r, to.r),
        g: blend(from.g, to.g),
        b: blend(from.b, to.b),
        a: 1.,
    }
}

/// How a surface answers the mouse: `hover` under the pointer, a little of the text color
/// on top of it while pressed. The press always shows; the way back moves only with
/// animations on. Call it before adding the element's children: the fade is painted over
/// its background and under them.
pub fn lit<E>(element: E, hover: Rgba, cx: &App) -> E
where
    E: Styled + ParentElement + StatefulInteractiveElement + IntoElement,
{
    let text = gpui::rgb(crate::theme::palette(cx).text);
    let pressed = mix(hover, text, PRESS);
    element
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .when(on(cx), |element| {
            element.child(Glow {
                id: "glow".into(),
                source: Source::Pointer {
                    pressed: pressed.into(),
                },
                color: hover.into(),
            })
        })
}

/// The mark of the chosen entry fading out once another one is chosen. The element paints
/// the mark itself while it is `chosen`. Like [`lit`], call it before adding children.
pub fn chosen<E>(element: E, chosen: bool, color: Rgba, cx: &App) -> E
where
    E: Styled + ParentElement + IntoElement,
{
    element.when(on(cx), |element| {
        element.child(Glow {
            id: "chosen".into(),
            source: Source::Chosen {
                chosen,
                fill: true,
                ring: None,
            },
            color: color.into(),
        })
    })
}

/// A row of a list on its surface `rest`, marked while it is `chosen`: the mark comes on at once
/// and fades out when it goes. `key` is what the row shows: by its place, filtering a list would
/// look like a change. Like [`lit`], call it before adding children.
pub fn row<E>(element: E, key: &str, chosen: bool, rest: u32, cx: &App) -> E
where
    E: Styled + ParentElement + IntoElement,
{
    let p = crate::theme::palette(cx);
    let mark = Source::Chosen {
        chosen,
        fill: true,
        ring: None,
    };
    picked(element, key, mark, p.selection, cx).bg(gpui::rgb(if chosen {
        p.selection
    } else {
        rest
    }))
}

/// [`row`] for a card, whose border is marked too.
pub fn card<E>(element: E, key: &str, chosen: bool, rest: u32, cx: &App) -> E
where
    E: Styled + ParentElement + IntoElement,
{
    let p = crate::theme::palette(cx);
    let ring = (Edges::all(px(1.)), gpui::rgb(p.focus), gpui::rgb(p.border));
    let mark = Source::Chosen {
        chosen,
        fill: true,
        ring: Some(ring),
    };
    picked(element, key, mark, p.selection, cx)
        .bg(gpui::rgb(if chosen { p.selection } else { rest }))
        .border_color(ring_color(chosen, ring.1, ring.2, cx))
}

/// The line under a row that is the only mark it has.
pub fn underlined<E>(element: E, key: &str, chosen: bool, cx: &App) -> E
where
    E: Styled + ParentElement + IntoElement,
{
    let p = crate::theme::palette(cx);
    let line = Edges {
        bottom: px(1.),
        ..Edges::default()
    };
    let ring = (line, gpui::rgb(p.focus), gpui::rgb(p.border));
    let mark = Source::Chosen {
        chosen,
        fill: false,
        ring: Some(ring),
    };
    picked(element, key, mark, p.focus, cx).border_color(ring_color(chosen, ring.1, ring.2, cx))
}

/// The border an element paints itself. With animations on, the resting one is painted with the
/// mark that goes: the element's own is drawn over it.
fn ring_color(chosen: bool, mark: Rgba, rest: Rgba, cx: &App) -> Hsla {
    match (chosen, on(cx)) {
        (true, _) => mark.into(),
        (false, false) => rest.into(),
        (false, true) => gpui::transparent_black(),
    }
}

fn picked<E: ParentElement>(element: E, key: &str, source: Source, color: u32, cx: &App) -> E {
    if !on(cx) {
        return element;
    }
    element.child(Glow {
        id: format!("picked {key}").into(),
        source,
        color: gpui::rgb(color).into(),
    })
}

/// [`chosen`] for a mark that is the element's border, `edges` thick. While not `chosen`, the
/// element's own border is transparent: it is painted over the mark that goes.
pub fn outlined<E>(element: E, chosen: bool, color: Rgba, edges: Edges<Pixels>, cx: &App) -> E
where
    E: Styled + ParentElement + IntoElement,
{
    element.when(on(cx), |element| {
        element.child(Glow {
            id: "chosen".into(),
            source: Source::Chosen {
                chosen,
                fill: false,
                ring: Some((edges, color, gpui::rgba(0))),
            },
            color: color.into(),
        })
    })
}

enum Source {
    Pointer {
        pressed: Hsla,
    },
    Chosen {
        chosen: bool,
        /// The mark fills the element.
        fill: bool,
        /// The mark is a border: how thick, its color and the color of the border left behind.
        ring: Option<(Edges<Pixels>, Rgba, Rgba)>,
    },
}

/// Paints what is left of a highlight over its parent's background.
struct Glow {
    id: ElementId,
    source: Source,
    color: Hsla,
}

#[derive(Default)]
struct GlowState {
    lit: bool,
    pressed: bool,
    /// What fades, how long it takes and how long it has been at it.
    fade: Option<Fade>,
}
struct Fade {
    color: Hsla,
    span: Duration,
    clock: Clock,
    /// A press going back to the highlight, which goes on under the pointer.
    release: bool,
}

/// Time since something started, counted by frames of at most [`LONGEST_STEP`].
#[derive(Default)]
pub(super) struct Clock {
    passed: Duration,
    last: Option<Instant>,
}
impl Clock {
    /// Advances to `now` and answers how far through `span` it is, 0–1.
    pub(super) fn advance(&mut self, now: Instant, span: Duration) -> f32 {
        (self.passed(now).as_secs_f32() / span.as_secs_f32()).min(1.)
    }
    /// Advances to `now` and answers the time counted so far.
    pub(super) fn passed(&mut self, now: Instant) -> Duration {
        if let Some(last) = self.last {
            self.passed += now.saturating_duration_since(last).min(LONGEST_STEP);
        }
        self.last = Some(now);
        self.passed
    }
}

pub(super) fn ease_out(progress: f32) -> f32 {
    1. - (1. - progress).powi(3)
}

impl Element for Glow {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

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
        // Out of the flow: it takes no room and no gap among its siblings.
        let mut style = Style {
            position: gpui::Position::Absolute,
            ..Style::default()
        };
        style.inset = gpui::Edges::all(px(0.).into());
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Option<Hitbox> {
        matches!(self.source, Source::Pointer { .. })
            .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let now = cx.background_executor().now();
        let state = window.with_element_state(id, |state: Option<Rc<RefCell<GlowState>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let lit = match (&self.source, hitbox.as_ref()) {
            (Source::Chosen { chosen, .. }, _) => *chosen,
            (_, hitbox) => hitbox.is_some_and(|hitbox| hitbox.is_hovered(window)),
        };
        let fading = state.borrow_mut().step(lit, self.color, now);
        let filled = !matches!(self.source, Source::Chosen { fill: false, .. });
        if let Some((color, left)) = fading {
            if filled {
                window.paint_quad(fill(bounds, color.opacity(left)));
            }
            window.request_animation_frame();
        }
        if let Source::Chosen {
            chosen: false,
            ring: Some((edges, mark, rest)),
            ..
        } = self.source
        {
            let left = fading.map_or(0., |(_, left)| left);
            let color = match rest.a > 0. {
                true => mix(rest, mark, left).into(),
                false => Hsla::from(mark).opacity(left),
            };
            if color.a > 0. {
                window.paint_quad(quad(
                    bounds.extend(edges),
                    px(0.),
                    gpui::transparent_black(),
                    edges,
                    color,
                    BorderStyle::Solid,
                ));
            }
        }
        if let (Source::Pointer { pressed }, Some(hitbox)) = (&self.source, hitbox.take()) {
            let (pressed, view) = (*pressed, window.current_view());
            let down = state.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                {
                    let mut state = down.borrow_mut();
                    state.pressed = true;
                    state.fade = None;
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let mut state = state.borrow_mut();
                    if std::mem::take(&mut state.pressed) {
                        state.fade = Some(Fade {
                            color: pressed,
                            span: RELEASE,
                            clock: Clock::default(),
                            release: true,
                        });
                        cx.notify(view);
                    }
                }
            });
        }
    }
}
impl GlowState {
    /// What to paint this frame: a color and how much of it is left. `None` at rest.
    fn step(&mut self, lit: bool, color: Hsla, now: Instant) -> Option<(Hsla, f32)> {
        if self.pressed {
            // The element paints the press itself.
            self.lit = lit;
            return None;
        }
        if lit {
            // A highlight comes on at once.
            self.lit = true;
            if self.fade.as_ref().is_some_and(|fade| !fade.release) {
                self.fade = None;
            }
        } else if std::mem::take(&mut self.lit) && self.fade.is_none() {
            self.fade = Some(Fade {
                color,
                span: FADE,
                clock: Clock::default(),
                release: false,
            });
        }
        let fade = self.fade.as_mut()?;
        let progress = fade.clock.advance(now, fade.span);
        if progress >= 1. {
            self.fade = None;
            return None;
        }
        Some((fade.color, 1. - ease_out(progress)))
    }
}

/// How long a page takes to come out of its background. Nearly all of it shows in the first
/// quarter, so it is noticed more than seen.
const REVEAL: Duration = Duration::from_millis(250);

/// A page, section or tab appearing each time it is switched to: when it first shows and when
/// `id` changes. Nothing moves and nothing is see-through: `background`, the solid color behind
/// the content, covers it and clears away.
pub fn page(
    id: impl Into<ElementId>,
    background: Rgba,
    child: impl IntoElement,
    cx: &App,
) -> AnyElement {
    if !on(cx) {
        return child.into_any_element();
    }
    Reveal {
        id: id.into(),
        background: background.into(),
        child: child.into_any_element(),
    }
    .into_any_element()
}

/// A dialog fading in over its window.
pub fn dialog(panel: impl Styled + IntoElement + 'static, cx: &App) -> AnyElement {
    appear("dialog-opening", panel, cx)
}

/// How long a surface takes to appear and to go. It appears more evenly than a page: small and
/// dark over dark, the quick start of [`cover`] was over before anyone saw it (Sonora adds a
/// blur and a zoom, which are not possible here).
const APPEAR: Duration = Duration::from_millis(240);
const LEAVE: Duration = Duration::from_millis(140);

/// How much of a surface shows, 0–1, shared between the one that opens and what is left of it
/// when it closes halfway.
pub type Shown = Rc<std::cell::Cell<f32>>;

/// A surface over the window (menu, dropdown, dialog) fading in whole where it stands, and
/// again when `id` changes.
pub fn appear<E>(id: impl Into<ElementId>, surface: E, cx: &App) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    appear_noting(id, surface, Shown::default(), cx)
}

/// [`appear`], noting in `shown` how much of it shows.
pub fn appear_noting<E>(id: impl Into<ElementId>, surface: E, shown: Shown, cx: &App) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if !on(cx) {
        return surface.into_any_element();
    }
    Appear {
        id: id.into(),
        surface: Some(surface),
        ready: None,
        left: super::closing::left().unwrap_or(1.),
        shown,
        drawn: None,
    }
    .into_any_element()
}

/// A line that tells something, fading in when it comes and when it says something else.
pub fn notice<E>(text: &str, line: E, cx: &App) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if !on(cx) {
        return line.into_any_element();
    }
    Appear {
        id: format!("notice {text}").into(),
        surface: Some(line),
        ready: None,
        left: 1.,
        shown: Shown::default(),
        drawn: None,
    }
    .into_any_element()
}

/// Something that may have to be waited for, a picture above all: it fades in if it was not
/// `ready` when it was first drawn. One that was there already just shows.
pub fn arrive<E>(id: impl Into<ElementId>, ready: bool, surface: E, cx: &App) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if !on(cx) {
        return surface.into_any_element();
    }
    Appear {
        id: id.into(),
        surface: Some(surface),
        ready: Some(ready),
        left: 1.,
        shown: Shown::default(),
        drawn: None,
    }
    .into_any_element()
}

struct Appear<E> {
    id: ElementId,
    surface: Option<E>,
    /// Whether what it waited for is here; `None` if it waits for nothing.
    ready: Option<bool>,
    /// Less than 1 once it closed ([`super::closing`]).
    left: f32,
    shown: Shown,
    drawn: Option<AnyElement>,
}
impl<E: Styled + IntoElement + 'static> Element for Appear<E> {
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
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let now = cx.background_executor().now();
        let progress = id.map_or(1., |id| {
            window.with_element_state(id, |clock: Option<Option<Clock>>, _| {
                // Without a clock there is nothing to see arriving.
                let mut clock = match (self.ready, clock) {
                    (Some(false), _) => Some(Clock::default()),
                    (Some(true), None) => None,
                    (_, clock) => clock.unwrap_or_else(|| Some(Clock::default())),
                };
                let progress = match (&mut clock, self.ready) {
                    (Some(clock), None | Some(true)) => clock.advance(now, APPEAR),
                    _ => 1.,
                };
                (progress, clock)
            })
        });
        let shown = ease_out_even(progress);
        self.shown.set(shown);
        let mut surface = self.surface.take().expect("laid out once");
        if progress < 1. || self.left < 1. {
            surface = surface.opacity(shown * self.left);
            window.request_animation_frame();
        }
        let drawn = self.drawn.insert(surface.into_any_element());
        (drawn.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(drawn) = &mut self.drawn {
            drawn.prepaint(window, cx);
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(drawn) = &mut self.drawn {
            drawn.paint(window, cx);
        }
    }
}

/// A surface that closed, going out.
pub struct Leaving {
    /// How much of it showed when it closed.
    from: f32,
    clock: Clock,
}
impl Default for Leaving {
    fn default() -> Self {
        Self {
            from: 1.,
            clock: Clock::default(),
        }
    }
}
impl Leaving {
    pub fn from(shown: &Shown) -> Self {
        Self {
            from: shown.get(),
            clock: Clock::default(),
        }
    }
    /// How much of it shows at `now`; `None` once it is gone.
    pub fn left(&mut self, now: Instant) -> Option<f32> {
        let left = self.from * (1. - ease_out_even(self.clock.advance(now, LEAVE)));
        // The last hundredth cannot be told apart.
        Some(left).filter(|left| *left > 0.01)
    }
}

fn ease_out_even(progress: f32) -> f32 {
    1. - (1. - progress).powi(2)
}

/// A level that goes to 1 while something holds and back to 0 after, from wherever it stands.
#[derive(Default)]
pub struct Level {
    on: bool,
    from: f32,
    clock: Clock,
}
impl Level {
    /// How long it takes each way, as long as Sonora's fields and switches.
    const SPAN: Duration = Duration::from_millis(110);

    /// Already there.
    pub fn at(on: bool) -> Self {
        Self {
            on,
            from: f32::from(u8::from(on)),
            clock: Clock::default(),
        }
    }

    /// The level now. Asks for the next frame while it moves; at once with animations off.
    pub fn follow(&mut self, held: bool, window: &Window, cx: &App) -> f32 {
        let to = f32::from(u8::from(held));
        let now = cx.background_executor().now();
        let at = |level: &mut Self| {
            let progress = level.clock.advance(now, Self::SPAN);
            let eased = progress * progress * (3. - 2. * progress);
            let to = f32::from(u8::from(level.on));
            (level.from + (to - level.from) * eased, progress)
        };
        if !on(cx) {
            (self.on, self.from) = (held, to);
            return to;
        }
        if self.on != held {
            self.from = at(self).0;
            self.on = held;
            self.clock = Clock::default();
        } else if self.from == to {
            return to;
        }
        let (level, progress) = at(self);
        if progress >= 1. {
            self.from = to;
            return to;
        }
        window.request_animation_frame();
        level
    }
}

/// A length or a share on its way to where it should be, without going past it. The first one
/// it is given is already there.
#[derive(Default)]
pub struct Stretch {
    /// Where it left from and where it goes.
    way: Option<(f32, f32)>,
    clock: Clock,
}
impl Stretch {
    /// As long as a list takes to close a gap (`ui::sift`).
    const SPAN: Duration = Duration::from_millis(220);

    pub fn at(value: f32) -> Self {
        Self {
            way: Some((value, value)),
            clock: Clock::default(),
        }
    }
    /// Where it is now. Asks for the next frame while it moves; at once with animations off.
    pub fn follow(&mut self, goal: f32, window: &Window, cx: &App) -> f32 {
        if !on(cx) {
            *self = Self::at(goal);
            return goal;
        }
        let now = cx.background_executor().now();
        let (mut from, to) = self.way.unwrap_or((goal, goal));
        if to != goal {
            from = self.stand(from, to, now);
            self.clock = Clock::default();
        }
        self.way = Some((from, goal));
        if from == goal {
            return goal;
        }
        let stands = self.stand(from, goal, now);
        if stands == goal {
            self.way = Some((goal, goal));
        } else {
            window.request_animation_frame();
        }
        stands
    }
    fn stand(&mut self, from: f32, to: f32, now: Instant) -> f32 {
        if from == to {
            return to;
        }
        let progress = self.clock.advance(now, Self::SPAN);
        if progress >= 1. {
            return to;
        }
        from + (to - from) * ease_out(progress)
    }
}

/// How much of the cover is left, 1–0.
fn cover(progress: f32) -> f32 {
    2_f32.powf(-10. * progress)
}

struct Reveal {
    id: ElementId,
    background: Hsla,
    child: AnyElement,
}
impl Element for Reveal {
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
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let now = cx.background_executor().now();
        let left = id.map_or(0., |id| {
            window.with_element_state(id, |clock: Option<Clock>, _| {
                let mut clock = clock.unwrap_or_default();
                (cover(clock.advance(now, REVEAL)), clock)
            })
        });
        if left > 0.01 {
            // A border around the content stays put.
            let inside = bounds.dilate(px(-1.));
            window.paint_quad(fill(inside, self.background.opacity(left)));
            window.request_animation_frame();
        }
    }
}
