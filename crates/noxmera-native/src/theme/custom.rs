//! Small named RGB palettes, with a locked library and single-theme exchange files.
use super::{Palette, Theme, reject_symlink};
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeMap};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

pub const FIELD_COUNT: usize = 17;
pub const FIELDS: [(&str, &str, &str); FIELD_COUNT] = [
    ("background", "Background", "Fondo"),
    ("panel", "Panels", "Paneles"),
    ("elevated", "Inputs and buttons", "Campos y botones"),
    ("hover", "Hover", "Hover"),
    ("border", "Borders", "Bordes"),
    ("text", "Text", "Texto"),
    ("muted", "Secondary text", "Texto secundario"),
    ("disabled", "Disabled text", "Texto desactivado"),
    ("focus", "Focus", "Foco"),
    ("selection", "Selection", "Selección"),
    (
        "installed_result",
        "Installed results",
        "Resultados instalados",
    ),
    ("queued_result_hover", "Queued hover", "Hover en cola"),
    ("action", "Accent", "Acento"),
    ("action_bg", "Accent background", "Fondo del acento"),
    ("action_hover", "Accent hover", "Hover del acento"),
    ("warning", "Warnings", "Avisos"),
    ("danger", "Errors", "Errores"),
];
pub fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim();
    let text = text.strip_prefix('#').unwrap_or(text);
    (text.len() == 6 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(text, 16).ok())
        .flatten()
}
impl Palette {
    pub fn values(self) -> [u32; FIELD_COUNT] {
        [
            self.background,
            self.panel,
            self.elevated,
            self.hover,
            self.border,
            self.text,
            self.muted,
            self.disabled,
            self.focus,
            self.selection,
            self.installed_result,
            self.queued_result_hover,
            self.action,
            self.action_bg,
            self.action_hover,
            self.warning,
            self.danger,
        ]
    }
    pub fn from_values(v: [u32; FIELD_COUNT]) -> Self {
        Self {
            background: v[0],
            panel: v[1],
            elevated: v[2],
            hover: v[3],
            border: v[4],
            text: v[5],
            muted: v[6],
            disabled: v[7],
            focus: v[8],
            selection: v[9],
            installed_result: v[10],
            queued_result_hover: v[11],
            action: v[12],
            action_bg: v[13],
            action_hover: v[14],
            warning: v[15],
            danger: v[16],
        }
    }
}
impl Serialize for Palette {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(FIELDS.len()))?;
        for ((key, _, _), value) in FIELDS.into_iter().zip(self.values()) {
            map.serialize_entry(key, &format!("#{value:06X}"))?;
        }
        map.end()
    }
}
impl<'de> Deserialize<'de> for Palette {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let values = std::collections::BTreeMap::<String, String>::deserialize(deserializer)?;
        if values
            .keys()
            .any(|key| !FIELDS.iter().any(|(field, _, _)| key == field))
        {
            return Err(serde::de::Error::custom("Invalid palette fields"));
        }
        let mut colors = [0; FIELD_COUNT];
        for (index, (key, _, _)) in FIELDS.into_iter().enumerate() {
            if key == "action_hover" && !values.contains_key(key) {
                // Old custom themes keep their own accent hue; do not fall back to gray.
                let bg = colors[13];
                let accent = colors[12];
                let mut mixed = 0;
                for shift in [0, 8, 16] {
                    let base = (bg >> shift) & 255;
                    let target = (accent >> shift) & 255;
                    mixed |= ((base * 7 + target) / 8) << shift;
                }
                colors[index] = mixed;
                continue;
            }
            colors[index] = values
                .get(key)
                .and_then(|value| parse_hex(value))
                .ok_or_else(|| serde::de::Error::custom(format!("Invalid RGB color: {key}")))?;
        }
        Ok(Self::from_values(colors))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedTheme {
    pub name: String,
    pub palette: Palette,
}
impl NamedTheme {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim() != self.name
            || self.name.is_empty()
            || self.name.len() > 256
            || self.name.chars().count() > 64
            || self.name.chars().any(char::is_control)
        {
            return Err("Choose a theme name of 1–64 characters.".into());
        }
        if self.palette.values().iter().any(|value| *value > 0xffffff) {
            return Err("Use RGB colors in #RRGGBB format.".into());
        }
        Ok(())
    }
    pub fn key(&self) -> String {
        format!("custom:{}", self.name)
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    schema: u32,
    themes: Vec<NamedTheme>,
}
const LIMIT: usize = 128 * 1024;
const FILE: &str = "themes/custom-themes.json";
fn read(root: &Path) -> Result<Vec<NamedTheme>, String> {
    reject_symlink(&root.join("themes"))?;
    let path = root.join(FILE);
    reject_symlink(&path)?;
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("Could not read custom themes.".into()),
    };
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read custom themes.")?;
    if bytes.len() > LIMIT {
        return Err("Custom themes exceed 128 KiB.".into());
    }
    let library: Library =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid custom theme library.")?;
    if library.schema != 1 || library.themes.len() > 64 {
        return Err("Unsupported custom theme library.".into());
    }
    let mut names = HashSet::new();
    for theme in &library.themes {
        theme.validate()?;
        if !names.insert(theme.name.to_lowercase()) {
            return Err("Duplicate custom theme names.".into());
        }
    }
    Ok(library.themes)
}
pub fn load(root: &Path) -> Result<Vec<NamedTheme>, String> {
    read(root)
}
#[derive(Debug)]
pub enum SaveResult {
    Saved(Vec<NamedTheme>),
    Exists(NamedTheme),
}
const CHANGED: &str = "El tema cambió en otra ventana. Vuelve a abrir Ajustes";

