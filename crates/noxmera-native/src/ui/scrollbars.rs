//! Overlay scrollbars on the existing viewport and scroll handle.
use super::glide::Glide;
use gpui::{
    A11ySubtreeBuilder, AbsoluteLength, App, Bounds, CursorStyle, DefiniteLength, DispatchPhase,
    Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    InteractiveElement, Interactivity, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Overflow, ParentElement, Pixels, Point, ScrollHandle, Stateful,
    StatefulInteractiveElement, StyleRefinement, Styled, UniformList, UniformListScrollHandle,
    Window, fill, point, px, rgb, size,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
}
impl Axis {
    fn at(self, point: Point<Pixels>) -> Pixels {
        match self {
            Self::X => point.x,
            Self::Y => point.y,
        }
    }

    fn move_to(self, handle: &ScrollHandle, position: Pixels) {
        let mut offset = handle.offset();
        match self {
            Self::X => offset.x = -position,
            Self::Y => offset.y = -position,
        }
        handle.set_offset(offset);
    }
}

#[derive(Clone, Copy)]
struct Bar {
    axis: Axis,
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    travel: Pixels,
    max: Pixels,
}

impl Bar {
    fn new(
        axis: Axis,
        viewport: Bounds<Pixels>,
        offset: Pixels,
        max: Pixels,
        corner: bool,
    ) -> Option<Self> {
        let inset = px(2.);
        let width = px(8.);
        let (length, breadth) = match axis {
            Axis::X => (viewport.size.width, viewport.size.height),
            Axis::Y => (viewport.size.height, viewport.size.width),
        };
        let extent = length - inset * 2. - if corner { width } else { px(0.) };
        if max <= px(0.5) || extent <= px(1.) || breadth < width + inset {
            return None;
        }
        let thumb = (extent * (length / (length + max))).clamp(px(22.).min(extent), extent);
        let travel = extent - thumb;
        let shift = travel * ((-offset / max).clamp(0., 1.));
        let (track, thumb) = match axis {
            Axis::X => {
                let origin = point(viewport.left() + inset, viewport.bottom() - width - inset);
                (
                    Bounds::new(origin, size(extent, width)),
                    Bounds::new(origin + point(shift, px(1.)), size(thumb, width - px(2.))),
                )
            }
            Axis::Y => {
                let origin = point(viewport.right() - width - inset, viewport.top() + inset);
                (
                    Bounds::new(origin, size(width, extent)),
                    Bounds::new(origin + point(px(1.), shift), size(width - px(2.), thumb)),
                )
            }
        };
        Some(Self {
            axis,
            track,
            thumb,
            travel,
            max,
        })
    }

    fn position(self, cursor: Point<Pixels>, grip: Pixels) -> Pixels {
        let offset = self.axis.at(cursor) - self.axis.at(self.track.origin) - grip;
        if self.travel > px(0.) {
            self.max * (offset / self.travel).clamp(0., 1.)
        } else {
            px(0.)
        }
    }
}

#[derive(Default)]
struct Memory {
    view: Option<ScrollHandle>,
    uniform: Option<UniformListScrollHandle>,
    drag: Rc<Cell<Option<(Axis, Pixels)>>>,
    glide: Glide,
}

type Attach<E> = fn(E, &mut Memory) -> (E, ScrollHandle);

pub(crate) struct Scrollbars<E> {
    inner: Option<E>,
    attach: Option<Attach<E>>,
    handle: Option<ScrollHandle>,
    drag: Rc<Cell<Option<(Axis, Pixels)>>>,
    glide: Glide,
    x: bool,
    y: bool,
    hide: bool,
    gutter: bool,
}

pub(crate) struct ScrollbarFrame<T> {
    inner: T,
    bars: Vec<(Bar, Hitbox)>,
}

pub(crate) trait ScrollbarExt: Element + Styled {
    type Handle;
    fn with_scrollbars(self) -> Scrollbars<Self>;
    fn with_tracked_scrollbars(self, handle: &Self::Handle) -> Scrollbars<Self>;
}

impl<E: Element + Styled + InteractiveElement> ScrollbarExt for Stateful<E> {
    type Handle = ScrollHandle;

    fn with_scrollbars(self) -> Scrollbars<Self> {
        Scrollbars::new(
            self,
            None,
            Some(|div, memory| {
                let handle = memory.view.get_or_insert_with(ScrollHandle::new);
                (div.track_scroll(handle), handle.clone())
            }),
        )
    }

    fn with_tracked_scrollbars(self, handle: &ScrollHandle) -> Scrollbars<Self> {
        Scrollbars::new(self.track_scroll(handle), Some(handle.clone()), None)
    }
}

