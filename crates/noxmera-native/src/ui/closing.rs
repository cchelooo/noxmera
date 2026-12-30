//! Dialogs going out. A view stops drawing its dialog the moment it closes, so what the dialog
//! held is kept a little longer: for as long as the fade takes, the view gets it back while it
//! draws the dialog, and only then. What is left of a dialog takes neither clicks nor keys.
use super::motion::{self, Leaving, Stretch};
use gpui::{
    AnyElement, App, Bounds, ContentMask, Context, Deferred, Element, ElementId, FocusHandle,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};
use std::cell::{Cell, RefCell};

#[cfg(test)]
mod tests;

thread_local! {
    /// How much is left of the dialog being drawn, while it is one that closed.
    static LEFT: Cell<Option<f32>> = const { Cell::new(None) };
    /// What the dialog being drawn has the keyboard under, with animations on.
    static FOCUS: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
}

/// How much is left of the dialog being drawn; `None` while it is open.
pub(super) fn left() -> Option<f32> {
    LEFT.get()
}
/// The dialog being drawn already closed: it must not take the keyboard.
pub fn closing() -> bool {
    left().is_some()
}

/// What a dialog held when it was last drawn.
pub struct Closing<T> {
    last: Option<T>,
    leaving: Option<Leaving>,
    /// Around the dialog, to know whether the keyboard was in it when it closed.
    focus: Option<FocusHandle>,
    /// How open a [`bar`] is.
    open: Stretch,
}
impl<T> Default for Closing<T> {
    fn default() -> Self {
        Self {
            last: None,
            leaving: None,
            focus: None,
            open: Stretch::default(),
        }
    }
}

impl<T> Closing<T> {
    /// What the dialog held, for what is drawn after [`end`]: the rows of a virtual list.
    pub fn last(&self) -> Option<&T> {
        self.last.as_ref()
    }
}

/// Where a view keeps a dialog.
pub struct Slot<V, T> {
    /// Puts another state in the dialog's place and answers the one it had. `None` is closed.
    pub swap: fn(&mut V, Option<T>) -> Option<T>,
    pub closing: fn(&mut V) -> &mut Closing<T>,
}
impl<V, T> Clone for Slot<V, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<V, T> Copy for Slot<V, T> {}
/// The [`Slot`] of an `Option` field and the [`Closing`] beside it.
macro_rules! slot {
    ($($open:ident).+, $($closing:ident).+) => {
        $crate::ui::closing::Slot {
            swap: |view, state| std::mem::replace(&mut view.$($open).+, state),
            closing: |view| &mut view.$($closing).+,
        }
    };
}
pub(crate) use slot;

/// Between [`begin`] and [`end`] the view has its dialog, open or going out.
#[must_use]
pub struct Drawing<V, T> {
    slot: Slot<V, T>,
    gone: bool,
}

pub fn begin<V, T: Clone>(view: &mut V, slot: Slot<V, T>, cx: &App) -> Drawing<V, T> {
    let open = (slot.swap)(view, None);
    let closing = (slot.closing)(view);
    let mut state = open;
    let mut left = None;
    if !motion::on(cx) {
        *closing = Closing::default();
    } else if let Some(state) = &state {
        closing.last = Some(state.clone());
        closing.leaving = None;
    } else if closing.last.is_some() {
        let now = cx.background_executor().now();
        left = closing
            .leaving
            .get_or_insert_with(Leaving::default)
            .left(now);
        state = closing.last.take().filter(|_| left.is_some());
        if left.is_none() {
            closing.leaving = None;
        }
    }
    if state.is_some() && motion::on(cx) {
        let focus = closing.focus.get_or_insert_with(|| cx.focus_handle());
        FOCUS.set(Some(focus.clone()));
    }
    LEFT.set(left);
    (slot.swap)(view, state);
    Drawing {
        slot,
        gone: left.is_some(),
    }
}

pub fn end<V, T>(view: &mut V, drawing: Drawing<V, T>) {
    LEFT.set(None);
    FOCUS.take();
    if drawing.gone {
        let last = (drawing.slot.swap)(view, None);
        (drawing.slot.closing)(view).last = last;
    }
}

/// `dialog` with the state of `slot`, open or going out.
pub fn draw<V, T: Clone, R>(
    view: &mut V,
    slot: Slot<V, T>,
    cx: &mut Context<V>,
    dialog: impl FnOnce(&mut V, &mut Context<V>) -> R,
) -> R {
    let drawing = begin(view, slot, cx);
    let drawn = dialog(view, cx);
    end(view, drawing);
    drawn
}

#[allow(clippy::too_many_arguments)]
/// A notice among the rest of the view, `gap` away from what follows: it makes room for itself
/// as it comes and gives it back as it goes. One that was there from the start just shows.
pub fn bar<V, T: Clone, E: IntoElement>(
    view: &mut V,
    id: &'static str,
    slot: Slot<V, T>,
    gap: f32,
    window: &Window,
    cx: &mut Context<V>,
    notice: impl FnOnce(&mut V, &mut Context<V>) -> Option<E>,
) -> Option<AnyElement> {
    let (left, drawn) = draw(view, slot, cx, |view, cx| {
        (left(), notice(view, cx).map(untouchable))
    });
    let open = &mut (slot.closing)(view).open;
    let Some(drawn) = drawn else {
        *open = Stretch::at(0.);
        return None;
    };
    let level = match left {
        Some(left) => {
            *open = Stretch::at(0.);
            left
        }
        None => open.follow(1., window, cx),
    };
    Some(super::fold::fold(id, level, gap, drawn, cx))
}

/// A dialog's backdrop, with the dialog in it, over the rest of the window.
pub fn deferred(backdrop: impl IntoElement) -> Deferred {
    gpui::deferred(untouchable(backdrop))
}

/// [`deferred`] for the backdrops drawn in their place.
pub fn untouchable(backdrop: impl IntoElement) -> AnyElement {
    let backdrop = backdrop.into_any_element();
    let Some(focus) = FOCUS.with_borrow(Clone::clone) else {
        return backdrop;
    };
    Backdrop {
        content: backdrop,
        focus: Some(focus),
        closing: closing(),
    }
    .into_any_element()
}

/// What is left of something that is gone already, such as a row a search leaves out: it is
/// only seen.
pub fn remains(of: impl IntoElement) -> AnyElement {
    Backdrop {
        content: of.into_any_element(),
        focus: None,
        closing: true,
    }
    .into_any_element()
}

struct Backdrop {
    content: AnyElement,
    focus: Option<FocusHandle>,
    closing: bool,
}
impl Element for Backdrop {
    type RequestLayoutState = ();
    type PrepaintState = ();

    // Without an id: the dialog keeps the state it had while open, such as its scroll.
    fn id(&self) -> Option<ElementId> {
        None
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
        (self.content.request_layout(window, cx), ())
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
        if !self.closing {
            if let Some(focus) = &self.focus {
                window.set_focus_handle(focus, cx);
            }
            self.content.prepaint(window, cx);
            return;
        }
        // The last frame had the dialog open: if the keyboard was in it, it is nowhere now.
        let focus = self.focus.as_ref();
        if focus.is_some_and(|focus| focus.contains_focused(window, cx)) {
            window.blur(cx);
        }
        // The areas that answer the mouse are clipped to nothing; what is painted is not.
        let nothing = ContentMask {
            bounds: Bounds::default(),
        };
        window.with_content_mask(Some(nothing), |window| self.content.prepaint(window, cx));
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
        self.content.paint(window, cx);
        if self.closing {
            window.request_animation_frame();
        }
    }
}