pub fn save(
    root: &Path,
    theme: NamedTheme,
    overwrite: Option<NamedTheme>,
) -> Result<SaveResult, String> {
    theme.validate()?;
    let _lock = lock_library(root)?;
    let mut themes = read(root)?;
    if let Some(index) = themes
        .iter()
        .position(|saved| saved.name.to_lowercase() == theme.name.to_lowercase())
    {
        if overwrite.as_ref() != Some(&themes[index]) {
            return Ok(SaveResult::Exists(themes[index].clone()));
        }
        themes[index] = theme;
    } else {
        if overwrite.is_some() {
            return Err(CHANGED.into());
        }
        push_theme(&mut themes, theme)?;
    }
    themes.sort_by_cached_key(|theme| theme.name.to_lowercase());
    write_library(root, &themes)?;
    Ok(SaveResult::Saved(themes))
}

fn lock_library(root: &Path) -> Result<File, String> {
    let directory = root.join("themes");
    reject_symlink(&directory)?;
    fs::create_dir_all(&directory).map_err(|_| "Could not create the theme folder.")?;
    let lock_path = directory.join(".noxmera-custom-themes.lock");
    reject_symlink(&lock_path)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .map_err(|_| "Could not open the theme lock.")?;
    lock.lock().map_err(|_| "Could not lock custom themes.")?;
    Ok(lock)
}

fn push_theme(themes: &mut Vec<NamedTheme>, theme: NamedTheme) -> Result<(), String> {
    if themes.len() >= 64 {
        return Err("You can save up to 64 custom themes.".into());
    }
    themes.push(theme);
    Ok(())
}

fn write_library(root: &Path, themes: &[NamedTheme]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&Library {
        schema: 1,
        themes: themes.to_vec(),
    })
    .map_err(|_| "Could not serialize custom themes.")?;
    if bytes.len() > LIMIT {
        return Err("Custom themes exceed 128 KiB.".into());
    }
    let path = root.join(FILE);
    reject_symlink(&path)?;
    let file = prepare_file(&root.join("themes"), &bytes)?;
    file.persist(path)
        .map_err(|_| "Could not replace custom themes.")?;
    Ok(())
}

