//! Semantic design tokens. Neutral surfaces; color reserved for actions and feedback.
use crate::assets::IconPack;
use gpui::{App, Global};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::PathBuf,
};
pub mod custom;
pub use custom::NamedTheme;

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoMode {
    #[default]
    Color,
    Monochrome,
}
impl LogoMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Monochrome => "monochrome",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    English,
    Spanish,
}
impl Language {
    pub fn is_english(self) -> bool {
        match self {
            Self::English => true,
            Self::Spanish => false,
            Self::System => {
                static SYSTEM: std::sync::OnceLock<Language> = std::sync::OnceLock::new();
                *SYSTEM.get_or_init(|| Self::from_locale(sys_locale::get_locale().as_deref()))
                    == Self::English
            }
        }
    }
    fn from_locale(locale: Option<&str>) -> Self {
        if locale
            .unwrap_or_default()
            .split(['-', '_', '.', '@'])
            .next()
            .is_some_and(|language| language.eq_ignore_ascii_case("es"))
        {
            Self::Spanish
        } else {
            Self::English
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::English => "english",
            Self::Spanish => "spanish",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Preferences {
    mode: ThemeMode,
    #[serde(default)]
    language: Language,
    #[serde(default)]
    icon_pack: IconPack,
    #[serde(default)]
    logo: LogoMode,
    #[serde(default)]
    custom: Option<NamedTheme>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedPreferences {
    Current(Preferences),
    Legacy(ThemeMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub panel: u32,
    pub elevated: u32,
    pub hover: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub disabled: u32,
    pub focus: u32,
    pub selection: u32,
    pub installed_result: u32,
    pub queued_result_hover: u32,
    pub action: u32,
    pub action_bg: u32,
    pub action_hover: u32,
    pub warning: u32,
    pub danger: u32,
}

#[derive(Clone)]
pub struct Theme {
    pub mode: ThemeMode,
    pub language: Language,
    pub icon_pack: IconPack,
    pub logo: LogoMode,
    pub custom: Option<NamedTheme>,
    path: PathBuf,
}
impl Global for Theme {}

impl Theme {
    pub fn load(root: &std::path::Path) -> Result<Self, String> {
        let path = root.join("native-theme.json");
        reject_symlink(&path)?;
        let mut bytes = Vec::new();
        let preferences = match File::open(&path) {
            Ok(file) => {
                file.take(8193)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "No se pudo leer el tema")?;
                if bytes.len() > 8192 {
                    return Err("El archivo de tema supera 8 KiB".into());
                }
                match serde_json::from_slice(&bytes).map_err(|_| "El tema guardado no es válido")?
                {
                    SavedPreferences::Current(preferences) => preferences,
                    SavedPreferences::Legacy(mode) => Preferences {
                        mode,
                        language: Language::default(),
                        icon_pack: IconPack::default(),
                        logo: LogoMode::default(),
                        custom: None,
                    },
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Preferences {
                mode: ThemeMode::default(),
                language: Language::default(),
                icon_pack: IconPack::default(),
                logo: LogoMode::default(),
                custom: None,
            },
            Err(_) => return Err("No se pudo leer el tema guardado".into()),
        };
        if let Some(custom) = &preferences.custom {
            custom.validate()?;
        }
        Ok(Self {
            mode: preferences.mode,
            language: preferences.language,
            icon_pack: preferences.icon_pack,
            logo: preferences.logo,
            custom: preferences.custom,
            path,
        })
    }
    pub fn default_at(root: &std::path::Path) -> Self {
        Self {
            mode: ThemeMode::default(),
            language: Language::default(),
            icon_pack: IconPack::default(),
            logo: LogoMode::default(),
            custom: None,
            path: root.join("native-theme.json"),
        }
    }
    pub fn save(
        &self,
        mode: ThemeMode,
        language: Language,
        icon_pack: IconPack,
    ) -> Result<(), String> {
        if let Some(custom) = &self.custom {
            custom.validate()?;
        }
        reject_symlink(&self.path)?;
        let parent = self.path.parent().ok_or("Falta la carpeta del tema")?;
        std::fs::create_dir_all(parent).map_err(|_| "No se pudo crear la carpeta del tema")?;
        let mut file =
            tempfile::NamedTempFile::new_in(parent).map_err(|_| "No se pudo preparar el tema")?;
        file.write_all(
            &serde_json::to_vec(&Preferences {
                mode,
                language,
                icon_pack,
                logo: self.logo,
                custom: self.custom.clone(),
            })
            .map_err(|_| "No se pudo serializar el tema")?,
        )
        .map_err(|_| "No se pudo guardar el tema")?;
        file.as_file()
            .sync_all()
            .map_err(|_| "No se pudo sincronizar el tema")?;
        file.persist(&self.path)
            .map_err(|_| "No se pudo reemplazar el tema")?;
        Ok(())
    }
}
fn reject_symlink(path: &std::path::Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err("El archivo de tema no puede ser un enlace simbólico".into());
    }
    Ok(())
}

pub fn palette(cx: &App) -> Palette {
    let theme = cx.global::<Theme>();
    theme
        .custom
        .as_ref()
        .map_or_else(|| colors(theme.mode), |custom| custom.palette)
}
pub fn colors(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::Dark => Palette {
            background: 0x0b0b0b,
            panel: 0x111111,
            elevated: 0x181818,
            hover: 0x242424,
            border: 0x2c2c2c,
            text: 0xeeeeee,
            muted: 0xa0a0a0,
            disabled: 0x696969,
            focus: 0xd0d0d0,
            selection: 0x303030,
            installed_result: 0x1c1c1c,
            queued_result_hover: 0x1d422d,
            action: 0x65dc99,
            action_bg: 0x173323,
            action_hover: 0x1d422d,
            warning: 0xe9bc72,
            danger: 0xee8383,
        },
        ThemeMode::Light => Palette {
            background: 0xfafafa,
            panel: 0xf2f2f2,
            elevated: 0xffffff,
            hover: 0xe9e9e9,
            border: 0xd4d4d4,
            text: 0x202020,
            muted: 0x606060,
            disabled: 0x858585,
            focus: 0x404040,
            selection: 0xdcdcdc,
            installed_result: 0xf6f6f6,
            queued_result_hover: 0xd3eadc,
            action: 0x147642,
            action_bg: 0xe2f2e8,
            action_hover: 0xd3eadc,
            warning: 0x875710,
            danger: 0xb12727,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_theme_migrates_without_losing_mode() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("native-theme.json"), br#""light""#).unwrap();
        let preferences = Theme::load(root.path()).unwrap();
        assert!(preferences.mode == ThemeMode::Light);
        assert!(preferences.language == Language::System);
        assert_eq!(preferences.icon_pack, IconPack::Lucide);
        assert_eq!(preferences.logo, LogoMode::Color);
        preferences
            .save(ThemeMode::Dark, Language::Spanish, IconPack::PhosphorBold)
            .unwrap();
        let mut saved = Theme::load(root.path()).unwrap();
        assert!(saved.mode == ThemeMode::Dark);
        assert!(saved.language == Language::Spanish);
        assert_eq!(saved.icon_pack, IconPack::PhosphorBold);
        saved.logo = LogoMode::Monochrome;
        saved
            .save(ThemeMode::Light, Language::English, IconPack::Lucide)
            .unwrap();
        let reopened = Theme::load(root.path()).unwrap();
        assert!(reopened.mode == ThemeMode::Light);
        assert!(reopened.language == Language::English);
        assert_eq!(reopened.icon_pack, IconPack::Lucide);
        assert_eq!(reopened.logo, LogoMode::Monochrome);
    }
    #[test]
    fn preferences_default_to_system_and_reject_invalid_files() {
        let root = tempfile::tempdir().unwrap();
        let theme = Theme::load(root.path()).unwrap();
        assert!(theme.language == Language::System);
        theme
            .save(ThemeMode::Dark, Language::System, IconPack::Lucide)
            .unwrap();
        assert!(Theme::load(root.path()).unwrap().language == Language::System);
        std::fs::write(
            root.path().join("native-theme.json"),
            br#"{"mode":"light"}"#,
        )
        .unwrap();
        assert!(Theme::load(root.path()).unwrap().language == Language::System);
        std::fs::write(
            root.path().join("native-theme.json"),
            br#"{"mode":"light","language":"spanish"}"#,
        )
        .unwrap();
        assert_eq!(
            Theme::load(root.path()).unwrap().icon_pack,
            IconPack::Lucide
        );
        std::fs::write(
            root.path().join("native-theme.json"),
            br#"{"mode":"dark","language":"unsupported"}"#,
        )
        .unwrap();
        assert!(Theme::load(root.path()).is_err());
        std::fs::write(root.path().join("native-theme.json"), vec![b' '; 8193]).unwrap();
        assert!(Theme::load(root.path()).is_err());
    }
    #[test]
    fn system_locale_maps_spanish_variants_and_falls_back_to_english() {
        for locale in ["es", "es-CL", "es-ES", "ES_mx.UTF-8", "es_AR@variant"] {
            assert!(Language::from_locale(Some(locale)) == Language::Spanish);
        }
        for locale in [
            None,
            Some(""),
            Some("en-US"),
            Some("fr-FR"),
            Some("C.UTF-8"),
            Some("est"),
        ] {
            assert!(Language::from_locale(locale) == Language::English);
        }
        assert!(Language::English.is_english());
        assert!(!Language::Spanish.is_english());
    }
}
