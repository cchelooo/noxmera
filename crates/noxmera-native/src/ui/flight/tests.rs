use super::*;
use gpui::{point, px, size};

fn place(x: f32, y: f32, width: f32, height: f32) -> Place {
    let frame = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
    Place {
        frame,
        shown: frame,
    }
}

#[test]
fn a_picture_grows_from_its_thumbnail_without_passing_its_place() {
    let wide = size(DevicePixels(1920), DevicePixels(1080));
    let (thumbnail, viewer) = (place(20., 400., 160., 90.), place(0., 0., 640., 360.));
    let start = Instant::now();
    let mut flight = Flight::from(Some(thumbnail));
    assert_eq!(flight.step(viewer, wide, start), thumbnail);
    let (mut last, mut frames) = (thumbnail, 0);
    while flight.flying() {
        frames += 1;
        let now = start + Duration::from_millis(16 * frames);
        let at = flight.step(viewer, wide, now);
        assert!(at.frame.size.width >= last.frame.size.width);
        assert!(at.frame.top() <= last.frame.top() && at.frame.top() >= px(0.));
        let ratio = at.frame.size.width / at.frame.size.height;
        assert!((ratio - 16. / 9.).abs() < 0.01, "{ratio}");
        if frames == 13 {
            assert!(at.frame.size.width > px(560.), "{at:?} after 0.2 s");
        }
        // It lands softly: the last frame moves less than a pixel.
        assert!(flight.flying() || viewer.frame.right() - last.frame.right() < px(1.));
        last = at;
        assert!(frames < 60);
    }
    assert_eq!(last, viewer);
    assert_eq!(flight.drawn(), Some(viewer));
}

#[test]
fn a_flight_turned_around_starts_where_the_picture_was() {
    let square = size(DevicePixels(100), DevicePixels(100));
    let (thumbnail, viewer) = (place(0., 300., 160., 90.), place(0., 0., 600., 300.));
    let start = Instant::now();
    let mut opening = Flight::from(Some(thumbnail));
    opening.step(viewer, square, start);
    let halfway = opening.step(viewer, square, start + Duration::from_millis(30));
    let mut closing = Flight::from(opening.drawn());
    assert_eq!(closing.step(thumbnail, square, start), halfway);
    // Without a place to come from it is there at once.
    let mut still = Flight::from(None);
    assert_eq!(still.step(viewer, square, start).frame.size.width, px(300.));
    assert!(!still.flying());
}
