//! Bundled fonts, registered once for every native window (no runtime download),
//! and the installed ones chosen in Settings → Appearance instead of them.
use gpui::{App, Pixels, SharedString, Styled, px};
use noxmera_core::launcher_settings::InterfaceFonts;
use std::{borrow::Cow, cell::Cell};

/// Default text font. Draw with [`body`], which follows the user's choice.
pub const BODY: &str = "Nunito";
/// Default font of titles, card names and the name "Noxmera": draw them with [`title`].
pub const DISPLAY: &str = "Press Start 2P";

/// The fonts in use; absent while both are the bundled ones.
struct Fonts {
    body: SharedString,
    display: SharedString,
    titles_size: u16,
}
impl gpui::Global for Fonts {}
thread_local! {
    /// Text size chosen in Settings (percent). Windows are drawn on one thread,
    /// so every size can follow it without passing the app around.
    static TEXT_SIZE: Cell<u16> = const { Cell::new(100) };
}

/// Applies the fonts and sizes chosen in Settings. A font that is no longer installed gives
/// way to the bundled font; the choice is kept in case it comes back.
pub fn apply(chosen: &InterfaceFonts, cx: &mut App) {
    // Listing the installed fonts takes a moment: only when one was chosen.
    let installed = if chosen.text.is_none() && chosen.titles.is_none() {
        vec![]
    } else {
        cx.text_system().all_font_names()
    };
    TEXT_SIZE.set(chosen.text_size);
    cx.set_global(Fonts {
        body: resolve(&chosen.text, BODY, &installed),
        display: resolve(&chosen.titles, DISPLAY, &installed),
        titles_size: chosen.titles_size,
    });
}
fn resolve(chosen: &Option<String>, bundled: &'static str, installed: &[String]) -> SharedString {
    match chosen {
        Some(name) if installed.contains(name) => name.clone().into(),
        _ => bundled.into(),
    }
}
/// Font of the interface text.
pub fn body(cx: &App) -> SharedString {
    cx.try_global::<Fonts>()
        .map_or(BODY.into(), |fonts| fonts.body.clone())
}
/// Font and size of the text, to measure again when they change.
pub fn text_style(cx: &App) -> (SharedString, u16) {
    (body(cx), TEXT_SIZE.get())
}
/// `size` px of text (or of its line) at the chosen size.
pub fn text(size: f32) -> Pixels {
    px(size * f32::from(TEXT_SIZE.get()) / 100.)
}
/// Notes, help and metadata. These replace gpui's `text_xs`, `text_sm`…, which
/// ignore the chosen size.
pub fn xs() -> Pixels {
    text(12.)
}
/// Row labels.
pub fn sm() -> Pixels {
    text(14.)
}
/// Card and section titles.
pub fn lg() -> Pixels {
    text(18.)
}
pub fn xl() -> Pixels {
    text(20.)
}
pub fn xxl() -> Pixels {
    text(24.)
}
/// A fixed width or height that holds text: more with larger text, never less.
pub fn grow(size: f32) -> f32 {
    size * f32::from(TEXT_SIZE.get().max(100)) / 100.
}
/// Width for a column of one-line row labels (body font, row size): the widest label,
/// never under `min` (grown with the text size). Measured from glyph advances, so it
/// needs no window. Keeps the controls of a card aligned while no label wraps or cuts
/// a word, in any language and at any text size.
pub fn label_column<'a>(cx: &App, labels: impl IntoIterator<Item = &'a str>, min: f32) -> Pixels {
    let system = cx.text_system();
    let font = system.resolve_font(&gpui::font(body(cx)));
    let size = sm();
    let widest = labels
        .into_iter()
        .map(|label| {
            label
                .chars()
                .map(|ch| {
                    system
                        .advance(font, size, ch)
                        .map_or(f32::from(size) * 0.6, |advance| f32::from(advance.width))
                })
                .sum::<f32>()
        })
        .fold(0., f32::max);
    // Rounding and kerning slack.
    px((widest + 6.).ceil().max(grow(min)))
}
/// Font of code blocks: the console's.
pub fn code(cx: &App) -> SharedString {
    cx.try_global::<crate::settings::Preferences>()
        .map_or("monospace".into(), |preferences| {
            preferences.0.console.font_family.clone().into()
        })
}
/// Font, size and line height (0 = automatic) of a title or card name, for
/// `.map(...)`. The sizes are for Press Start 2P, whose letters are as wide as
/// tall; any other font needs more to read the same.
pub fn title<E: Styled>(size: f32, line: f32, cx: &App) -> impl FnOnce(E) -> E + use<E> {
    let (font, percent) = cx
        .try_global::<Fonts>()
        .map_or((DISPLAY.into(), 100), |fonts| {
            (fonts.display.clone(), fonts.titles_size)
        });
    let (size, line) = title_metrics(font == DISPLAY, percent, size, line);
    move |element| {
        let element = element.font_family(font).text_size(px(size));
        if line > 0. {
            element.line_height(px(line))
        } else {
            element
        }
    }
}
fn title_metrics(pixel: bool, percent: u16, size: f32, line: f32) -> (f32, f32) {
    let base = if pixel { size } else { size * 1.35 };
    let size = (base * f32::from(percent) / 100.).round();
    (size, if line > 0. { line.max(size + 4.) } else { 0. })
}

// Named text sizes in logical px, for [`text`] and [`title`]: the same role always
// gets the same size.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_uninstalled_font_gives_way_to_the_bundled_one() {
        let installed = vec!["Verdana".to_owned()];
        assert_eq!(
            resolve(&Some("Verdana".into()), BODY, &installed),
            "Verdana"
        );
        assert_eq!(resolve(&Some("Gone".into()), BODY, &installed), BODY);
        assert_eq!(resolve(&None, DISPLAY, &installed), DISPLAY);
    }

    #[test]
    fn titles_grow_only_with_a_font_other_than_the_pixel_one() {
        assert_eq!(title_metrics(true, 100, DISPLAY_CARD, 14.), (9., 14.));
        assert_eq!(title_metrics(false, 100, DISPLAY_CARD, 14.), (12., 16.));
        assert_eq!(title_metrics(false, 100, DISPLAY_LABEL, 0.), (14., 0.));
        assert_eq!(title_metrics(true, 140, DISPLAY_TITLE, 0.), (22., 0.));
    }

    #[test]
    fn text_follows_the_chosen_size_and_its_boxes_only_grow() {
        assert_eq!((text(14.), grow(40.)), (px(14.), 40.));
        TEXT_SIZE.set(120);
        assert_eq!((sm(), grow(40.)), (px(16.8), 48.));
        TEXT_SIZE.set(80);
        assert_eq!((text(10.), grow(40.)), (px(8.), 40.));
        TEXT_SIZE.set(100);
    }
}
