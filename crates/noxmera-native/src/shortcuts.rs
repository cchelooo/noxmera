//! Configurable shortcuts at runtime: binds the actions from
//! `noxmera_core::shortcuts`, applies changes immediately (a later binding wins in
//! GPUI and `NoAction` turns the old key off) and formats keys for people.
use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, NoAction};
use noxmera_core::shortcuts::{self, Definition, ShortcutStore};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

pub struct ShortcutState {
    store: ShortcutStore,
    pub changes: BTreeMap<String, String>,
    /// (key, context) bound during this session, to turn them off when moved.
    bound: HashSet<(String, Option<&'static str>)>,
}
impl Global for ShortcutState {}

/// Keys the app uses outside the configurable list (shown read-only).
pub const FIXED: [(&str, &str, &str); 9] = [
    (
        "secondary-c / secondary-x / secondary-v",
        "Copy, cut and paste text",
        "Copiar, cortar y pegar texto",
    ),
    (
        "secondary-z / secondary-y",
        "Undo and redo text",
        "Deshacer y rehacer texto",
    ),
    (
        "secondary-backspace / secondary-delete",
        "Delete a whole word",
        "Borrar una palabra entera",
    ),
    (
        "secondary-a",
        "Select all (text or list)",
        "Seleccionar todo (texto o lista)",
    ),
    (
        "delete",
        "Delete the selected list items",
        "Borrar lo seleccionado en una lista",
    ),
    (
        "tab / shift-tab",
        "Move between controls",
        "Moverse entre controles",
    ),
    ("enter", "Confirm a dialog", "Confirmar un diálogo"),
    (
        "escape",
        "Close a dialog or menu",
        "Cerrar un diálogo o menú",
    ),
    (
        "up / down",
        "Move in lists and the search",
        "Moverse en listas y en el buscador",
    ),
];

/// Normalized fixed keys a configurable shortcut may not take.
fn reserved() -> Vec<(String, &'static str, &'static str)> {
    FIXED
        .iter()
        .flat_map(|(keys, english, spanish)| {
            keys.split(" / ")
                .map(move |key| (normalize(key), *english, *spanish))
        })
        .collect()
}

/// "secondary" is Cmd on macOS and Ctrl elsewhere; compare keys after this.
pub fn normalize(key: &str) -> String {
    let platform = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    key.split('-')
        .map(|part| if part == "secondary" { platform } else { part })
        .collect::<Vec<_>>()
        .join("-")
}

/// "secondary-shift-k" → "Ctrl+Shift+K" (Cmd on macOS).
pub fn display(key: &str, english: bool) -> String {
    key.split(" / ")
        .map(|single| {
            normalize(single)
                .split('-')
                .map(|part| match part {
                    "ctrl" => "Ctrl".to_owned(),
                    "alt" => "Alt".to_owned(),
                    "shift" if english => "Shift".to_owned(),
                    "shift" => "Mayús".to_owned(),
                    "cmd" if cfg!(target_os = "macos") => "Cmd".to_owned(),
                    "cmd" => "Win".to_owned(),
                    "fn" => "Fn".to_owned(),
                    "enter" => "Enter".to_owned(),
                    "escape" => "Esc".to_owned(),
                    "space" if english => "Space".to_owned(),
                    "space" => "Espacio".to_owned(),
                    "backspace" if english => "Backspace".to_owned(),
                    "backspace" => "Retroceso".to_owned(),
                    "delete" if english => "Delete".to_owned(),
                    "delete" => "Supr".to_owned(),
                    "tab" => "Tab".to_owned(),
                    "up" => "↑".to_owned(),
                    "down" => "↓".to_owned(),
                    "left" => "←".to_owned(),
                    "right" => "→".to_owned(),
                    other => other.to_uppercase(),
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// The key a pressed keystroke stands for, in the stored syntax.
pub fn from_keystroke(keystroke: &Keystroke) -> String {
    let modifiers = &keystroke.modifiers;
    let mut parts = Vec::new();
    for (on, name) in [
        (modifiers.control, "ctrl"),
        (modifiers.alt, "alt"),
        (modifiers.shift, "shift"),
        (modifiers.platform, "cmd"),
    ] {
        if on {
            parts.push(name);
        }
    }
    let key = keystroke.key.to_ascii_lowercase();
    parts.push(&key);
    parts.join("-")
}

fn binding(definition: &Definition, key: &str, cx: &App) -> Option<KeyBinding> {
    // Keys GPUI cannot parse are skipped (`load` rejects them).
    let action: Box<dyn Action> = match definition.id {
        "open_spotlight" => Box::new(crate::OpenSpotlight),
        "show_shortcuts" => Box::new(crate::ShowShortcuts),
        "close_window" => Box::new(crate::CloseWindow),
        "focus_search" => Box::new(crate::ui::list_search::FocusSearch),
        "new_instance" => Box::new(crate::NewInstance),
        "open_settings" => Box::new(crate::OpenSettings),
        "open_import" => Box::new(crate::OpenImport),
        "reload_library" => Box::new(crate::ReloadLibrary),
        "launch_instance" => Box::new(crate::LaunchInstance),
        "edit_instance" => Box::new(crate::EditInstance),
        "go_instances" => Box::new(crate::GoInstances),
        "go_skins" => Box::new(crate::GoSkins),
        "go_modrinth" => Box::new(crate::GoModrinth),
        "go_curseforge" => Box::new(crate::GoCurseForge),
        "go_global" => Box::new(crate::GoGlobal),
        "go_import" => Box::new(crate::GoImport),
        "go_sync" => Box::new(crate::GoSync),
        _ => return None,
    };
    load(key, action, definition.context, cx)
}

/// A fixed key that may use `secondary-` (Ctrl, or Cmd on macOS), which
/// `KeyBinding::new` no longer resolves.
pub fn fixed<A: Action>(
    key: &'static str,
    action: A,
    context: Option<&str>,
    cx: &App,
) -> KeyBinding {
    load(key, Box::new(action), context, cx).unwrap_or_else(|| panic!("invalid fixed key {key}"))
}

/// A binding for a key typed at runtime (`KeyBinding::new` only takes static keys).
fn load(key: &str, action: Box<dyn Action>, context: Option<&str>, cx: &App) -> Option<KeyBinding> {
    let predicate = match context {
        Some(context) => Some(Rc::new(KeyBindingContextPredicate::parse(context).ok()?)),
        None => None,
    };
    KeyBinding::load(key, action, predicate, false, None, cx).ok()
}

/// Esc closes a secondary window, like Ctrl+Q. Menus, selects and dialogs inside
/// handle Esc first and stop it, so only an unhandled Esc reaches the window.
pub fn close_on_escape(event: &gpui::KeyDownEvent, window: &mut gpui::Window, cx: &mut App) {
    if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
        window.remove_window();
        cx.stop_propagation();
    }
}

/// Bind every configurable shortcut; keys no longer used are turned off.
fn apply(cx: &mut App) {
    let Some(state) = cx.try_global::<ShortcutState>() else {
        return;
    };
    let effective = shortcuts::effective(&state.changes);
    let used: HashSet<(String, Option<&'static str>)> = effective
        .iter()
        .map(|(definition, key)| (normalize(key), definition.context))
        .collect();
    let mut previous = state.bound.clone();
    previous.extend(
        shortcuts::DEFINITIONS
            .iter()
            .map(|d| (normalize(d.default), d.context)),
    );
    let mut bindings = Vec::new();
    for (key, context) in previous.iter().filter(|entry| !used.contains(*entry)) {
        if let Some(binding) = load(key, Box::new(NoAction), *context, cx) {
            bindings.push(binding);
        }
    }
    for (definition, key) in &effective {
        if let Some(binding) = binding(definition, key, cx) {
            bindings.push(binding);
        }
    }
    cx.bind_keys(bindings);
    cx.global_mut::<ShortcutState>().bound = used;
}

/// The key a configurable shortcut has now, as the person reads it ("Cmd+Enter").
pub fn shown(id: &str, english: bool, cx: &App) -> Option<String> {
    let changes = cx
        .try_global::<ShortcutState>()
        .map(|state| state.changes.clone())
        .unwrap_or_default();
    shortcuts::effective(&changes)
        .into_iter()
        .find(|(definition, _)| definition.id == id)
        .map(|(_, key)| display(&key, english))
}

/// Load the saved shortcuts and bind them (startup).
pub fn init(paths: &noxmera_core::LauncherPaths, cx: &mut App) {
    let store = ShortcutStore::new(paths);
    let changes = store.load();
    cx.set_global(ShortcutState {
        store,
        changes,
        bound: HashSet::new(),
    });
    apply(cx);
}

/// Who already uses `key` (another configurable shortcut or a fixed one).
pub fn conflict(id: &str, key: &str, cx: &App) -> Option<String> {
    let english = crate::i18n::is_english(cx);
    let wanted = normalize(key);
    let state = cx.try_global::<ShortcutState>()?;
    let context = shortcuts::DEFINITIONS.iter().find(|d| d.id == id)?.context;
    for (definition, other) in shortcuts::effective(&state.changes) {
        if definition.id != id && normalize(&other) == wanted && definition.context == context {
            return Some(
                if english {
                    definition.english
                } else {
                    definition.spanish
                }
                .to_owned(),
            );
        }
    }
    reserved()
        .into_iter()
        .find(|(fixed, _, _)| *fixed == wanted)
        .map(|(_, english_label, spanish)| if english { english_label } else { spanish }.to_owned())
}

/// Change one shortcut (`None` restores its default), save and apply it now.
pub fn set(id: &str, key: Option<String>, cx: &mut App) -> Result<(), String> {
    let mut changes = cx
        .try_global::<ShortcutState>()
        .ok_or("Atajos no disponibles")?
        .changes
        .clone();
    let default = shortcuts::DEFINITIONS
        .iter()
        .find(|d| d.id == id)
        .ok_or("Atajo desconocido")?
        .default;
    match key {
        Some(key) if normalize(&key) != normalize(default) => {
            shortcuts::validate(&key)?;
            changes.insert(id.to_owned(), key);
        }
        _ => {
            changes.remove(id);
        }
    }
    cx.global::<ShortcutState>().store.save(&changes)?;
    cx.global_mut::<ShortcutState>().changes = changes;
    apply(cx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_like_people_write_them() {
        assert_eq!(
            display("secondary-shift-k", true),
            if cfg!(target_os = "macos") {
                "Cmd+Shift+K"
            } else {
                "Ctrl+Shift+K"
            }
        );
        assert_eq!(display("ctrl-enter", false), "Ctrl+Enter");
        assert_eq!(display("delete", false), "Supr");
        assert_eq!(display("tab / shift-tab", false), "Tab / Mayús+Tab");
        assert_eq!(display("f5", true), "F5");
    }

    #[test]
    fn keystrokes_become_stored_keys() {
        let keystroke = Keystroke::parse("ctrl-shift-j").unwrap();
        assert_eq!(from_keystroke(&keystroke), "ctrl-shift-j");
        assert_eq!(
            from_keystroke(&Keystroke::parse("alt-f4").unwrap()),
            "alt-f4"
        );
    }

    #[gpui::test]
    fn changes_conflicts_and_resets(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
            init(&noxmera_core::LauncherPaths::new(root.path()), cx);
            if !cfg!(target_os = "macos") {
                assert!(
                    conflict("open_spotlight", "ctrl-q", cx).is_some(),
                    "close window uses it"
                );
                assert!(
                    conflict("open_spotlight", "ctrl-c", cx).is_some(),
                    "copy is fixed"
                );
                assert!(conflict("open_spotlight", "ctrl-j", cx).is_none());
                // Same key in another context (lists) is fine.
                assert!(conflict("focus_search", "ctrl-q", cx).is_none());
            }
            set("open_spotlight", Some("ctrl-j".into()), cx).unwrap();
            assert_eq!(
                cx.global::<ShortcutState>().changes["open_spotlight"],
                "ctrl-j"
            );
            assert!(set("open_spotlight", Some("j".into()), cx).is_err());
            set("open_spotlight", None, cx).unwrap();
            assert!(cx.global::<ShortcutState>().changes.is_empty());
        });
        let saved = std::fs::read_to_string(root.path().join("shortcuts.json")).unwrap();
        assert_eq!(saved.trim(), "{}");
    }
}
