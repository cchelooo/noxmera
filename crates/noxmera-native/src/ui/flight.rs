//! A picture that travels between two places: from its thumbnail to the open viewer and back.
//! It slides and grows on a spring that does not swing past its end, and is always solid.
//! With animations off nothing starts a flight, and the picture is simply in its place.
use super::motion::Clock;
use gpui::{App, Bounds, ContentMask, DevicePixels, ObjectFit, Pixels, RenderImage, Size, Window};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

/// When what is left of the way is less than a pixel.
const SPAN: Duration = Duration::from_millis(500);
/// How fast the spring pulls: nine tenths of the way take about 0.2 s.
const PULL: f32 = std::f32::consts::TAU / 0.32;

/// The box a picture is fitted into, and the part of it that its surroundings let through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub frame: Bounds<Pixels>,
    pub shown: Bounds<Pixels>,
}
impl Place {
    fn fitted(self, size: Size<DevicePixels>) -> Self {
        Self {
            frame: ObjectFit::Contain.get_bounds(self.frame, size),
            ..self
        }
    }
    fn towards(self, to: Self, amount: f32) -> Self {
        let blend = |a: Bounds<Pixels>, b: Bounds<Pixels>| {
            let mix = |a: Pixels, b: Pixels| a + (b - a) * amount;
            Bounds::from_corners(
                gpui::point(mix(a.left(), b.left()), mix(a.top(), b.top())),
                gpui::point(mix(a.right(), b.right()), mix(a.bottom(), b.bottom())),
            )
        };
        Self {
            frame: blend(self.frame, to.frame),
            shown: blend(self.shown, to.shown),
        }
    }
}

/// How much of the way is done after `seconds`.
fn travelled(seconds: f32) -> f32 {
    1. - (1. + PULL * seconds) * (-PULL * seconds).exp()
}

/// Where a picture comes from, until it lands, and where it was last drawn.
#[derive(Default)]
pub struct Flight {
    from: Option<Place>,
    clock: Clock,
    drawn: Option<Place>,
}
impl Flight {
    /// Starts at `from` the next time it is drawn; without it, the picture is in its place.
    pub fn from(from: Option<Place>) -> Self {
        Self {
            from,
            ..Self::default()
        }
    }
    pub fn flying(&self) -> bool {
        self.from.is_some()
    }
    /// Where the picture was last drawn, for the flight that takes it away.
    pub fn drawn(&self) -> Option<Place> {
        self.drawn
    }
    /// Where to draw a picture of `size` that is going to `to`. The target may move meanwhile.
    fn step(&mut self, to: Place, size: Size<DevicePixels>, now: Instant) -> Place {
        let to = to.fitted(size);
        let mut at = to;
        if let Some(from) = self.from {
            let progress = self.clock.advance(now, SPAN);
            if progress < 1. {
                at = from
                    .fitted(size)
                    .towards(to, travelled(progress * SPAN.as_secs_f32()));
            } else {
                self.from = None;
            }
        }
        self.drawn = Some(at);
        at
    }
    /// Draws the picture on its way to `to` and asks for the next frame until it lands.
    pub fn paint(&mut self, to: Place, picture: &Picture, window: &mut Window, cx: &App) {
        let now = cx.background_executor().now();
        let at = self.step(to, picture.any().size(0), now);
        let mask = ContentMask { bounds: at.shown };
        window.with_content_mask(Some(mask), |window| {
            let width = f32::from(at.frame.size.width) * window.scale_factor();
            let image = picture.at_width(width).clone();
            if let Err(error) =
                window.paint_image(at.frame, at.frame, Default::default(), image, 0, false)
            {
                log::warn!("Could not draw a picture: {error}");
            }
        });
        if self.flying() {
            window.request_animation_frame();
        }
    }
}

/// The same picture at one or two sizes.
#[derive(Clone)]
pub enum Picture {
    One(Arc<RenderImage>),
    Both {
        small: Arc<RenderImage>,
        large: Arc<RenderImage>,
    },
}
impl Picture {
    pub fn of(small: Option<Arc<RenderImage>>, large: Option<Arc<RenderImage>>) -> Option<Self> {
        match (small, large) {
            (Some(small), Some(large)) => Some(Self::Both { small, large }),
            (small, large) => large.or(small).map(Self::One),
        }
    }
    fn any(&self) -> &Arc<RenderImage> {
        match self {
            Self::One(image) => image,
            Self::Both { large, .. } => large,
        }
    }
    /// The small one while it is not stretched: a large one shrunk that far looks jagged.
    fn at_width(&self, pixels: f32) -> &Arc<RenderImage> {
        match self {
            Self::Both { small, .. } if pixels <= i32::from(small.size(0).width) as f32 => small,
            _ => self.any(),
        }
    }
}
