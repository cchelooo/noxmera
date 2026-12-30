//! The Sync page of the recipe viewers (EMI, JEI, REI…). They share this editor, drawn from
//! the list in `recipe_settings::definitions`; each has its own profile and file format.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, checkbox},
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, Render, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, rgb,
};
use noxmera_core::{
    LauncherPaths,
    recipe_settings::{
        self as core, ApplyProgress, Component, Definition, Kind, Profile, SettingsStore,
    },
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[cfg(test)]
mod tests;

use crate::i18n::tr;
fn category(cx: &gpui::App, key: &str) -> String {
    let (en, es) = match key {
        "general" => ("General", "General"),
        "appearance" => ("Appearance", "Apariencia"),
        "search" => ("Search", "Búsqueda"),
        "recipes" => ("Recipes", "Recetas"),
        "favorites" => ("Bookmarks", "Favoritos"),
        "history" => ("History", "Historial"),
        "keys" => ("Keybinds", "Teclas"),
        "sidebars" => ("Sidebars", "Paneles"),
        _ => ("Advanced", "Avanzado"),
    };
    tr(cx, en, es)
}
fn choice(cx: &gpui::App, value: &str) -> String {
    let normalized = value.to_ascii_lowercase().replace('_', "-");
    let pair = match normalized.as_str() {
        "true" | "enabled" | "on" => ("Enabled", "Activado"),
        "false" | "disabled" | "off" => ("Disabled", "Desactivado"),
        "none" => ("None", "Ninguno"),
        "normal" => ("Normal", "Normal"),
        "standard" => ("Standard", "Normal"),
        "centered" | "center" => ("Centered", "Centrado"),
        "left" => ("Left", "Izquierda"),
        "right" => ("Right", "Derecha"),
        "top" => ("Top", "Arriba"),
        "bottom" => ("Bottom", "Abajo"),
        "light" => ("Light", "Claro"),
        "dark" => ("Dark", "Oscuro"),
        "auto" | "auto-hide" | "unset" => ("Automatic", "Automático"),
        "always" | "always-visible" => ("Always", "Siempre"),
        "never" => ("Never", "Nunca"),
        "prefix" | "require-prefix" => ("With prefix", "Con prefijo"),
        "creative" | "when-creative" => ("Creative only", "Solo creativo"),
        "index" => ("All ingredients", "Todos los ingredientes"),
        "craftables" => ("Craftable", "Fabricables"),
        "favorites" => ("Favorites", "Favoritos"),
        "lookup-history" => ("Lookup history", "Historial de consultas"),
        "craft-history" => ("Crafting history", "Historial de fabricación"),
        "empty" => ("Empty", "Vacío"),
        "chess" => ("Chess", "Ajedrez"),
        "shown" | "visible" => ("Visible", "Visible"),
        "hidden" => ("Hidden", "Oculto"),
        "transparent" => ("Transparent", "Transparente"),
        "vanilla" => ("Minecraft", "Minecraft"),
        "liters" => ("Liters", "Litros"),
        "millibuckets" => ("Millibuckets", "Milicubos"),
        "paged" => ("Pages", "Páginas"),
        "scrolling" => ("Scrolling", "Desplazamiento"),
        "rectangular" => ("Rectangular", "Rectangular"),
        "maximize-available-space" => ("Use available space", "Aprovechar espacio"),
        "end" => ("At the end", "Al final"),
        "front" => ("At the start", "Al principio"),
        "background" => ("Background", "Fondo"),
        "border-only" => ("Borders", "Bordes"),
        "grid" => ("Grid", "Cuadrícula"),
        "mod-name" => ("Mod name", "Nombre del mod"),
        "ingredient-type" => ("Ingredient type", "Tipo de ingrediente"),
        "alphabetical" => ("Alphabetical", "Alfabético"),
        "creative-menu" => ("Creative menu", "Menú creativo"),
        "tag" => ("Tags", "Etiquetas"),
        "armor" => ("Armor", "Armadura"),
        "max-durability" => ("Durability", "Durabilidad"),
        "registry-ascending" => ("Registry, ascending", "Registro ascendente"),
        "registry-descending" => ("Registry, descending", "Registro descendente"),
        "name-ascending" => ("Name, ascending", "Nombre ascendente"),
        "name-descending" => ("Name, descending", "Nombre descendente"),
        "groups-ascending" => ("Groups, ascending", "Grupos ascendentes"),
        "groups-descending" => ("Groups, descending", "Grupos descendentes"),
        _ => return value.replace(['_', '-'], " ").to_lowercase(),
    };
    tr(cx, pair.0, pair.1)
}
fn binding_label(cx: &gpui::App, value: &str) -> String {
    let parts: Vec<_> = value.split_ascii_whitespace().collect();
    let Some(key) = parts.last() else {
        return String::new();
    };
    let prefix = parts[..parts.len() - 1]
        .iter()
        .map(|p| match *p {
            "ctrl" => "Ctrl",
            "alt" => "Alt",
            "shift" => "Shift",
            _ => "",
        })
        .collect::<Vec<_>>()
        .join("+");
    format!(
        "{}{}{}",
        prefix,
        if prefix.is_empty() { "" } else { "+" },
        crate::ui::key_capture::key_label(key, cx)
    )
}
fn label<'a>(d: &'a Definition, cx: &gpui::App) -> &'a str {
    if crate::i18n::is_english(cx) {
        &d.label
    } else {
        &d.spanish
    }
}
fn message(cx: &gpui::App, error: &str) -> String {
    match error {
        "A sidebar page cannot also be a subpanel" => tr(
            cx,
            error,
            "Una página no puede repetirse como subpanel del mismo lado.",
        ),
        "Invalid recipe-viewer configuration; original kept" => tr(
            cx,
            error,
            "La configuración no se pudo interpretar. Se conservó el archivo original.",
        ),
        "No supported recipe-viewer settings found" => tr(
            cx,
            error,
            "El archivo no contiene ajustes compatibles con este mod.",
        ),
        "Mod settings changed during synchronization" => tr(
            cx,
            error,
            "La configuración cambió durante la sincronización. Reintenta para usar los datos actuales.",
        ),
        _ => crate::i18n::message(cx, error),
    }
}
fn saved_message(report: Option<&core::ApplyReport>, cx: &gpui::App) -> String {
    let Some(report) = report else {
        return tr(
            cx,
            "Saved. Future inheritance follows the checkbox above.",
            "Guardado. Las instancias nuevas seguirán la casilla de herencia.",
        );
    };
    let instances = crate::i18n::localized_format!(
        cx,
        "Saved. Applied: {}; without mod: {}; failed: {}.",
        "Guardado. Aplicadas: {}; sin el mod: {}; con error: {}.",
        report.applied,
        report.skipped,
        report.failed
    );
    let settings = crate::i18n::localized_format!(
        cx,
        "Settings: {} applied, {} pending.",
        "Ajustes: {} aplicados, {} pendientes.",
        report.settings_applied,
        report.settings_pending
    );
    let mut text = format!("{instances} {settings}");
    if let Some(error) = report.errors.first() {
        text.push('\n');
        text.push_str(&message(cx, error));
    }
    text
}
/// A list setting (keys, sizes, panels) open in the dialog. `value` is a copy, so closing
/// without accepting changes nothing.
#[derive(Clone)]
struct Edit {
    index: usize,
    value: Value,
    numbers: Vec<Entity<TextInput>>,
}
pub struct RecipeSettings {
    focus: FocusHandle,
    /// Keyboard zones (options, tabs, list, footer).
    zones: crate::sync::layout::Zones,
    live: gpui::Entity<crate::sync::live::LiveToggle>,
    dialog_focus: FocusHandle,
    store: SettingsStore,
    game: noxmera_core::game::GameLauncher,
    component: Component,
    profile: Profile,
    fields: Vec<&'static Definition>,
    inputs: BTreeMap<usize, Entity<TextInput>>,
    category: String,
    scroll: UniformListScrollHandle,
    apply_existing: bool,
    busy: bool,
    progress: Option<ApplyProgress>,
    progress_leaving: crate::ui::closing::Closing<ApplyProgress>,
    message: Option<String>,
    task: Option<Task<()>>,
    editing: Option<Edit>,
    editing_leaving: crate::ui::closing::Closing<Edit>,
    recording: Option<usize>,
    restore_focus: bool,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    capture: Option<crate::ui::key_capture::Capture>,
    capture_task: Option<Task<()>>,
}
impl RecipeSettings {
    pub fn new(
        paths: LauncherPaths,
        game: noxmera_core::game::GameLauncher,
        component: Component,
        cx: &mut Context<Self>,
    ) -> Self {
        let live = cx.new(|_| {
            crate::sync::live::LiveToggle::new(paths.clone(), crate::sync::live::recipe(component))
        });
        let store = SettingsStore::new(paths, component);
        let mut this = Self {
            focus: cx.focus_handle(),
            zones: crate::sync::layout::Zones::new(cx),
            live,
            dialog_focus: cx.focus_handle(),
            store,
            game,
            component,
            profile: Profile::defaults(component),
            fields: core::definitions()
                .iter()
                .filter(|d| d.component == component)
                .collect(),
            inputs: BTreeMap::new(),
            category: "general".into(),
            scroll: UniformListScrollHandle::new(),
            apply_existing: false,
            busy: false,
            progress: None,
            progress_leaving: Default::default(),
            message: None,
            task: None,
            editing: None,
            editing_leaving: Default::default(),
            recording: None,
            restore_focus: false,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            capture: None,
            capture_task: None,
        };
        this.set_profile(Profile::defaults(component), cx);
        let store = this.store.clone();
        this.load(
            move || {
                Ok(store
                    .load()?
                    .unwrap_or_else(|| Profile::defaults(component)))
            },
            cx,
        );
        this
    }
    fn set_profile(&mut self, mut profile: Profile, cx: &mut Context<Self>) {
        if !self.fields.iter().any(|d| d.category == self.category) {
            self.category = self
                .fields
                .first()
                .expect("recipe definitions")
                .category
                .clone();
        }
        self.inputs.clear();
        for (index, d) in self.fields.iter().enumerate() {
            let value = profile
                .values
                .entry(d.key.clone())
                .or_insert_with(|| d.default.clone());
            if matches!(d.kind, Kind::Integer | Kind::Number) {
                self.inputs.insert(
                    index,
                    cx.new(|cx| {
                        let mut input = TextInput::new(d.label.clone(), 32, cx);
                        input.set_value(&value.to_string(), cx);
                        input
                    }),
                );
            }
        }
        self.profile = profile;
        cx.notify();
    }
    fn load(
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
                    Ok(p) => this.set_profile(p, cx),
                    Err(e) => this.message = Some(message(cx, &e)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editing.is_some() {
            return;
        }
        self.busy = true;
        self.message = None;
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(cx, "Load configuration", "Cargar configuración").into()),
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.restore_focus = true;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let store = this.store.clone();
                            this.load(move || store.import(&path), cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.message = Some(tr(
                            cx,
                            "Could not open configuration",
                            "No se pudo abrir la configuración",
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editing.is_some() {
            return;
        }
        let mut profile = self.profile.clone();
        for (index, input) in &self.inputs {
            let d = self.fields[*index];
            let v = serde_json::from_str::<Value>(input.read(cx).value().trim());
            match v {
                Ok(v) if d.valid(&v) => {
                    profile.values.insert(d.key.clone(), v);
                }
                _ => {
                    self.message = Some(format!(
                        "{}: {}",
                        label(d, cx),
                        tr(cx, "Invalid number", "Número inválido")
                    ));
                    cx.notify();
                    return;
                }
            }
        }
        if let Err(e) = profile.validate() {
            self.message = Some(message(cx, &e));
            cx.notify();
            return;
        }
        let (store, game, apply) = (self.store.clone(), self.game.clone(), self.apply_existing);
        let (sender, mut receiver) = tokio::sync::watch::channel(ApplyProgress::default());
        self.busy = true;
        self.message = None;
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
            Ok::<_, String>((profile, report))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while receiver.changed().await.is_ok() {
                let progress = receiver.borrow_and_update().clone();
                let shown = this.update(cx, |this, cx| {
                    this.progress = Some(progress);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.progress = None;
                this.apply_existing = false;
                this.message = Some(match result {
                    Ok((profile, report)) => {
                        this.profile = profile;
                        saved_message(report.as_ref(), cx)
                    }
                    Err(error) => message(cx, &error),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.profile.values[&self.fields[index].key].clone();
        let mut numbers = vec![];
        if self.fields[index].kind == Kind::Integers {
            for v in value.as_array().unwrap() {
                numbers.push(cx.new(|cx| {
                    let mut input = TextInput::new("", 12, cx);
                    input.set_value(&v.to_string(), cx);
                    input
                }));
            }
        }
        if self.fields[index].kind == Kind::Panels {
            for v in value.as_array().unwrap() {
                numbers.push(cx.new(|cx| {
                    let mut input = TextInput::new("", 4, cx);
                    input.set_value(&v["rows"].to_string(), cx);
                    input
                }));
            }
        }
        self.editing = Some(Edit {
            index,
            value,
            numbers,
        });
        self.message = None;
        self.dialog_focus.focus(window, cx);
        cx.notify();
    }
    fn stop_recording(&mut self) {
        self.recording = None;
        self.capture_task = None;
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            self.capture = None;
        }
    }
    fn close_edit(&mut self, cx: &mut Context<Self>) {
        self.stop_recording();
        self.editing = None;
        self.restore_focus = true;
        cx.notify();
    }
    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        let d = self.fields[edit.index];
        let mut value = edit.value.clone();
        for (index, input) in edit.numbers.iter().enumerate() {
            let Ok(number) = input.read(cx).value().trim().parse::<i64>() else {
                self.message = Some(tr(cx, "Invalid number", "Número inválido"));
                cx.notify();
                return;
            };
            if d.kind == Kind::Panels {
                value[index]["rows"] = number.into();
            } else {
                value[index] = number.into();
            }
        }
        if !d.valid(&value) {
            self.message = Some(tr(
                cx,
                "Invalid setting or repeated entries",
                "Valor inválido o entradas repetidas",
            ));
            cx.notify();
            return;
        }
        let mut profile = self.profile.clone();
        profile.values.insert(d.key.clone(), value);
        if let Err(e) = profile.validate() {
            self.message = Some(message(cx, &e));
            cx.notify();
            return;
        }
        self.profile = profile;
        self.message = None;
        self.close_edit(cx);
    }
    /// The key pressed while recording; the modifiers keep their own buttons.
    fn captured(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        let row = self.recording.take();
        self.capture_task = None;
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            self.capture = None;
        }
        if let (Some(row), Some(key), Some(edit)) = (row, key, self.editing.as_mut()) {
            let old = edit.value[row].as_str().unwrap_or("");
            let prefix = old
                .split_ascii_whitespace()
                .filter(|s| ["ctrl", "alt", "shift"].contains(s))
                .collect::<Vec<_>>()
                .join(" ");
            edit.value[row] = format!(
                "{}{}{}",
                prefix,
                if prefix.is_empty() { "" } else { " " },
                key
            )
            .into();
        }
        cx.notify();
    }
    fn record(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        self.recording = Some(index);
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if let Some((capture, receiver)) =
            crate::ui::key_capture::Capture::start(window, &Default::default())
        {
            self.capture = Some(capture);
            self.capture_task = Some(cx.spawn(async move |this, cx| {
                let key = match receiver.await {
                    Ok(crate::ui::key_capture::Captured::Key(key)) => Some(key),
                    _ => None,
                };
                let _ = this.update(cx, |this, cx| this.captured(key, cx));
            }));
        }
        let _ = window;
        cx.notify();
    }
    /// Turns Ctrl, Alt or Shift on or off in a shortcut, always written in that order.
    fn change_modifier(&mut self, row: usize, modifier: &str, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.editing {
            let parts: Vec<_> = edit.value[row]
                .as_str()
                .unwrap()
                .split_ascii_whitespace()
                .collect();
            let key = parts.last().unwrap().to_string();
            let mut selected: Vec<_> = parts[..parts.len() - 1]
                .iter()
                .map(|v| v.to_string())
                .collect();
            if selected.iter().any(|m| m == modifier) {
                selected.retain(|m| m != modifier);
            } else {
                selected.push(modifier.into());
            }
            let prefix = ["ctrl", "alt", "shift"]
                .into_iter()
                .filter(|m| selected.iter().any(|v| v == m))
                .collect::<Vec<_>>()
                .join(" ");
            edit.value[row] = format!(
                "{}{}{}",
                prefix,
                if prefix.is_empty() { "" } else { " " },
                key
            )
            .into();
        }
        cx.notify();
    }
    fn row(&self, index: usize, cx: &mut Context<Self>) -> gpui::Div {
        let d = self.fields[index];
        let value = &self.profile.values[&d.key];
        let mut row =
            crate::sync::layout::row().child(crate::sync::layout::label(label(d, cx).to_string()));
        match d.kind {
            Kind::Bool => {
                row = row.child(
                    checkbox(
                        ("recipe-bool", index),
                        "",
                        value.as_bool().unwrap(),
                        self.busy,
                        move |this, _, cx| {
                            let key = this.fields[index].key.clone();
                            let v = this.profile.values[&key].as_bool().unwrap();
                            this.profile.values.insert(key, (!v).into());
                            cx.notify();
                        },
                        cx,
                    )
                    .aria_label(label(d, cx).to_string())
                    .w(px(crate::sync::layout::CONTROL_WIDTH)),
                )
            }
            Kind::Integer | Kind::Number => {
                row = row.child(
                    div()
                        .w(px(crate::sync::layout::CONTROL_WIDTH))
                        .child(self.inputs[&index].clone()),
                )
            }
            Kind::Choice => {
                row = row.child(
                    button(
                        ("recipe-choice", index),
                        choice(cx, value.as_str().unwrap()),
                        self.busy,
                        move |this, _, cx| {
                            let d = this.fields[index];
                            let at = d
                                .choices
                                .iter()
                                .position(|c| {
                                    Some(c.as_str()) == this.profile.values[&d.key].as_str()
                                })
                                .unwrap_or(0);
                            this.profile.values.insert(
                                d.key.clone(),
                                d.choices[(at + 1) % d.choices.len()].clone().into(),
                            );
                            cx.notify();
                        },
                        cx,
                    )
                    .w(px(crate::sync::layout::CONTROL_WIDTH))
                    .overflow_hidden()
                    .text_ellipsis(),
                )
            }
            _ => {
                let summary = match d.kind {
                    Kind::Keys => value
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| binding_label(cx, v.as_str().unwrap()))
                        .collect::<Vec<_>>()
                        .join(", "),
                    Kind::Integers | Kind::Alignment => value
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .map(|v| choice(cx, v))
                                .unwrap_or_else(|| v.to_string())
                        })
                        .collect::<Vec<_>>()
                        .join(" | "),
                    _ => {
                        let n = value.as_array().unwrap().len();
                        if n == 0 {
                            tr(cx, "None", "Ninguno")
                        } else {
                            tr(cx, &format!("{n} entries…"), &format!("{n} entradas…"))
                        }
                    }
                };
                row = row.child(
                    button(
                        ("recipe-edit", index),
                        summary,
                        self.busy,
                        move |this, window, cx| this.edit(index, window, cx),
                        cx,
                    )
                    .w(px(crate::sync::layout::CONTROL_WIDTH))
                    .overflow_hidden()
                    .text_ellipsis(),
                );
            }
        }
        row
    }
    fn dialog(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(edit) = &self.editing else {
            return div().into_any_element();
        };
        let d = self.fields[edit.index];
        let p = theme::palette(cx);
        let values = edit.value.as_array().unwrap();
        let mut rows = div()
            .id("recipe-edit-rows")
            .max_h(px(360.))
            .flex_shrink_0()
            .overflow_y_scroll()
            .with_scrollbars()
            .flex()
            .flex_col()
            .gap_2();
        for (index, value) in values.iter().enumerate() {
            let mut row = div().flex().items_center().gap_2().w_full();
            match d.kind {
                Kind::Integers => {
                    let heading = d.labels.get(index).map(String::as_str).unwrap_or("");
                    row = row
                        .child(crate::sync::layout::label(match heading {
                            "Columns" => tr(cx, heading, "Columnas"),
                            "Rows" => tr(cx, heading, "Filas"),
                            other => choice(cx, other),
                        }))
                        .child(div().w(px(138.)).child(edit.numbers[index].clone()));
                }
                Kind::Alignment => {
                    let choices = if index == 0 {
                        ["left", "center", "right"]
                    } else {
                        ["top", "center", "bottom"]
                    };
                    row = row
                        .child(crate::sync::layout::label(if index == 0 {
                            tr(cx, "Horizontal", "Horizontal")
                        } else {
                            tr(cx, "Vertical", "Vertical")
                        }))
                        .child(
                            button(
                                ("recipe-align", index),
                                choice(cx, value.as_str().unwrap()),
                                false,
                                move |this, _, cx| {
                                    if let Some(edit) = &mut this.editing {
                                        let at = choices
                                            .iter()
                                            .position(|c| Some(*c) == edit.value[index].as_str())
                                            .unwrap_or(0);
                                        edit.value[index] = choices[(at + 1) % 3].into();
                                    }
                                    cx.notify();
                                },
                                cx,
                            )
                            .w(px(138.)),
                        );
                }
                Kind::Keys => {
                    if d.modifiers {
                        for modifier in ["ctrl", "alt", "shift"] {
                            let checked = value
                                .as_str()
                                .unwrap()
                                .split_ascii_whitespace()
                                .any(|v| v == modifier);
                            let id = match modifier {
                                "ctrl" => "recipe-ctrl",
                                "alt" => "recipe-alt",
                                _ => "recipe-shift",
                            };
                            row = row.child(checkbox(
                                (id, index),
                                modifier,
                                checked,
                                self.recording.is_some(),
                                move |this, _, cx| this.change_modifier(index, modifier, cx),
                                cx,
                            ));
                        }
                    }
                    row = row.child(
                        button(
                            ("recipe-key", index),
                            if self.recording == Some(index) {
                                tr(cx, "Press a key…", "Pulsa una tecla…")
                            } else {
                                binding_label(cx, value.as_str().unwrap())
                            },
                            false,
                            move |this, window, cx| this.record(index, window, cx),
                            cx,
                        )
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis(),
                    );
                }
                Kind::List | Kind::Panels => {
                    let options = if d.kind == Kind::List {
                        d.choices.iter().map(String::as_str).collect::<Vec<_>>()
                    } else {
                        core::SIDEBARS.to_vec()
                    };
                    let current = if d.kind == Kind::Panels {
                        value["page"].as_str().unwrap()
                    } else {
                        value.as_str().unwrap()
                    };
                    row = row.child(
                        button(
                            ("recipe-list-choice", index),
                            choice(cx, current),
                            false,
                            move |this, _, cx| {
                                if let Some(edit) = &mut this.editing {
                                    let panel = this.fields[edit.index].kind == Kind::Panels;
                                    let old = if panel {
                                        edit.value[index]["page"].as_str()
                                    } else {
                                        edit.value[index].as_str()
                                    };
                                    let at =
                                        options.iter().position(|c| Some(*c) == old).unwrap_or(0);
                                    let next = options[(at + 1) % options.len()];
                                    if panel {
                                        edit.value[index]["page"] = next.into();
                                    } else {
                                        edit.value[index] = next.into();
                                    }
                                }
                                cx.notify();
                            },
                            cx,
                        )
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis(),
                    );
                    if d.kind == Kind::Panels {
                        row = row.child(div().w(px(60.)).child(edit.numbers[index].clone()));
                    }
                    for (direction, symbol) in [(-1, "↑"), (1, "↓")] {
                        let disabled = if direction < 0 {
                            index == 0
                        } else {
                            index + 1 == values.len()
                        };
                        let id = if direction < 0 {
                            "recipe-up"
                        } else {
                            "recipe-down"
                        };
                        row = row.child(button(
                            (id, index),
                            symbol,
                            disabled,
                            move |this, _, cx| {
                                if let Some(edit) = &mut this.editing {
                                    let to = (index as isize + direction) as usize;
                                    edit.value.as_array_mut().unwrap().swap(index, to);
                                    if !edit.numbers.is_empty() {
                                        edit.numbers.swap(index, to);
                                    }
                                }
                                cx.notify();
                            },
                            cx,
                        ));
                    }
                }
                _ => {}
            }
            if matches!(d.kind, Kind::Keys | Kind::List | Kind::Panels) {
                row = row.child(button(
                    ("recipe-remove", index),
                    "×",
                    self.recording.is_some(),
                    move |this, _, cx| {
                        if let Some(edit) = &mut this.editing {
                            edit.value.as_array_mut().unwrap().remove(index);
                            if !edit.numbers.is_empty() {
                                edit.numbers.remove(index);
                            }
                            if this.fields[edit.index].kind == Kind::Keys
                                && edit.value.as_array().unwrap().is_empty()
                            {
                                edit.value = json!(["key.keyboard.unknown"]);
                            }
                        }
                        cx.notify();
                    },
                    cx,
                ));
            }
            rows = rows.child(row);
        }
        if matches!(d.kind, Kind::List | Kind::Panels)
            || (d.kind == Kind::Keys && d.max.unwrap_or(1.) > 1.)
        {
            let max = if d.kind == Kind::Keys {
                d.max.unwrap_or(1.) as usize
            } else if d.kind == Kind::List {
                d.choices.len()
            } else {
                core::SIDEBARS.len()
            };
            rows = rows.child(button(
                "recipe-add",
                tr(cx, "Add", "Añadir"),
                values.len() >= max || self.recording.is_some(),
                |this, _, cx| {
                    if let Some(edit) = &mut this.editing {
                        let d = this.fields[edit.index];
                        let values = edit.value.as_array_mut().unwrap();
                        match d.kind {
                            Kind::Keys => values.push("key.keyboard.unknown".into()),
                            Kind::List => {
                                if let Some(next) = d.choices.iter().find(|c| {
                                    !values.iter().any(|v| v.as_str() == Some(c.as_str()))
                                }) {
                                    values.push(next.clone().into());
                                }
                            }
                            Kind::Panels => {
                                if let Some(next) = core::SIDEBARS.iter().find(|c| {
                                    !values.iter().any(|v| v["page"].as_str() == Some(**c))
                                }) {
                                    values.push(json!({"page":next,"rows":1}));
                                    edit.numbers.push(cx.new(|cx| {
                                        let mut input = TextInput::new("", 4, cx);
                                        input.set_value("1", cx);
                                        input
                                    }));
                                }
                            }
                            _ => {}
                        }
                    }
                    cx.notify();
                },
                cx,
            ));
        }
        crate::ui::closing::deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if this.recording.is_some() {
                        this.captured(Some(crate::ui::key_capture::mouse_key(event.button)), cx);
                        cx.stop_propagation();
                    }
                }))
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .child(crate::ui::panels::modal_dim(cx))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(crate::ui::motion::dialog(
                    div()
                        .id("recipe-edit-dialog")
                        .debug_selector(|| "recipe-edit-dialog".into())
                        .track_focus(&self.dialog_focus)
                        .w(px(560.))
                        .max_w_full()
                        .max_h((window.viewport_size().height - px(32.)).max(px(160.)))
                        .overflow_y_scroll()
                        .with_scrollbars()
                        .p_4()
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.border))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(label(d, cx).to_string())
                        .when(d.kind == Kind::Keys && d.modifiers, |body| {
                            body.child(div().text_size(crate::ui::typography::xs()).child(tr(
                                cx,
                                "Select modifiers, then click a key to record it.",
                                "Elige los modificadores y pulsa la tecla que quieras cambiar.",
                            )))
                        })
                        .child(rows)
                        .children(
                            self.message
                                .clone()
                                .map(|m| div().text_size(crate::ui::typography::sm()).child(m)),
                        )
                        .child(
                            crate::sync::layout::footer()
                                .child(div().flex_1())
                                .child(button(
                                    "recipe-edit-cancel",
                                    tr(cx, "Cancel", "Cancelar"),
                                    false,
                                    |this, _, cx| this.close_edit(cx),
                                    cx,
                                ))
                                .child(button(
                                    "recipe-edit-confirm",
                                    tr(cx, "Confirm", "Confirmar"),
                                    self.recording.is_some(),
                                    |this, _, cx| this.commit_edit(cx),
                                    cx,
                                )),
                        ),
                    cx,
                )),
        )
        .with_priority(10)
        .into_any_element()
    }
}
impl Render for RecipeSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.editing.is_some() {
            if !self.dialog_focus.contains_focused(window, cx)
                && window.focused(cx) != Some(self.dialog_focus.clone())
            {
                self.dialog_focus.focus(window, cx);
            }
        } else if self.restore_focus {
            self.restore_focus = false;
            self.focus.focus(window, cx);
        } else if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let p = theme::palette(cx);
        let shown: Vec<(&'static str, usize)> = [
            "general",
            "appearance",
            "search",
            "recipes",
            "favorites",
            "history",
            "sidebars",
            "keys",
            "advanced",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, k)| (k, i))
        .filter(|(key, _)| self.fields.iter().any(|d| d.category == *key))
        .collect();
        let keys: Vec<&'static str> = shown.iter().map(|(key, _)| *key).collect();
        let ring = self.zones.ring(window);
        let mut tabs = self.zones.tabs(
            crate::sync::layout::tab_strip(cx),
            keys.iter()
                .position(|key| self.category == *key)
                .unwrap_or(0),
            keys.len(),
            move |this: &mut Self, index, _, cx| {
                if !this.busy && this.editing.is_none() {
                    this.category = keys[index].into();
                    this.scroll = UniformListScrollHandle::new();
                }
                cx.notify();
            },
            cx,
        );
        for (key, index) in shown {
            let tab = crate::sync::layout::tab(
                ("recipe-tab", index),
                category(cx, key),
                self.category == key,
                self.busy || self.editing.is_some(),
                move |this, _, cx| {
                    this.category = key.into();
                    this.scroll = UniformListScrollHandle::new();
                    cx.notify();
                },
                cx,
            );
            tabs = tabs.child(crate::ui::panels::tab_ring(
                tab,
                self.category == key,
                ring,
                cx,
            ));
        }
        let rows: Vec<_> = self
            .fields
            .iter()
            .enumerate()
            .filter(|(_, d)| d.category == self.category)
            .map(|(i, _)| i)
            .collect();
        let mut body = crate::sync::layout::body("recipe-settings", &self.focus, cx)
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                if this.recording.is_some() {
                    this.stop_recording();
                    cx.notify();
                } else if this.editing.is_some() {
                    this.close_edit(cx);
                } else if !this.busy {
                    window.remove_window();
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusNext, window, cx| {
                if this.recording.is_some() {
                    this.captured(Some("key.keyboard.tab".into()), cx);
                } else {
                    crate::ui::zone::focus_next(window, cx);
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPrevious, window, cx| {
                if this.recording.is_some() {
                    this.captured(Some("key.keyboard.tab".into()), cx);
                } else {
                    crate::ui::zone::focus_previous(window, cx);
                }
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.busy {
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" {
                    if this.recording.is_some() {
                        this.stop_recording();
                        cx.notify();
                        cx.stop_propagation();
                    } else if this.editing.is_some() {
                        this.close_edit(cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                if this.recording.is_some()
                    && let Some(key) = crate::ui::key_capture::keyboard_key(&event.keystroke.key)
                {
                    this.captured(Some(key), cx);
                    cx.stop_propagation();
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if this.busy {
                    cx.stop_propagation();
                } else if this.recording.is_some() {
                    this.captured(Some(crate::ui::key_capture::mouse_key(event.button)), cx);
                    cx.stop_propagation();
                }
            }))
            .child(crate::sync::layout::header(cx))
            .child(self.zones.options(crate::sync::live::options(
                crate::sync::live::hinted(
                    checkbox(
                        "recipe-inherit",
                        crate::i18n::text(cx, "Apply to new instances"),
                        self.profile.enabled,
                        self.busy,
                        |this, _, cx| {
                            this.profile.enabled = !this.profile.enabled;
                            cx.notify();
                        },
                        cx,
                    ),
                    crate::sync::live::new_hint(cx),
                ),
                crate::sync::live::hinted(
                    checkbox(
                        "recipe-existing",
                        tr(
                            cx,
                            "Apply to existing instances when saving",
                            "Aplicar a instancias existentes al guardar",
                        ),
                        self.apply_existing,
                        self.busy,
                        |this, _, cx| {
                            this.apply_existing = !this.apply_existing;
                            cx.notify();
                        },
                        cx,
                    ),
                    crate::sync::live::existing_hint(cx),
                ),
                self.live.clone(),
            )))
            .child(crate::sync::layout::tabbed(
                tabs,
                gpui::SharedString::from(self.category.clone()),
                self.zones
                    .list(
                        gpui::uniform_list(
                            "recipe-settings-rows",
                            rows.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|i| this.row(rows[i], cx)).collect()
                            }),
                        ),
                        &self.scroll,
                        self.recording.is_some(),
                    )
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .border_1()
                    .border_t_0()
                    .border_color(rgb(p.border))
                    .bg(rgb(p.panel))
                    .with_tracked_scrollbars(&self.scroll),
                cx,
            ))
            .children(
                self.message
                    .clone()
                    .filter(|_| self.editing.is_none())
                    .map(|m| div().text_size(crate::ui::typography::sm()).child(m)),
            )
            .child(
                crate::sync::layout::footer()
                    .child(
                        crate::sync::layout::footer_zone(&self.zones.footer)
                            .child(button(
                                "recipe-import",
                                crate::i18n::localized_format!(
                                    cx,
                                    "Load {} config",
                                    "Cargar configuración de {}",
                                    self.component.name()
                                ),
                                self.busy,
                                |this, _, cx| this.import(cx),
                                cx,
                            ))
                            .child(button(
                                "recipe-defaults",
                                crate::i18n::text(cx, "Defaults"),
                                self.busy || self.editing.is_some(),
                                |this, _, cx| {
                                    this.message = None;
                                    this.set_profile(Profile::defaults(this.component), cx);
                                },
                                cx,
                            )),
                    )
                    .child(div().flex_1())
                    .child(crate::sync::layout::save(
                        "recipe-save",
                        self.busy,
                        |this, _, cx| this.save(cx),
                        cx,
                    )),
            );
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(editing, editing_leaving),
            cx,
        );
        if self.editing.is_some() {
            body = body.child(self.dialog(window, cx));
        }
        crate::ui::closing::end(self, fading);
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(progress, progress_leaving),
            cx,
        );
        if let Some(progress) = &self.progress {
            body = body.child(crate::sync::layout::apply_progress(
                progress.completed,
                progress.total,
                &progress.instance,
                cx,
            ));
        }
        crate::ui::closing::end(self, fading);
        crate::platform::window_frame(
            crate::i18n::text(cx, format!("{} Settings", self.component.name())),
            None,
            body,
            window,
            cx,
        )
    }
}
impl Focusable for RecipeSettings {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