impl ScrollbarExt for UniformList {
    type Handle = UniformListScrollHandle;

    fn with_scrollbars(self) -> Scrollbars<Self> {
        Scrollbars::new(
            self,
            None,
            Some(|list, memory| {
                let handle = memory
                    .uniform
                    .get_or_insert_with(UniformListScrollHandle::new);
                let base_handle = handle.0.borrow().base_handle.clone();
                (list.track_scroll(handle), base_handle)
            }),
        )
    }

    fn with_tracked_scrollbars(self, handle: &UniformListScrollHandle) -> Scrollbars<Self> {
        let base_handle = handle.0.borrow().base_handle.clone();
        Scrollbars::new(self.track_scroll(handle), Some(base_handle), None)
    }
}

impl<E: Element + Styled> Scrollbars<E> {
    fn new(inner: E, handle: Option<ScrollHandle>, attach: Option<Attach<E>>) -> Self {
        Self {
            inner: Some(inner),
            attach,
            handle,
            drag: Rc::default(),
            glide: Glide::default(),
            x: false,
            y: false,
            hide: false,
            gutter: false,
        }
    }

    pub(crate) fn hide_scrollbars(mut self, hide: bool) -> Self {
        self.hide = hide;
        self
    }
}

impl<E: Element + Styled> Styled for Scrollbars<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.as_mut().unwrap().style()
    }
}

impl<E: Element + InteractiveElement> InteractiveElement for Scrollbars<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.as_mut().unwrap().interactivity()
    }
}

impl<E: Element + StatefulInteractiveElement> StatefulInteractiveElement for Scrollbars<E> {}

impl<E: Element + ParentElement> ParentElement for Scrollbars<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.inner.as_mut().unwrap().extend(elements);
    }
}

impl<E: Element + Styled> Element for Scrollbars<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = ScrollbarFrame<E::PrepaintState>;

    fn id(&self) -> Option<ElementId> {
        self.inner
            .as_ref()
            .unwrap()
            .id()
            .or(Some("scrollbar-viewport".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.as_ref().unwrap().source_location()
    }

    fn a11y_role(&self) -> Option<gpui::Role> {
        self.inner.as_ref().unwrap().a11y_role()
    }
    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.inner.as_ref().unwrap().write_a11y_info(node);
    }
    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.inner
            .as_mut()
            .unwrap()
            .a11y_synthetic_children(&mut prepaint.inner, builder);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let overflow = &self.inner.as_mut().unwrap().style().overflow;
        self.x = overflow.x == Some(Overflow::Scroll);
        self.y = overflow.y == Some(Overflow::Scroll);
        if (self.x || self.y || self.handle.is_some())
            && let Some(id) = id
        {
            window.with_element_state(id, |state: Option<Memory>, _| {
                let mut state = state.unwrap_or_default();
                self.drag = state.drag.clone();
                self.glide = state.glide.clone();
                if let Some(attach) = self.attach {
                    let (inner, handle) = attach(self.inner.take().unwrap(), &mut state);
                    self.inner = Some(inner);
                    self.handle = Some(handle);
                }
                ((), state)
            });
        }
        // The last frame's range decides: a list that fits keeps its full width (and its
        // edge clickable). Narrowing never makes overflowing content fit, so it cannot flip.
        self.gutter = self.y
            && !self.hide
            && self
                .handle
                .as_ref()
                .is_some_and(|handle| handle.max_offset().y > px(0.5));
        if self.gutter {
            reserve_gutter(self.inner.as_mut().unwrap().style());
        }
        self.inner
            .as_mut()
            .unwrap()
            .request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let inner = self
            .inner
            .as_mut()
            .unwrap()
            .prepaint(id, inspector, bounds, layout, window, cx);
        let mut bars = Vec::new();
        if let Some(handle) = &self.handle {
            let offset = handle.offset();
            let max = handle.max_offset();
            let x = !self.hide && self.x && max.x > px(0.5);
            let y = !self.hide && self.y && max.y > px(0.5);
            if y != self.gutter {
                // The range changed this frame: lay out again so the gutter follows at once.
                // `refresh` does nothing while drawing, which left the content shifted by
                // the gutter until an unrelated redraw (such as moving the mouse).
                window.request_animation_frame();
            }
            for (axis, enabled, corner) in [(Axis::X, x, y), (Axis::Y, y, x)] {
                if enabled
                    && let Some(bar) = Bar::new(axis, bounds, axis.at(offset), axis.at(max), corner)
                {
                    let hit =
                        window.insert_hitbox(bar.track, HitboxBehavior::BlockMouseExceptScroll);
                    bars.push((bar, hit));
                }
            }
            if self
                .drag
                .get()
                .is_some_and(|(axis, _)| !bars.iter().any(|(bar, _)| bar.axis == axis))
            {
                self.drag.set(None);
            }
        }
        ScrollbarFrame { inner, bars }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.as_mut().unwrap().paint(
            id,
            inspector,
            bounds,
            layout,
            &mut prepaint.inner,
            window,
            cx,
        );
        if let Some(handle) = &self.handle {
            self.glide.listen(handle, window, cx);
            let palette = crate::theme::palette(cx);
            for (bar, hit) in &prepaint.bars {
                window.paint_quad(fill(bar.track, rgb(palette.border)));
                window.paint_quad(fill(bar.thumb, rgb(palette.muted)));
                window.set_cursor_style(CursorStyle::PointingHand, hit);
                listen(*bar, hit.clone(), handle.clone(), self.drag.clone(), window);
            }
        }
    }
}

