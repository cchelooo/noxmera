//! Configurable keyboard shortcuts. Only changes from the defaults are stored
//! (`<data>/shortcuts.json`), so new shortcuts added later just appear with their
//! default key. Keys use GPUI's syntax: modifiers and a key joined by "-"
//! ("secondary-k" is Ctrl+K on Windows/Linux and Cmd+K on macOS).
use std::{collections::BTreeMap, path::PathBuf};

const FILE: &str = "shortcuts.json";
const LIMIT: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Definition {
    pub id: &'static str,
    pub default: &'static str,
    /// GPUI key context the binding lives in; `None` is the whole app.
    pub context: Option<&'static str>,
    pub english: &'static str,
    pub spanish: &'static str,
}

/// Shortcuts a user can change. Add new ones here; they appear in the
/// shortcuts window with their default key.
pub const DEFINITIONS: [Definition; 17] = [
    Definition {
        id: "open_spotlight",
        default: "secondary-k",
        context: None,
        english: "Open the search (pages, settings, instances, catalog)",
        spanish: "Abrir el buscador (páginas, ajustes, instancias, catálogo)",
    },
    Definition {
        id: "show_shortcuts",
        default: "secondary-enter",
        context: None,
        english: "Show and change keyboard shortcuts",
        spanish: "Ver y cambiar los atajos de teclado",
    },
    Definition {
        id: "close_window",
        default: "secondary-q",
        context: None,
        english: "Close the current window",
        spanish: "Cerrar la ventana actual",
    },
    Definition {
        id: "focus_search",
        default: "secondary-f",
        context: Some("EditorList"),
        english: "Search in the editor lists (mods, worlds…)",
        spanish: "Buscar en las listas del editor (mods, mundos…)",
    },
    // Main window only (key context "Launcher").
    Definition {
        id: "new_instance",
        default: "secondary-n",
        context: Some("Launcher"),
        english: "Create a new instance",
        spanish: "Crear una instancia nueva",
    },
    Definition {
        id: "open_settings",
        default: "secondary-,",
        context: Some("Launcher"),
        english: "Open Settings",
        spanish: "Abrir Ajustes",
    },
    Definition {
        id: "open_import",
        default: "secondary-i",
        context: Some("Launcher"),
        english: "Open Import",
        spanish: "Abrir Importar",
    },
    Definition {
        id: "reload_library",
        default: "f5",
        context: Some("Launcher"),
        english: "Reload the instance list",
        spanish: "Recargar la lista de instancias",
    },
    Definition {
        id: "launch_instance",
        default: "secondary-l",
        context: Some("Launcher"),
        english: "Play the instance under the mouse (or the most recent)",
        spanish: "Jugar la instancia bajo el mouse (o la más reciente)",
    },
    Definition {
        id: "edit_instance",
        default: "secondary-e",
        context: Some("Launcher"),
        english: "Edit the instance under the mouse (or the most recent)",
        spanish: "Editar la instancia bajo el mouse (o la más reciente)",
    },
    Definition {
        id: "go_instances",
        default: "secondary-1",
        context: Some("Launcher"),
        english: "Go to Instances",
        spanish: "Ir a Instancias",
    },
    Definition {
        id: "go_skins",
        default: "secondary-2",
        context: Some("Launcher"),
        english: "Go to Skins",
        spanish: "Ir a Skins",
    },
    Definition {
        id: "go_modrinth",
        default: "secondary-3",
        context: Some("Launcher"),
        english: "Go to Modrinth",
        spanish: "Ir a Modrinth",
    },
    Definition {
        id: "go_curseforge",
        default: "secondary-4",
        context: Some("Launcher"),
        english: "Go to CurseForge",
        spanish: "Ir a CurseForge",
    },
    Definition {
        id: "go_global",
        default: "secondary-5",
        context: Some("Launcher"),
        english: "Go to Global",
        spanish: "Ir a Global",
    },
    Definition {
        id: "go_import",
        default: "secondary-6",
        context: Some("Launcher"),
        english: "Go to Import",
        spanish: "Ir a Importar",
    },
    Definition {
        id: "go_sync",
        default: "secondary-7",
        context: Some("Launcher"),
        english: "Go to Sync",
        spanish: "Ir a Sync",
    },
];

const MODIFIERS: [&str; 6] = ["secondary", "ctrl", "alt", "shift", "cmd", "fn"];

