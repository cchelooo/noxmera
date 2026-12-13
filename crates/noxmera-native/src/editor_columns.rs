//! One set of widths for the editor, measured from its translated control labels.
use gpui::{App, SharedString, TextRun, Window, font, rgb};

#[derive(Clone, Copy, PartialEq)]
pub struct EditorColumns {
    pub navigation: f32,
    pub actions: f32,
}
impl Default for EditorColumns {
    fn default() -> Self {
        Self {
            navigation: 174.,
            actions: 138.,
        }
    }
}
impl EditorColumns {
    pub fn measure(
        window: &mut Window,
        cx: &App,
        navigation: impl Iterator<Item = SharedString>,
        // "Lanzar", or "Actualizar y lanzar" while a Global revision waits.
        launch: &'static str,
    ) -> Self {
        let family = crate::ui::typography::body(cx);
        let text_width = |label: SharedString, size| {
            let run = TextRun {
                len: label.len(),
                font: font(family.clone()),
                color: rgb(0).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(label, crate::ui::typography::text(size), &[run], None)
                    .width(),
            )
        };
        // Navigation: button padding/borders and outer navigation padding/border.
        let navigation = (navigation
            .map(|label| text_width(label, 14.))
            .fold(0., f32::max)
            + 52.)
            .ceil();
        // Footer: compact button padding/borders, two 4 px gaps and rounding slack.
        let actions = ([launch, "Terminar", "Cerrar"]
            .into_iter()
            .map(|label| text_width(crate::i18n::text(cx, label), 13.) + 18.)
            .sum::<f32>()
            + 12.)
            .ceil()
            .max(138.);
        Self {
            navigation,
            actions,
        }
    }
}
