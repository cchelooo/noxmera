//! Bounded draft fields. No color parsing, filesystem work or timers during render.
use super::tr;
use crate::{
    theme::{
        self, NamedTheme, Palette,
        custom::{self, FIELD_COUNT, FIELDS},
    },
    ui::button::button,
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, EventEmitter, Render, Subscription, Task, Window, div, prelude::*, px, rgb,
};
use std::path::PathBuf;

pub(super) enum Event {
    Loaded(Vec<NamedTheme>),
    /// "Save as": keep these colors under a new name.
    Save(Palette),
    /// The colors as edited; `None` while a field is not a valid #RRGGBB.
    Changed(Option<Palette>),
    /// Put back the built-in colors.
    Defaults,
}
pub(super) struct Editor {
    inputs: [Entity<TextInput>; FIELD_COUNT],
    valid: [bool; FIELD_COUNT],
    preview: [u32; FIELD_COUNT],
    disabled: bool,
    ready: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
    _load: Task<()>,
}
impl EventEmitter<Event> for Editor {}
impl Editor {
    pub(super) fn new(root: PathBuf, palette: Palette, cx: &mut Context<Self>) -> Self {
        let values = palette.values();
        let inputs = std::array::from_fn(|index| {
            cx.new(|cx| {
                let mut input = TextInput::new(FIELDS[index].1, 32, cx);
                input.set_value(&format!("#{:06X}", values[index]), cx);
                input
            })
        });
        let subscriptions = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                cx.observe(input, move |this: &mut Self, input, cx| {
                    let value = custom::parse_hex(&input.read(cx).value());
                    this.valid[index] = value.is_some();
                    if let Some(value) = value {
                        this.preview[index] = value;
                    }
                    cx.emit(Event::Changed(
                        this.valid
                            .iter()
                            .all(|valid| *valid)
                            .then(|| Palette::from_values(this.preview)),
                    ));
                    cx.notify();
                })
            })
            .collect();
        let work = cx
            .background_executor()
            .spawn(async move { custom::load(&root) });
        let load = cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(themes) => {
                        this.ready = true;
                        cx.emit(Event::Loaded(themes));
                    }
                    Err(error) => this.error = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        });
        Self {
            inputs,
            valid: [true; FIELD_COUNT],
            preview: values,
            disabled: false,
            ready: false,
            error: None,
            _subscriptions: subscriptions,
            _load: load,
        }
    }
    pub(super) fn set_palette(&mut self, palette: Palette, cx: &mut Context<Self>) {
        self.preview = palette.values();
        self.valid = [true; FIELD_COUNT];
        for (index, input) in self.inputs.iter().enumerate() {
            input.update(cx, |input, cx| {
                input.set_value(&format!("#{:06X}", self.preview[index]), cx)
            });
        }
        cx.notify();
    }
    pub(super) fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            cx.notify();
        }
    }
    pub(super) fn library_ready(&self) -> bool {
        self.ready
    }
    #[cfg(test)]
    pub(super) fn set_field(&mut self, index: usize, value: &str, cx: &mut Context<Self>) {
        self.inputs[index].update(cx, |input, cx| input.set_value(value, cx));
    }
    fn request_save(&self, cx: &mut Context<Self>) {
        if !self.disabled && self.ready && self.valid.iter().all(|valid| *valid) {
            cx.emit(Event::Save(Palette::from_values(self.preview)));
        }
    }
}
impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let mut body = div().flex().flex_col().gap_2();
        body = body.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(cx,
            "Use #RRGGBB. Apply saves your changes into the selected theme; Dark and Light ask for a name first. Save as… keeps a copy under a new name.",
            "Usa #RRGGBB. Aplicar guarda tus cambios en el tema elegido; Oscuro y Claro piden antes un nombre. Guardar como… crea una copia con otro nombre.")));
        for (index, (_, en, es)) in FIELDS.into_iter().enumerate() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(px(40.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(if self.valid[index] { p.text } else { p.warning }))
                            .child(tr(cx, en, es)),
                    )
                    .child(
                        div()
                            .w(px(124.))
                            .flex_shrink_0()
                            .child(self.inputs[index].clone()),
                    )
                    .child(
                        div()
                            .id(("custom-theme-swatch", index))
                            .debug_selector(move || format!("custom-theme-swatch-{index}"))
                            .size(px(28.))
                            .flex_shrink_0()
                            .border_1()
                            .border_color(rgb(0x000000))
                            .bg(rgb(self.preview[index]))
                            .aria_label(format!("{} #{:06X}", tr(cx, en, es), self.preview[index])),
                    ),
            );
        }
        if self.valid.iter().any(|valid| !valid) {
            body = body.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.warning)).child(tr(cx,
                "Every color must contain exactly six hexadecimal digits. Invalid fields keep their last valid swatch.",
                "Cada color debe tener seis dígitos hexadecimales. Los campos inválidos conservan su última muestra válida.")));
        }
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.danger))
                    .child(crate::i18n::shown(cx, &error)),
            );
        }
        body.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    button(
                        "custom-theme-defaults",
                        tr(cx, "Defaults", "Por defecto"),
                        self.disabled,
                        |this: &mut Self, _, cx| {
                            if !this.disabled {
                                cx.emit(Event::Defaults);
                            }
                        },
                        cx,
                    )
                    .debug_selector(|| "custom-theme-defaults".into()),
                )
                .child(
                    button(
                        "custom-theme-save",
                        tr(cx, "Save as", "Guardar como"),
                        self.disabled || !self.ready || self.valid.iter().any(|valid| !valid),
                        |this: &mut Self, _, cx| this.request_save(cx),
                        cx,
                    )
                    .debug_selector(|| "custom-theme-save".into()),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn invalid_hex_keeps_last_valid_swatch_and_drafts_do_not_change_the_theme(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let view = cx.open_window(gpui::size(px(340.), px(1100.)), |_, cx| {
            Editor::new(
                root.path().into(),
                theme::colors(theme::ThemeMode::Dark),
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.inputs[0].update(cx, |input, cx| input.set_value("#abcdef", cx));
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.preview[0], 0xabcdef);
            assert!(this.valid[0]);
            assert_eq!(theme::palette(cx), theme::colors(theme::ThemeMode::Dark));
            this.inputs[0].update(cx, |input, cx| input.set_value("#abc", cx));
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(!this.valid[0]);
            assert_eq!(this.preview[0], 0xabcdef);
            this.request_save(cx);
            assert!(!root.path().join("themes/custom-themes.json").exists());
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        for selector in ["custom-theme-swatch-0", "custom-theme-swatch-16"] {
            let bounds = visual.debug_bounds(selector).unwrap();
            assert!(bounds.right() <= px(340.));
            assert_eq!(bounds.size, gpui::size(px(28.), px(28.)));
        }
        // Defaults sits to the left of Save as…, on the same row, inside the width.
        let defaults = visual.debug_bounds("custom-theme-defaults").unwrap();
        let save = visual.debug_bounds("custom-theme-save").unwrap();
        assert!(defaults.right() <= save.left());
        assert_eq!(defaults.top(), save.top());
        assert!(save.right() <= px(340.));
    }
}