/// A key the shortcuts may use: modifiers then one key, lowercase, joined by
/// "-". It needs Ctrl/Cmd/Alt (or is a function key), so plain typing is never
/// taken over.
pub fn validate(key: &str) -> Result<(), String> {
    let parts: Vec<&str> = key.split('-').collect();
    let Some((last, modifiers)) = parts.split_last() else {
        return Err("Atajo vacío".into());
    };
    let function_key = last.len() >= 2
        && last.starts_with('f')
        && last[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n));
    let valid_key = function_key
        || (last.chars().count() == 1 && !last.chars().any(char::is_whitespace))
        || matches!(
            *last,
            "enter"
                | "space"
                | "tab"
                | "backspace"
                | "delete"
                | "escape"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "up"
                | "down"
                | "left"
                | "right"
                | "insert"
        );
    if key.len() > 64
        || !valid_key
        || key != key.to_ascii_lowercase()
        || modifiers.iter().any(|m| !MODIFIERS.contains(m))
        || (1..modifiers.len()).any(|i| modifiers[..i].contains(&modifiers[i]))
    {
        return Err("Atajo no válido".into());
    }
    let strong = modifiers
        .iter()
        .any(|m| matches!(*m, "secondary" | "ctrl" | "alt" | "cmd"));
    if !strong && !function_key {
        return Err("El atajo necesita Ctrl, Alt o una tecla F".into());
    }
    Ok(())
}

pub struct ShortcutStore {
    path: PathBuf,
}

impl ShortcutStore {
    pub fn new(paths: &crate::LauncherPaths) -> Self {
        Self {
            path: paths.root().join(FILE),
        }
    }

    /// Changed shortcuts by ID. Unknown IDs and invalid keys are ignored.
    pub fn load(&self) -> BTreeMap<String, String> {
        let Ok(metadata) = std::fs::metadata(&self.path) else {
            return BTreeMap::new();
        };
        if metadata.len() > LIMIT {
            return BTreeMap::new();
        }
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, String>>(&bytes).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, key)| DEFINITIONS.iter().any(|d| d.id == id) && validate(key).is_ok())
            .collect()
    }

    pub fn save(&self, changes: &BTreeMap<String, String>) -> Result<(), String> {
        for (id, key) in changes {
            if !DEFINITIONS.iter().any(|d| d.id == id) {
                return Err("Atajo desconocido".into());
            }
            validate(key)?;
        }
        let bytes = serde_json::to_vec_pretty(changes).map_err(|e| e.to_string())?;
        let parent = self.path.parent().ok_or("Ruta de atajos inválida")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, &bytes).map_err(|e| e.to_string())?;
        file.persist(&self.path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Every definition with its effective key (the change, or the default).
pub fn effective(changes: &BTreeMap<String, String>) -> Vec<(Definition, String)> {
    DEFINITIONS
        .iter()
        .map(|definition| {
            let key = changes
                .get(definition.id)
                .cloned()
                .unwrap_or_else(|| definition.default.to_owned());
            (*definition, key)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_need_a_real_modifier_and_a_single_key() {
        for good in [
            "secondary-k",
            "ctrl-shift-x",
            "alt-1",
            "f5",
            "shift-f12",
            "secondary-enter",
        ] {
            assert!(validate(good).is_ok(), "{good}");
        }
        for bad in [
            "k",
            "shift-k",
            "ctrl-",
            "ctrl-ctrl-k",
            "Ctrl-K",
            "hyper-k",
            "ctrl-kk",
            "f99",
            "",
        ] {
            assert!(validate(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_changes_are_stored_and_bad_entries_are_ignored() {
        let root = tempfile::tempdir().unwrap();
        let store = ShortcutStore::new(&crate::LauncherPaths::new(root.path()));
        assert!(store.load().is_empty());
        let mut changes = BTreeMap::new();
        changes.insert("open_spotlight".to_owned(), "ctrl-j".to_owned());
        store.save(&changes).unwrap();
        assert_eq!(store.load(), changes);
        let keys: BTreeMap<_, _> = effective(&store.load())
            .into_iter()
            .map(|(d, key)| (d.id, key))
            .collect();
        assert_eq!(keys["open_spotlight"], "ctrl-j");
        assert_eq!(keys["show_shortcuts"], "secondary-enter");
        std::fs::write(
            root.path().join(FILE),
            r#"{"open_spotlight":"k","ghost":"ctrl-g","close_window":"ctrl-w"}"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.len(), 1, "invalid key and unknown action dropped");
        assert_eq!(loaded["close_window"], "ctrl-w");
        let mut bad = BTreeMap::new();
        bad.insert("ghost".to_owned(), "ctrl-g".to_owned());
        assert!(store.save(&bad).is_err());
    }
}
