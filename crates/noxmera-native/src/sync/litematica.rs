//! Native editor for the shared Litematica profile, organized like Litematica's
//! own config screen. Options left at their default are shown with that value
//! and are not written; the reset icon returns an option to it.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, checkbox, control},
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, Render, Subscription, Task, UniformListScrollHandle,
    Window, div, prelude::*, px, rgb,
};
use noxmera_core::{
    LauncherPaths,
    litematica_settings::{
        self as core, ApplyProgress, CATEGORIES, Definition, HOTKEYS, Kind, Profile, SettingsStore,
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

/// Recording stops this long after the last key, so combinations like `M + A`
/// can be pressed one key at a time.
const COMBINATION_PAUSE: Duration = Duration::from_millis(1500);
/// Value column (controls start here) and the Clear column of key rows.
/// Same width as the key buttons of Minecraft and Xaero's Sync.
const VALUE_WIDTH: f32 = 170.;
/// Choice labels longer than this may be cut; they show in full on hover.
const CHOICE_FITS: usize = 20;

use crate::i18n::tr;
fn category_label(cx: &gpui::App, category: &str) -> String {
    let (en, es) = match category {
        HOTKEYS => ("Hotkeys", "Teclas"),
        "Generic" => ("Generic", "General"),
        "Visuals" => ("Visuals", "Visual"),
        "InfoOverlays" => ("Info Overlays", "Superposiciones"),
        _ => ("Colors", "Colores"),
    };
    tr(cx, en, es)
}
fn id(category: &str, name: &str) -> String {
    format!("{category}.{name}")
}
/// What a row edits: a known definition, or an option saved from another
/// Litematica version (shown with its stored value).
#[derive(Clone)]
struct Row {
    category: &'static str,
    name: String,
    definition: Option<&'static Definition>,
}
impl Row {
    fn kind(&self) -> Option<Kind> {
        self.definition
            .map(|d| d.kind)
            .or_else(|| (self.category == HOTKEYS).then_some(Kind::Hotkey))
    }
}
fn number_text(value: &Value) -> String {
    match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
fn color(text: &str) -> Option<gpui::Rgba> {
    let hex = text.strip_prefix('#')?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let (alpha, rgb) = match hex.len() {
        6 => (0xff, value),
        8 => (value >> 24, value & 0x00ff_ffff),
        _ => return None,
    };
    // Faint colors are still visible on the dark panel.
    Some(gpui::rgba((rgb << 8) | alpha.max(0x60)))
}

struct Recording {
    category: &'static str,
    name: String,
    keys: Vec<String>,
    generation: u64,
    /// Saved value before recording, restored by Cancel.
    previous: Option<Value>,
}

pub struct LitematicaSettings {
    focus: FocusHandle,
    /// Keyboard zones (options, tabs, list, footer).
    zones: crate::sync::layout::Zones,
    live: gpui::Entity<crate::sync::live::LiveToggle>,
    store: SettingsStore,
    game: noxmera_core::game::GameLauncher,
    profile: Profile,
    category: &'static str,
    rows: Vec<Row>,
    inputs: BTreeMap<String, Entity<TextInput>>,
    _observers: Vec<Subscription>,
    scroll: UniformListScrollHandle,
    recording: Option<Recording>,
    generation: u64,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    capture: Option<crate::ui::key_capture::Capture>,
    cancel_area: crate::ui::key_capture::CancelArea,
    capture_task: Option<Task<()>>,
    pause_task: Option<Task<()>>,
    apply_existing: bool,
    progress: Option<ApplyProgress>,
    progress_leaving: crate::ui::closing::Closing<ApplyProgress>,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
}
impl LitematicaSettings {
    pub fn new(
        paths: LauncherPaths,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut inputs = BTreeMap::new();
        let mut observers = Vec::new();
        for d in core::definitions() {
            if !matches!(
                d.kind,
                Kind::Integer | Kind::Number | Kind::String | Kind::Color
            ) {
                continue;
            }
            let input = cx.new(|cx| TextInput::new(d.english.clone(), 512, cx));
            let (category, name) = (d.category.clone(), d.name.clone());
            observers.push(cx.observe(&input, move |this: &mut Self, input, cx| {
                this.typed(&category, &name, &input.read(cx).value(), cx);
            }));
            inputs.insert(id(&d.category, &d.name), input);
        }
        let mut this = Self {
            focus: cx.focus_handle(),
            zones: crate::sync::layout::Zones::new(cx),
            live: cx.new(|_| {
                crate::sync::live::LiveToggle::new(
                    paths.clone(),
                    noxmera_core::sync_transfer::Component::Litematica,
                )
            }),
            store: SettingsStore::new(paths),
            game,
            profile: Profile::default(),
            category: CATEGORIES[0],
            rows: Vec::new(),
            inputs,
            _observers: observers,
            scroll: UniformListScrollHandle::new(),
            recording: None,
            generation: 0,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            capture: None,
            cancel_area: Default::default(),
            capture_task: None,
            pause_task: None,
            apply_existing: false,
            progress: None,
            progress_leaving: Default::default(),
            busy: false,
            message: None,
            task: None,
        };
        this.set_profile(Profile::default(), cx);
        let store = this.store.clone();
        this.job(move || Ok(store.load()?.unwrap_or_default()), cx);
        this
    }
    fn effective(&self, category: &str, name: &str) -> Value {
        self.profile
            .value(category, name)
            .cloned()
            .or_else(|| core::definition(category, name).map(Definition::default_value))
            .unwrap_or(Value::Null)
    }
    fn refresh_rows(&mut self) {
        let category = self.category;
        let mut rows: Vec<Row> = core::definitions()
            .iter()
            .filter(|d| d.category == category)
            .map(|d| Row {
                category,
                name: d.name.clone(),
                definition: Some(d),
            })
            .collect();
        if let Some(saved) = self.profile.values.get(category) {
            for name in saved.keys() {
                if core::definition(category, name).is_none() {
                    rows.push(Row {
                        category,
                        name: name.clone(),
                        definition: None,
                    });
                }
            }
        }
        self.rows = rows;
    }
    fn set_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        self.profile = profile;
        let texts: Vec<_> = self
            .inputs
            .keys()
            .map(|key| {
                let (category, name) = key.split_once('.').expect("category.name");
                (key.clone(), number_text(&self.effective(category, name)))
            })
            .collect();
        for (key, text) in texts {
            self.inputs[&key].update(cx, |input, cx| input.set_value(&text, cx));
        }
        self.refresh_rows();
        cx.notify();
    }
    /// Typed text becomes the option's value once it is valid; text equal to
    /// the current value changes nothing (so loading never marks options).
    fn typed(&mut self, category: &str, name: &str, text: &str, cx: &mut Context<Self>) {
        let Some(d) = core::definition(category, name) else {
            return;
        };
        let text = text.trim();
        let value = match d.kind {
            Kind::Integer => text.parse::<i64>().ok().map(Value::from),
            Kind::Number => text
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(Value::from),
            Kind::Color => Some(Value::from(text.to_ascii_uppercase())),
            _ => Some(Value::from(text)),
        };
        let Some(value) = value else {
            return;
        };
        let current = self.effective(category, name);
        let same = match (&value, &current) {
            (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
            (Value::String(a), Value::String(b)) => a.eq_ignore_ascii_case(b),
            _ => value == current,
        };
        if !same && self.profile.set(category, name, Some(value)).is_ok() {
            cx.notify();
        }
    }
    fn reset(&mut self, category: &'static str, name: &str, cx: &mut Context<Self>) {
        self.stop_recording();
        let _ = self.profile.set(category, name, None);
        if let Some(input) = self.inputs.get(&id(category, name)).cloned() {
            let text = number_text(&self.effective(category, name));
            input.update(cx, |input, cx| input.set_value(&text, cx));
        }
        self.refresh_rows();
        cx.notify();
    }
    fn job(
        &mut self,
        work: impl FnOnce() -> Result<Profile, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        let task = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(profile) => this.set_profile(profile, cx),
                    Err(error) => this.message = Some(local_error(&error, cx)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, "Load Litematica config")),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let store = this.store.clone();
                            let enabled = this.profile.enabled;
                            this.job(
                                move || {
                                    let mut profile = store.import(&path)?;
                                    profile.enabled = enabled;
                                    Ok(profile)
                                },
                                cx,
                            );
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.message = Some(tr(
                            cx,
                            "Could not open the Litematica config",
                            "No se pudo abrir la configuración de Litematica",
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.stop_recording();
        if let Err(error) = self.profile.validate() {
            self.message = Some(local_error(&error, cx));
            cx.notify();
            return;
        }
        let profile = self.profile.clone();
        self.busy = true;
        self.message = None;
        let apply = self.apply_existing;
        let store = self.store.clone();
        let game = self.game.clone();
        let (sender, mut receiver) = tokio::sync::watch::channel(ApplyProgress::default());
        if apply {
            self.progress = Some(Default::default());
        }
        let task = cx.background_executor().spawn(async move {
            store.save(&profile)?;
            let report = if apply {
                Some(store.apply_existing(
                    &profile,
                    |name| game.reserve_modification(name),
                    |p| {
                        let _ = sender.send(p);
                    },
                )?)
            } else {
                None
            };
            Ok::<_, String>(report)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while receiver.changed().await.is_ok() {
                let p = receiver.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        this.progress = Some(p);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.progress = None;
                this.apply_existing = false;
                this.message = Some(match result {
                    Ok(Some(r)) => {
                        let mut summary = crate::i18n::localized_format!(
                            cx,
                            "Saved. Applied: {}; without Litematica: {}; failed: {}.",
                            "Guardado. Aplicadas: {}; sin Litematica: {}; con error: {}.",
                            r.applied,
                            r.skipped,
                            r.failed
                        );
                        if r.settings_pending > 0 {
                            summary = format!(
                                "{summary} {}",
                                crate::i18n::localized_format!(
                                    cx,
                                    "Settings applied: {}; not available in that Litematica: {}.",
                                    "Ajustes aplicados: {}; no disponibles en ese Litematica: {}.",
                                    r.settings_applied,
                                    r.settings_pending
                                )
                            );
                        }
                        r.errors
                            .first()
                            .map(|e| format!("{summary}\n{}", local_error(e, cx)))
                            .unwrap_or(summary)
                    }
                    Ok(None) => crate::i18n::text(
                        cx,
                        "Saved. Future inheritance follows the checkbox above.",
                    )
                    .to_string(),
                    Err(error) => local_error(&error, cx),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    // Keys: a recording starts empty; each key joins the combination and the
    // recording ends after a short pause. Escape unbinds; Cancel restores it.
    fn keys_of(&self, row: &Row) -> String {
        let value = self.effective(row.category, &row.name);
        let keys = match row.kind() {
            Some(Kind::Toggle) => value.get("hotkey").and_then(|h| h.get("keys")),
            _ => value.get("keys"),
        };
        keys.and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                row.definition
                    .and_then(|d| d.keys.clone())
                    .unwrap_or_default()
            })
    }
    fn write_keys(
        &mut self,
        category: &'static str,
        name: &str,
        keys: &str,
        cx: &mut Context<Self>,
    ) {
        let mut value = self.effective(category, name);
        let toggle = core::definition(category, name).is_some_and(|d| d.kind == Kind::Toggle);
        if toggle {
            if !value.is_object() {
                let enabled = value.as_bool().unwrap_or_default();
                value = core::definition(category, name)
                    .expect("toggle")
                    .default_value();
                value["enabled"] = enabled.into();
            }
            value["hotkey"]["keys"] = keys.into();
        } else {
            if !value.is_object() {
                value = json!({});
            }
            value["keys"] = keys.into();
        }
        if let Err(error) = self.profile.set(category, name, Some(value)) {
            self.message = Some(local_error(&error, cx));
        }
        self.refresh_rows();
    }
    fn record(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        self.generation += 1;
        self.cancel_area.set(None);
        self.recording = Some(Recording {
            category: row.category,
            previous: self.profile.value(row.category, &row.name).cloned(),
            name: row.name,
            keys: Vec::new(),
            generation: self.generation,
        });
        self.message = None;
        self.focus.focus(window, cx);
        self.listen(window, cx);
        cx.notify();
    }
    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if let Some((capture, receiver)) =
            crate::ui::key_capture::Capture::start(window, &self.cancel_area)
        {
            self.capture = Some(capture);
            self.capture_task = Some(cx.spawn_in(window, async move |this, cx| {
                let captured = receiver
                    .await
                    .unwrap_or(crate::ui::key_capture::Captured::Cancel);
                let _ = this.update_in(cx, |this, window, cx| match captured {
                    crate::ui::key_capture::Captured::Key(key) => {
                        this.captured(key, Some(window), cx)
                    }
                    crate::ui::key_capture::Captured::Clear => this.clear_recording(cx),
                    crate::ui::key_capture::Captured::Cancel => this.cancel_recording(cx),
                });
            }));
        }
        let _ = (window, cx);
    }
    /// Escape: the hotkey ends with no keys, as in Minecraft.
    fn clear_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(recording) = self.recording.take() {
            self.write_keys(recording.category, &recording.name, "", cx);
        }
        self.stop_recording();
        cx.notify();
    }
    /// Cancel link (or losing focus): back to the value before recording.
    fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(recording) = self.recording.take()
            && !recording.keys.is_empty()
        {
            let _ = self
                .profile
                .set(recording.category, &recording.name, recording.previous);
            self.refresh_rows();
        }
        self.stop_recording();
        cx.notify();
    }
    fn captured(&mut self, key: String, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        let Some(key) = core::key_from_minecraft(&key) else {
            self.message = Some(tr(
                cx,
                "Litematica cannot use that key",
                "Litematica no puede usar esa tecla",
            ));
            cx.notify();
            return;
        };
        if !recording.keys.contains(&key) && recording.keys.len() < 8 {
            recording.keys.push(key);
        }
        let (category, name, keys) = (
            recording.category,
            recording.name.clone(),
            recording.keys.join(","),
        );
        self.write_keys(category, &name, &keys, cx);
        self.generation += 1;
        let generation = self.generation;
        if let Some(recording) = &mut self.recording {
            recording.generation = generation;
        }
        self.pause_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COMBINATION_PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .recording
                    .as_ref()
                    .is_some_and(|r| r.generation == generation)
                {
                    this.stop_recording();
                    cx.notify();
                }
            });
        }));
        if let Some(window) = window {
            self.listen(window, cx);
        }
        cx.notify();
    }
    fn stop_recording(&mut self) {
        self.recording = None;
        self.capture_task = None;
        self.pause_task = None;
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            self.capture = None;
        }
    }

    fn reset_button(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let saved = self.profile.value(row.category, &row.name).is_some();
        let (category, name) = (row.category, row.name.clone());
        control(
            ("litematica-reset", index),
            tr(cx, "Reset to default", "Restablecer"),
            // Always clickable (and hoverable); at the default it does nothing.
            self.busy,
            move |this, _, cx| this.reset(category, &name, cx),
            cx,
        )
        .w(px(34.))
        .h(px(34.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(crate::assets::icon(
            "icons/reset.svg",
            16.,
            if saved { palette.text } else { palette.muted },
            cx,
        ))
    }
    fn keys_button(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let recording = self
            .recording
            .as_ref()
            .is_some_and(|r| r.category == row.category && r.name == row.name);
        let keys = self.keys_of(row);
        let label = if recording && keys.is_empty() {
            tr(cx, "Press keys…", "Pulsa teclas…")
        } else if recording {
            format!("{} + …", core::keys_label(&keys))
        } else if keys.is_empty() {
            tr(cx, "NONE", "NINGUNA")
        } else {
            core::keys_label(&keys)
        };
        let target = row.clone();
        button(
            ("litematica-keys", index),
            label,
            self.busy,
            move |this, window, cx| this.record(target.clone(), window, cx),
            cx,
        )
        .flex_1()
        .min_w_0()
        .text_ellipsis()
    }
    fn cancel_link(
        &self,
        index: usize,
        row: &Row,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        self.recording
            .as_ref()
            .is_some_and(|r| r.category == row.category && r.name == row.name)
            .then(|| {
                crate::ui::key_capture::cancel_link(
                    ("litematica-cancel", index),
                    &self.cancel_area,
                    cx,
                )
            })
    }
    fn row(&mut self, index: usize, cx: &mut Context<Self>) -> gpui::Div {
        let palette = theme::palette(cx);
        let row = self.rows[index].clone();
        let english = crate::i18n::is_english(cx);
        let (label, description) = match row.definition {
            Some(d) if english => (d.english.clone(), d.description.clone()),
            Some(d) => (d.spanish.clone(), d.spanish_description.clone()),
            None => (
                core::label(&row.name),
                tr(
                    cx,
                    "From another Litematica version.",
                    "De otra versión de Litematica.",
                ),
            ),
        };
        let label_text = label.clone();
        // The description appears on hover, so rows stay one line.
        let line = crate::sync::layout::row().child(
            crate::sync::layout::label(label)
                .id(("litematica-label", index))
                .when(!description.is_empty(), |label| {
                    label
                        .tooltip(crate::ui::tooltip::description(description))
                        .tooltip_show_delay(crate::ui::tooltip::DELAY)
                }),
        );
        let value = self.effective(row.category, &row.name);
        let busy = self.busy;
        // Fixed value column so every control starts at the same x, like the other
        // Sync windows; checkboxes sit at its left edge.
        let mut cell = div()
            .w(px(VALUE_WIDTH))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2();
        match row.kind() {
            Some(kind @ (Kind::Bool | Kind::Toggle)) => {
                let enabled = value
                    .as_bool()
                    .or_else(|| value.get("enabled").and_then(Value::as_bool))
                    .unwrap_or_default();
                let (category, name) = (row.category, row.name.clone());
                cell = cell.child(
                    checkbox(
                        gpui::ElementId::Name(
                            format!("litematica-bool-{category:?}-{name}").into(),
                        ),
                        "",
                        enabled,
                        busy,
                        move |this, _, cx| {
                            let mut value = this.effective(category, &name);
                            match &mut value {
                                Value::Object(object) => {
                                    object.insert("enabled".into(), (!enabled).into());
                                }
                                other => *other = (!enabled).into(),
                            }
                            let _ = this.profile.set(category, &name, Some(value));
                            this.refresh_rows();
                            cx.notify();
                        },
                        cx,
                    )
                    .aria_label(label_text.clone())
                    .flex_shrink_0(),
                );
                if kind == Kind::Toggle {
                    cell = cell.child(self.keys_button(index, &row, cx));
                    cell = cell.children(self.cancel_link(index, &row, cx));
                }
            }
            Some(Kind::Hotkey) => {
                cell = cell.child(self.keys_button(index, &row, cx));
                cell = cell.children(self.cancel_link(index, &row, cx));
            }
            Some(Kind::Choice) => {
                let d = row.definition.expect("choice definition");
                let selected = d
                    .choices
                    .iter()
                    .position(|c| Some(c.value.as_str()) == value.as_str())
                    .unwrap_or(0);
                let choice = &d.choices[selected];
                let next = d.choices[(selected + 1) % d.choices.len()].value.clone();
                let (category, name) = (row.category, row.name.clone());
                let text = if english {
                    choice.english.clone()
                } else {
                    choice.spanish.clone()
                };
                let long = text.chars().count() > CHOICE_FITS;
                cell = cell.child(
                    button(
                        ("litematica-choice", index),
                        text.clone(),
                        busy,
                        move |this, _, cx| {
                            let _ = this.profile.set(category, &name, Some(next.clone().into()));
                            this.refresh_rows();
                            cx.notify();
                        },
                        cx,
                    )
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .when(long, |button| {
                        button
                            .tooltip(crate::ui::tooltip::description(text))
                            .tooltip_show_delay(crate::ui::tooltip::DELAY)
                    }),
                );
            }
            Some(Kind::Integer | Kind::Number | Kind::String | Kind::Color) => {
                let input = self.inputs[&id(row.category, &row.name)].clone();
                if row.kind() == Some(Kind::Color) {
                    let text = input.read(cx).value();
                    cell = cell.child(
                        div()
                            .size(px(22.))
                            .flex_shrink_0()
                            .border_1()
                            .border_color(rgb(palette.border))
                            .when_some(color(&text), |swatch, color| swatch.bg(color)),
                    );
                }
                cell = cell.child(div().flex_1().min_w_0().child(input));
            }
            None => {
                cell = cell.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(palette.muted))
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(value.to_string()),
                );
            }
        }
        line.child(cell).child(self.reset_button(index, &row, cx))
    }
}
impl Focusable for LitematicaSettings {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for LitematicaSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let ring = self.zones.ring(window);
        let mut tabs = self.zones.tabs(
            crate::sync::layout::tab_strip(cx),
            CATEGORIES
                .iter()
                .position(|c| *c == self.category)
                .unwrap_or(0),
            CATEGORIES.len(),
            |this: &mut Self, index, _, cx| {
                if !this.busy {
                    this.stop_recording();
                    this.category = CATEGORIES[index];
                    this.scroll = UniformListScrollHandle::new();
                    this.refresh_rows();
                }
                cx.notify();
            },
            cx,
        );
        for (index, category) in CATEGORIES.into_iter().enumerate() {
            let selected = self.category == category;
            let tab = crate::sync::layout::tab(
                ("litematica-tab", index),
                category_label(cx, category),
                self.category == category,
                self.busy,
                move |this, _, cx| {
                    this.stop_recording();
                    this.category = category;
                    this.scroll = UniformListScrollHandle::new();
                    this.refresh_rows();
                    cx.notify();
                },
                cx,
            );
            tabs = tabs.child(crate::ui::panels::tab_ring(tab, selected, ring, cx));
        }
        let rows = self.rows.len();
        let mut root = crate::sync::layout::body("litematica-settings", &self.focus, cx)
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                if this.recording.is_some() {
                    this.stop_recording();
                    cx.notify();
                } else if !this.busy {
                    window.remove_window();
                }
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.recording.is_none() {
                    return;
                }
                if event.keystroke.key == "escape" {
                    this.clear_recording(cx);
                } else if let Some(key) = crate::ui::key_capture::keyboard_key(&event.keystroke.key) {
                    this.captured(key, None, cx);
                }
                cx.stop_propagation();
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if this.recording.is_some() {
                    if event.button == gpui::MouseButton::Left
                        && this.cancel_area.contains(event.position)
                    {
                        this.cancel_recording(cx);
                    } else {
                        this.captured(crate::ui::key_capture::mouse_key(event.button), None, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(div().text_size(crate::ui::typography::xl()).child(crate::i18n::text(cx, "Litematica Settings")))
            })
            .child(crate::sync::layout::header(cx))
            .child(div().text_size(crate::ui::typography::xs()).text_color(rgb(palette.muted)).child(tr(
                cx,
                "Change an option to sync it; the reset icon returns it to Litematica's default. To bring all your options, load the config of an instance you already set up.",
                "Cambia una opción para sincronizarla; el icono de restablecer la devuelve al valor por defecto de Litematica. Para traer todas tus opciones, carga la configuración de una instancia que ya configuraste.",
            )))
            .child(self.zones.options(crate::sync::live::options(crate::sync::live::hinted(checkbox(
                "litematica-future",
                crate::i18n::text(cx, "Apply to new instances"),
                self.profile.enabled,
                self.busy,
                |this, _, cx| {
                    this.profile.enabled = !this.profile.enabled;
                    cx.notify();
                },
                cx,
            ), crate::sync::live::new_hint(cx)), crate::sync::live::hinted(checkbox(
                "litematica-existing",
                crate::i18n::text(cx, "Apply to already created instances"),
                self.apply_existing,
                self.busy,
                |this, _, cx| {
                    this.apply_existing = !this.apply_existing;
                    cx.notify();
                },
                cx,
            ), crate::sync::live::existing_hint(cx)), self.live.clone())))
            .when(self.apply_existing, |root| {
                root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(palette.muted)).child(
                    crate::i18n::text(
                        cx,
                        "On Save, applies this profile to existing instances. Running instances are skipped.",
                    ),
                ))
            })
            .child(crate::sync::layout::tabbed(tabs, self.category,
                self.zones.list(gpui::uniform_list(
                    "litematica-options",
                    rows,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|index| this.row(index, cx)).collect()
                    }),
                ), &self.scroll, self.recording.is_some())
                .flex_1()
                .min_h_0()
                .px_2().border_1().border_t_0().border_color(rgb(palette.border)).bg(rgb(palette.panel)).with_tracked_scrollbars(&self.scroll), cx))
            .children(self.message.clone().map(|m| crate::ui::motion::notice(&m, div().text_size(crate::ui::typography::sm()).child(m.clone()), cx)))
            .child(
                crate::sync::layout::footer()
                    .child(crate::sync::layout::footer_zone(&self.zones.footer)
                    .child(button(
                        "litematica-load",
                        crate::i18n::text(cx, "Load Litematica config"),
                        self.busy,
                        |this, _, cx| this.import(cx),
                        cx,
                    ))
                    .child(button(
                        "litematica-defaults",
                        crate::i18n::text(cx, "Defaults"),
                        self.busy,
                        |this, _, cx| {
                            this.stop_recording();
                            let enabled = this.profile.enabled;
                            this.set_profile(
                                Profile {
                                    enabled,
                                    ..Profile::default()
                                },
                                cx,
                            );
                            this.message = None;
                        },
                        cx,
                    )))
                    .child(div().flex_1())
                    .child(crate::sync::layout::save(
                        "litematica-save",
                        self.busy,
                        |this, _, cx| this.save(cx),
                        cx,
                    )),
            );
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(progress, progress_leaving),
            cx,
        );
        if let Some(progress) = &self.progress {
            root = root.child(crate::sync::layout::apply_progress(
                progress.completed,
                progress.total,
                &progress.instance,
                cx,
            ));
        }
        crate::ui::closing::end(self, fading);
        crate::platform::window_frame(
            crate::i18n::text(cx, "Litematica Settings"),
            None,
            root,
            window,
            cx,
        )
    }
}