fn prepare_file(directory: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile, String> {
    let mut file =
        tempfile::NamedTempFile::new_in(directory).map_err(|_| "Could not prepare the theme.")?;
    file.write_all(bytes)
        .map_err(|_| "Could not save the theme.")?;
    file.as_file()
        .sync_all()
        .map_err(|_| "Could not sync the theme.")?;
    Ok(file)
}

pub struct LibraryEdit {
    pub themes: Vec<NamedTheme>,
    pub active: Option<Theme>,
}

/// Rename or delete the exact preset confirmed in Settings. If it also names
/// the active palette, update that snapshot without applying unrelated drafts.
pub fn edit(
    root: &Path,
    original: &NamedTheme,
    new_name: Option<&str>,
) -> Result<LibraryEdit, String> {
    let _lock = lock_library(root)?;
    let before = read(root)?;
    let original_key = original.name.to_lowercase();
    let mut themes = before.clone();
    let index = themes
        .iter()
        .position(|saved| saved.name.to_lowercase() == original_key);
    let mut active = Theme::load(root)?;
    let expected = index.map(|index| &themes[index]).or(active.custom.as_ref());
    if expected != Some(original) {
        return Err(CHANGED.into());
    }

    if let Some(index) = index {
        themes.remove(index);
    }
    if let Some(name) = new_name {
        let renamed = NamedTheme {
            name: name.to_owned(),
            palette: original.palette,
        };
        renamed.validate()?;
        let key = name.to_lowercase();
        if themes.iter().any(|theme| theme.name.to_lowercase() == key)
            || active
                .custom
                .as_ref()
                .is_some_and(|theme| theme.name.to_lowercase() == key && key != original_key)
        {
            return Err("A theme already uses that name.".into());
        }
        push_theme(&mut themes, renamed)?;
        themes.sort_by_cached_key(|theme| theme.name.to_lowercase());
    }

    let library_changed = themes != before;
    if library_changed {
        write_library(root, &themes)?;
    }
    let active = if active
        .custom
        .as_ref()
        .is_some_and(|theme| theme.name.to_lowercase() == original_key)
    {
        active.custom = new_name.zip(active.custom).map(|(name, mut theme)| {
            theme.name = name.to_owned();
            theme
        });
        if let Err(error) = active.save(active.mode, active.language, active.icon_pack.clone()) {
            if library_changed && let Err(rollback) = write_library(root, &before) {
                return Err(format!("{error}; {rollback}"));
            }
            return Err(error);
        }
        Some(active)
    } else {
        None
    };
    Ok(LibraryEdit { themes, active })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    schema: u32,
    theme: NamedTheme,
}

const EXCHANGE_LIMIT: u64 = 8 * 1024;

pub fn import_theme(path: &Path) -> Result<NamedTheme, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(EXCHANGE_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| "Could not read the theme file.")?;
    if bytes.len() as u64 > EXCHANGE_LIMIT {
        return Err("The theme file exceeds 8 KiB.".into());
    }
    let file: ThemeFile =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Noxmera theme file.")?;
    if file.schema != 1 {
        return Err("Unsupported Noxmera theme file.".into());
    }
    file.theme.validate()?;
    Ok(file.theme)
}