/// Right padding of a vertically scrolling area while it overflows: the bar is 8 px wide
/// and 2 px from the edge, and content ends 2 px before it, the same gap on both sides.
pub(crate) const GUTTER: Pixels = px(12.);

/// Sets the right padding to the gutter while the area overflows, so every list has the
/// same small gap next to the bar; a padding in fractions is left alone.
fn reserve_gutter(style: &mut StyleRefinement) {
    if !matches!(style.padding.right, Some(DefiniteLength::Fraction(_))) {
        style.padding.right = Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(GUTTER)));
    }
}

fn listen(
    bar: Bar,
    hit: Hitbox,
    handle: ScrollHandle,
    drag: Rc<Cell<Option<(Axis, Pixels)>>>,
    window: &mut Window,
) {
    let view = window.current_view();
    let down_handle = handle.clone();
    let down_drag = drag.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture
            || event.button != MouseButton::Left
            || !hit.is_hovered(window)
        {
            return;
        }
        let grip = if bar.thumb.contains(&event.position) {
            bar.axis.at(event.position) - bar.axis.at(bar.thumb.origin)
        } else {
            bar.axis.at(bar.thumb.size.into()) / 2.
        };
        down_drag.set(Some((bar.axis, grip)));
        bar.axis
            .move_to(&down_handle, bar.position(event.position, grip));
        cx.notify(view);
        cx.stop_propagation();
    });
    let move_drag = drag.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        if let Some((axis, grip)) = move_drag.get()
            && axis == bar.axis
        {
            if event.pressed_button == Some(MouseButton::Left) {
                axis.move_to(&handle, bar.position(event.position, grip));
                cx.stop_propagation();
            } else {
                move_drag.set(None);
            }
            cx.notify(view);
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture
            && event.button == MouseButton::Left
            && drag.get().is_some_and(|(axis, _)| axis == bar.axis)
        {
            drag.set(None);
            cx.notify(view);
            cx.stop_propagation();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, div, prelude::*, rems};

    #[test]
    fn thumb_tracks_scroll_range_and_reserves_space_for_both_axes() {
        let viewport = Bounds::new(point(px(10.), px(20.)), size(px(180.), px(250.)));
        assert!(Bar::new(Axis::Y, viewport, px(0.), px(0.), false).is_none());
        let bar = Bar::new(Axis::Y, viewport, px(-250.), px(500.), true).unwrap();
        assert!(bar.thumb.bottom() < bar.track.bottom());
        assert_eq!(
            bar.position(
                point(bar.track.origin.x, bar.track.bottom() + px(20.)),
                px(0.)
            ),
            px(500.)
        );
        let horizontal = Bar::new(Axis::X, viewport, px(-100.), px(100.), true).unwrap();
        assert_eq!(horizontal.thumb.right(), horizontal.track.right());
        assert!(!horizontal.track.intersects(&bar.track));
    }

    #[test]
    fn overflowing_areas_end_the_same_small_gap_before_the_bar() {
        for style in [
            StyleRefinement::default(),
            StyleRefinement::default().pr(px(6.)),
            StyleRefinement::default().pr(rems(1.5)),
        ] {
            let mut style = style;
            reserve_gutter(&mut style);
            assert_eq!(style.padding.right, Some(px(12.).into()));
        }
        let mut fraction = StyleRefinement::default().pr(gpui::relative(0.1));
        reserve_gutter(&mut fraction);
        assert_eq!(fraction.padding.right, Some(gpui::relative(0.1)));
        assert!(
            Bar::new(
                Axis::Y,
                Bounds::new(point(px(0.), px(0.)), size(px(100.), px(100.))),
                px(0.),
                px(50.),
                false
            )
            .is_some_and(|bar| bar.track.left() >= px(100.) - GUTTER)
        );
    }

    struct VirtualRows {
        scroll: UniformListScrollHandle,
        clicks: Rc<Cell<usize>>,
    }
    impl Render for VirtualRows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            gpui::uniform_list("scrollbar-test-list", 25, move |range, _, _| {
                range
                    .map(|index| {
                        let clicks = clicks.clone();
                        div()
                            .id(("scrollbar-test-row", index))
                            .h(px(32.))
                            .w_full()
                            .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                            .child(format!("Row {index}"))
                    })
                    .collect::<Vec<_>>()
            })
            .size_full()
            .with_tracked_scrollbars(&self.scroll)
        }
    }

    #[gpui::test]
    fn dragging_a_virtual_list_scrollbar_preserves_the_handle_without_selecting_a_row(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(crate::theme::Theme::default_at(root.path())));
        let scroll = UniformListScrollHandle::new();
        let clicks = Rc::new(Cell::new(0));
        let window = cx.open_window(size(px(260.), px(180.)), |_, _| VirtualRows {
            scroll: scroll.clone(),
            clicks: clicks.clone(),
        });
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let handle = scroll.0.borrow().base_handle.clone();
        let bar = Bar::new(
            Axis::Y,
            handle.bounds(),
            handle.offset().y,
            handle.max_offset().y,
            false,
        )
        .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_mouse_down(bar.thumb.center(), MouseButton::Left, Default::default());
        let end = point(bar.track.center().x, bar.track.bottom() + px(16.));
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        assert_eq!(handle.offset().y, -handle.max_offset().y);
        assert_eq!(clicks.get(), 0);
    }

    struct Options {
        rows: usize,
        clicks: usize,
        first_top: Rc<Cell<Pixels>>,
        first_right: Rc<Cell<Pixels>>,
    }
    impl Render for Options {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("scrollbar-test-options")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .children((0..self.rows).map(|row| {
                    let first_top = self.first_top.clone();
                    let first_right = self.first_right.clone();
                    div()
                        .id(row)
                        .h(px(48.))
                        .w_full()
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, _| this.clicks += 1))
                        .child(
                            gpui::canvas(
                                move |bounds, _, _| {
                                    if row == 0 {
                                        first_top.set(bounds.top());
                                        first_right.set(bounds.right());
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .size_full(),
                        )
                }))
                .with_scrollbars()
        }
    }

    #[gpui::test]
    fn form_scroll_position_survives_a_redraw_and_a_fitting_form_remains_clickable(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(crate::theme::Theme::default_at(root.path())));
        let first_top = Rc::new(Cell::new(px(0.)));
        let first_right = Rc::new(Cell::new(px(0.)));
        let window = cx.open_window(size(px(260.), px(180.)), |_, _| Options {
            rows: 10,
            clicks: 0,
            first_top: first_top.clone(),
            first_right: first_right.clone(),
        });
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_click(point(px(254.), px(169.)), Default::default());
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(first_top.get() < px(-200.));
        assert_eq!(first_right.get(), px(260.) - GUTTER);
        assert_eq!(window.read_with(cx, |this, _| this.clicks).unwrap(), 0);

        window
            .update(cx, |this, _, cx| {
                this.rows = 1;
                cx.notify();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(first_top.get(), px(0.));
        assert_eq!(first_right.get(), px(260.));
        visual.simulate_click(point(px(254.), px(16.)), Default::default());
        assert_eq!(window.read_with(cx, |this, _| this.clicks).unwrap(), 1);
    }

    #[gpui::test]
    fn content_that_starts_overflowing_gets_its_gutter_without_another_event(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(crate::theme::Theme::default_at(root.path())));
        let first_right = Rc::new(Cell::new(px(0.)));
        let window = cx.open_window(size(px(260.), px(180.)), |_, _| Options {
            rows: 1,
            clicks: 0,
            first_top: Rc::default(),
            first_right: first_right.clone(),
        });
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(first_right.get(), px(260.));
        // New content (another tab, the other mod) that overflows: this frame still uses
        // the old range, so it must ask for the next one instead of waiting for input.
        window.update(cx, |this, _, _| this.rows = 10).unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(first_right.get(), px(260.));
        let scheduled = cx
            .update_window(window.into(), |_, window, cx| {
                window.simulate_next_frame(cx)
            })
            .unwrap();
        assert!(scheduled > 0, "the gutter change must request a frame");
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(first_right.get(), px(260.) - GUTTER);
    }
}
