//! Boxes that open and close: they grow to the height of what they hold and shrink back, as
//! Sonora's do, with what is below following. Nothing goes past its place.
use super::motion;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Style, Styled, Window, div,
    px, relative, size,
};

#[cfg(test)]
mod tests;

/// `content` open by `level` (0–1): the top of it, clipped, that much lit. `gap` is the one its
/// parent leaves beside it, which opens with it. Fully open it is laid out as `content` alone;
/// draw it then too, for its height to be known when it closes.
pub fn fold(
    id: impl Into<ElementId>,
    level: f32,
    gap: f32,
    content: impl IntoElement,
    cx: &App,
) -> AnyElement {
    if !motion::on(cx) {
        return content.into_any_element();
    }
    let content = if level < 1. {
        let part = div().w_full().opacity(level).child(content);
        part.into_any_element()
    } else {
        content.into_any_element()
    };
    Fold {
        id: id.into(),
        content,
        level,
        gap,
    }
    .into_any_element()
}

struct Fold {
    id: ElementId,
    content: AnyElement,
    level: f32,
    gap: f32,
}
impl Fold {
    /// The height of what it holds, as it was last drawn.
    fn height(id: Option<&GlobalElementId>, drawn: Option<Pixels>, window: &mut Window) -> Pixels {
        let Some(id) = id else {
            return px(0.);
        };
        window.with_element_state(id, |height: Option<Pixels>, _| {
            let height = drawn.or(height).unwrap_or_default();
            (height, height)
        })
    }
}
impl Element for Fold {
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
        if self.level >= 1. {
            return (self.content.request_layout(window, cx), ());
        }
        let mut style = Style {
            flex_shrink: 0.,
            ..Style::default()
        };
        style.size.width = relative(1.).into();
        style.size.height = (Self::height(id, None, window) * self.level).into();
        style.margin.bottom = px(-self.gap * (1. - self.level)).into();
        (window.request_layout(style, None, cx), ())
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.level >= 1. {
            Self::height(id, Some(bounds.size.height), window);
            self.content.prepaint(window, cx);
            return;
        }
        let room = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::MinContent,
        );
        let height = self.content.layout_as_root(room, window, cx).height;
        Self::height(id, Some(height), window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.content.prepaint_at(bounds.origin, window, cx);
        });
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.level >= 1. {
            self.content.paint(window, cx);
            return;
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.content.paint(window, cx);
        });
    }
}