pub fn export_theme(path: &Path, theme: NamedTheme) -> Result<(), String> {
    theme.validate()?;
    let directory = path.parent().ok_or("Missing theme export folder.")?;
    let bytes = serde_json::to_vec_pretty(&ThemeFile { schema: 1, theme })
        .map_err(|_| "Could not serialize custom themes.")?;
    let file = prepare_file(directory, &bytes)?;
    file.persist_noclobber(path).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            "A file already exists at the export path."
        } else {
            "Could not export the theme."
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_palettes_gain_an_accent_hover_without_changing_the_other_colors_or_files() {
        let root = tempfile::tempdir().unwrap();
        let mut old = named("Old", 0x90a0b0);
        old.palette.action_bg = 0x102030;
        let mut document = serde_json::to_value(&old).unwrap();
        document["palette"]
            .as_object_mut()
            .unwrap()
            .remove("action_hover");
        fs::create_dir(root.path().join("themes")).unwrap();
        let bytes =
            serde_json::to_vec(&serde_json::json!({"schema":1,"themes":[document.clone()]}))
                .unwrap();
        fs::write(root.path().join(FILE), &bytes).unwrap();
        let loaded = load(root.path()).unwrap().remove(0);
        old.palette.action_hover = 0x203040;
        assert_eq!(loaded, old);
        assert_eq!(fs::read(root.path().join(FILE)).unwrap(), bytes);
        let preferences = serde_json::json!({"mode":"dark","custom":document.clone()});
        fs::write(
            root.path().join("native-theme.json"),
            serde_json::to_vec(&preferences).unwrap(),
        )
        .unwrap();
        assert_eq!(
            super::super::Theme::load(root.path()).unwrap().custom,
            Some(old.clone())
        );
        let mut updated = serde_json::to_value(&loaded).unwrap();
        updated["palette"]["action_hover"] = serde_json::json!("#ABCDEF");
        assert_eq!(
            serde_json::from_value::<NamedTheme>(updated.clone())
                .unwrap()
                .palette
                .action_hover,
            0xabcdef
        );
        updated["palette"]["action_hover"] = serde_json::json!("invalid");
        assert!(serde_json::from_value::<NamedTheme>(updated).is_err());
        document["palette"]
            .as_object_mut()
            .unwrap()
            .remove("border");
        assert!(serde_json::from_value::<NamedTheme>(document).is_err());
    }
    fn named(name: &str, color: u32) -> NamedTheme {
        let mut palette = super::super::colors(super::super::ThemeMode::Dark);
        palette.action = color;
        NamedTheme {
            name: name.into(),
            palette,
        }
    }
    #[test]
    fn hex_palettes_and_active_preferences_roundtrip_without_the_library() {
        assert_eq!(parse_hex(" #aB12fF "), Some(0xab12ff));
        assert_eq!(parse_hex("000000"), Some(0));
        for bad in [
            "#fff",
            "#12345678",
            "#12345g",
            "0x123456",
            "-12345",
            "",
            "＃123456",
        ] {
            assert_eq!(parse_hex(bad), None);
        }
        let theme = named("Midnight", 0x123456);
        let json = serde_json::to_string(&theme).unwrap();
        assert!(json.contains("#123456"));
        assert_eq!(serde_json::from_str::<NamedTheme>(&json).unwrap(), theme);
        let mut value = serde_json::to_value(&theme).unwrap();
        value["palette"]["action"] = serde_json::json!("#12345678");
        assert!(serde_json::from_value::<NamedTheme>(value).is_err());
        let root = tempfile::tempdir().unwrap();
        let mut active = super::super::Theme::default_at(root.path());
        active.custom = Some(theme.clone());
        active
            .save(
                super::super::ThemeMode::Dark,
                super::super::Language::English,
                crate::assets::IconPack::Lucide,
            )
            .unwrap();
        assert_eq!(
            super::super::Theme::load(root.path()).unwrap().custom,
            Some(theme)
        );
        assert!(!root.path().join("themes/custom-themes.json").exists());
    }
    #[test]
    fn overwriting_requires_confirmation_of_the_current_palette() {
        let root = tempfile::tempdir().unwrap();
        let original = named("Night", 0x123456);
        assert!(matches!(
            save(root.path(), original.clone(), None).unwrap(),
            SaveResult::Saved(_)
        ));
        let before = fs::read(root.path().join("themes/custom-themes.json")).unwrap();
        let replacement = named("night", 0xabcdef);
        assert!(
            matches!(save(root.path(),replacement.clone(),None).unwrap(),SaveResult::Exists(theme) if theme == original)
        );
        assert_eq!(
            fs::read(root.path().join("themes/custom-themes.json")).unwrap(),
            before
        );
        assert!(matches!(
            save(root.path(), replacement.clone(), Some(original.clone())).unwrap(),
            SaveResult::Saved(_)
        ));
        // An old confirmation cannot overwrite a newer writer's changes.
        assert!(
            matches!(save(root.path(),original.clone(),Some(original)).unwrap(),SaveResult::Exists(theme) if theme == replacement)
        );
        assert_eq!(load(root.path()).unwrap(), vec![replacement]);
    }

    #[test]
    fn exchange_files_round_trip_without_overwriting_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.json");
        let theme = named("Día 🌞", 0xf1a27a);
        export_theme(&path, theme.clone()).unwrap();
        assert_eq!(import_theme(&path).unwrap(), theme);
        let bytes = fs::read(&path).unwrap();
        assert!(export_theme(&path, named("Another", 0)).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let mut file: ThemeFile = serde_json::from_slice(&bytes).unwrap();
        file.schema = 2;
        fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(import_theme(&path).is_err());
        fs::write(&path, vec![b' '; EXCHANGE_LIMIT as usize + 1]).unwrap();
        assert!(import_theme(&path).is_err());
    }

    #[test]
    fn library_edits_check_conflicts_and_keep_the_active_palette_consistent() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let night = named("Night", 0x123456);
        let day = named("Day", 0xfafafa);
        save(path, night.clone(), None).unwrap();
        save(path, day.clone(), None).unwrap();
        let mut active = Theme::default_at(path);
        let shown = named("Night", 0xabcdef);
        active.custom = Some(shown.clone());
        active
            .save(active.mode, active.language, active.icon_pack.clone())
            .unwrap();

        assert!(edit(path, &night, Some("DAY")).is_err());
        assert!(edit(path, &named("Night", 0), None).is_err());
        assert_eq!(load(path).unwrap(), vec![day.clone(), night.clone()]);
        assert_eq!(Theme::load(path).unwrap().custom, Some(shown));
        let rename = edit(path, &night, Some("Blue")).unwrap();
        assert_eq!(rename.themes, vec![named("Blue", 0x123456), day.clone()]);
        assert_eq!(
            Theme::load(path).unwrap().custom,
            Some(named("Blue", 0xabcdef))
        );
        assert!(save(path, night.clone(), Some(night)).is_err());

        let delete = edit(path, &rename.themes[0], None).unwrap();
        assert_eq!(delete.themes, vec![day]);
        assert!(Theme::load(path).unwrap().custom.is_none());
    }
    #[test]
    fn invalid_or_full_libraries_are_preserved_and_parallel_saves_keep_all_names() {
        let root = tempfile::tempdir().unwrap();
        let mut workers = Vec::new();
        for index in 0..4 {
            let path = root.path().to_owned();
            workers.push(std::thread::spawn(move || {
                save(&path, named(&format!("Theme {index}"), index), None).unwrap()
            }));
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(load(root.path()).unwrap().len(), 4);
        let full = Library {
            schema: 1,
            themes: (0..64)
                .map(|index| named(&format!("Theme {index}"), index))
                .collect(),
        };
        let bytes = serde_json::to_vec(&full).unwrap();
        fs::write(root.path().join("themes/custom-themes.json"), &bytes).unwrap();
        assert!(save(root.path(), named("More", 0), None).is_err());
        assert_eq!(
            fs::read(root.path().join("themes/custom-themes.json")).unwrap(),
            bytes
        );
        for bytes in [b"{broken".to_vec(), vec![b' '; LIMIT + 1]] {
            fs::write(root.path().join("themes/custom-themes.json"), &bytes).unwrap();
            assert!(load(root.path()).is_err());
            assert!(save(root.path(), named("Keep", 0), None).is_err());
            assert_eq!(
                fs::read(root.path().join("themes/custom-themes.json")).unwrap(),
                bytes
            );
        }
        for name in ["", " leading", "trailing ", "line\nbreak"] {
            assert!(named(name, 0).validate().is_err());
        }
        assert!(named(&"🐱".repeat(64), 0).validate().is_ok());
    }
}
