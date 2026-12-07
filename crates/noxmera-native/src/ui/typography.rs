//! Bundled fonts, registered once for every native window (no runtime download).
use std::borrow::Cow;

pub const BODY: &str = "Nunito";
pub const DISPLAY: &str = "Press Start 2P";

// Named text sizes in logical px. Prefer gpui's text_xs/sm/lg; use these where a
// fixed size is needed so the same role always gets the same size.
/// Window body and form fields (Nunito).
pub const BODY_SIZE: f32 = 14.;
/// Compact buttons, selectors and dense lists (Nunito).
pub const COMPACT_SIZE: f32 = 13.;
/// Small badges on images (Nunito).
pub const BADGE_SIZE: f32 = 10.;
/// Brand and screen titles (Press Start 2P).
pub const DISPLAY_TITLE: f32 = 16.;
/// Account name and section headings (Press Start 2P).
pub const DISPLAY_LABEL: f32 = 10.;
/// Instance and pack names on cards (Press Start 2P).
pub const DISPLAY_CARD: f32 = 9.;
/// The smallest pixel-font caption, under the account head (Press Start 2P).
pub const DISPLAY_TINY: f32 = 8.;

pub fn init(cx: &gpui::App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!(
                "../../../../static/fonts/press-start-2p/PressStart2P-Regular.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../../../../static/fonts/nunito/Nunito-Regular.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../../../../static/fonts/nunito/Nunito-Bold.ttf"
            )),
        ])
        .expect("Bundled interface fonts must be valid");
}