fn local_error(error: &str, cx: &gpui::App) -> String {
    if crate::i18n::is_english(cx) {
        return crate::i18n::message(cx, error);
    }
    if let Some(option) = error
        .strip_prefix("Litematica ")
        .and_then(|rest| rest.strip_suffix(": invalid value"))
    {
        return format!("Litematica {option}: valor no válido");
    }
    for (english, spanish) in [
        (
            "Unsupported Litematica profile",
            "Perfil de Litematica no compatible",
        ),
        (
            "No Litematica settings found",
            "No se encontraron ajustes de Litematica",
        ),
        (
            "Litematica config not found",
            "No se encontró la configuración de Litematica",
        ),
        (
            "Litematica config exceeds 256 KiB",
            "La configuración de Litematica supera 256 KiB",
        ),
        (
            "Litematica profile exceeds 256 KiB",
            "El perfil de Litematica supera 256 KiB",
        ),
        (
            "Litematica config must be an object",
            "La configuración de Litematica no es un objeto",
        ),
        (
            "Litematica config category must be an object",
            "Una categoría de la configuración de Litematica no es un objeto",
        ),
        (
            "Litematica: invalid JSON; file kept",
            "El JSON de Litematica no es válido; se conserva el archivo",
        ),
        (
            "Mod settings changed during synchronization",
            "La configuración del mod cambió durante la sincronización",
        ),
        (
            "Multiple active mod JARs; configuration kept",
            "Hay varios JAR activos del mismo mod; se conserva la configuración",
        ),
        (
            "Mod settings must be a local file up to 256 KiB",
            "La configuración debe ser un archivo local de hasta 256 KiB",
        ),
    ] {
        if let Some(prefix) = error.strip_suffix(english) {
            return format!("{prefix}{spanish}");
        }
    }
    crate::i18n::message(cx, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    fn jar(path: &std::path::Path, id: &str) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(zip, r#"{{"id":"{id}","version":"0.19.61"}}"#).unwrap();
        zip.finish().unwrap();
    }
    #[gpui::test]
    fn tabs_show_defaults_and_save_only_changed_options(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let instances = noxmera_core::InstanceStore::new(paths.clone());
        instances
            .create(&noxmera_core::Instance::new(
                "existing".into(),
                "1.21.1".into(),
            ))
            .unwrap();
        let directory = instances.directory("existing").unwrap();
        fs::create_dir_all(directory.join("mods")).unwrap();
        jar(&directory.join("mods/litematica-fabric.jar"), "litematica");
        jar(&directory.join("mods/malilib-fabric.jar"), "malilib");
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            LitematicaSettings::new(paths.clone(), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            // Defaults are shown, not saved.
            assert!(this.profile.values.is_empty());
            assert_eq!(this.category, "Generic");
            let hotkey = Row {
                category: HOTKEYS,
                name: "addSelectionBox".into(),
                definition: core::definition(HOTKEYS, "addSelectionBox"),
            };
            assert_eq!(this.keys_of(&hotkey), "M,A");
            // One recording builds a combination; an unusable key is refused.
            this.recording = Some(Recording {
                category: HOTKEYS,
                name: "addSelectionBox".into(),
                keys: Vec::new(),
                generation: 0,
                previous: None,
            });
            this.captured("key.keyboard.left.control".into(), None, cx);
            this.captured("key.keyboard.m".into(), None, cx);
            this.captured("key.keyboard.unknown".into(), None, cx);
            assert!(this.message.is_some());
            assert_eq!(
                this.profile.hotkey("addSelectionBox"),
                Some("LEFT_CONTROL,M")
            );
            // Cancel restores the keys from before recording; Escape unbinds.
            let recording = |this: &LitematicaSettings| Recording {
                category: HOTKEYS,
                name: "addSelectionBox".into(),
                keys: Vec::new(),
                generation: 0,
                previous: this.profile.value(HOTKEYS, "addSelectionBox").cloned(),
            };
            this.recording = Some(recording(this));
            this.captured("key.keyboard.k".into(), None, cx);
            assert_eq!(this.profile.hotkey("addSelectionBox"), Some("K"));
            this.cancel_recording(cx);
            assert_eq!(
                this.profile.hotkey("addSelectionBox"),
                Some("LEFT_CONTROL,M")
            );
            this.recording = Some(recording(this));
            this.clear_recording(cx);
            assert!(this.recording.is_none());
            assert_eq!(this.profile.hotkey("addSelectionBox"), Some(""));
            this.recording = Some(recording(this));
            this.cancel_recording(cx);
            assert_eq!(this.profile.hotkey("addSelectionBox"), Some(""));
            this.recording = Some(recording(this));
            this.captured("key.keyboard.left.control".into(), None, cx);
            this.captured("key.keyboard.m".into(), None, cx);
            // Typing a value equal to the current one marks nothing.
            this.inputs["Visuals.renderFakeLightingLevel"]
                .update(cx, |input, cx| input.set_value("15", cx));
            this.inputs["Generic.commandFillMaxVolume"]
                .update(cx, |input, cx| input.set_value("4096", cx));
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(
                this.profile
                    .value("Visuals", "renderFakeLightingLevel")
                    .is_none()
            );
            assert_eq!(
                this.profile.value("Generic", "commandFillMaxVolume"),
                Some(&json!(4096))
            );
            this.reset("Generic", "commandFillMaxVolume", cx);
            assert!(
                this.profile
                    .value("Generic", "commandFillMaxVolume")
                    .is_none()
            );
            assert_eq!(
                this.inputs["Generic.commandFillMaxVolume"].read(cx).value(),
                "32768"
            );
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!directory.join("config/litematica.json").exists());
        let saved = SettingsStore::new(paths.clone()).load().unwrap().unwrap();
        assert_eq!(saved.hotkey("addSelectionBox"), Some("LEFT_CONTROL,M"));
        // Every tab draws in both languages.
        for english in [true, false] {
            cx.update(|cx| {
                cx.global_mut::<theme::Theme>().language = if english {
                    theme::Language::English
                } else {
                    theme::Language::Spanish
                }
            });
            for category in CATEGORIES {
                view.update(cx, |this, _, cx| {
                    this.category = category;
                    this.refresh_rows();
                    cx.notify();
                })
                .unwrap();
                cx.update_window(view.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            }
        }
        view.update(cx, |this, _, cx| {
            this.apply_existing = true;
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("config/litematica.json")).unwrap())
                .unwrap();
        assert_eq!(
            config["Hotkeys"]["addSelectionBox"]["keys"],
            "LEFT_CONTROL,M"
        );
        assert!(config.get("Generic").is_none());
        view.update(cx, |this, _, _| {
            assert!(!this.apply_existing && !this.busy && this.progress.is_none());
        })
        .unwrap();
    }
}
