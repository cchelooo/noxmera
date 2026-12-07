//! Shared options.txt preferences, inherited by new instances and explicitly merged into existing ones.
use crate::LauncherPaths;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

#[cfg(feature = "network")]
mod inheritance;
pub mod languages;
pub mod mod_keys;
mod video;
#[cfg(feature = "network")]
pub(crate) use inheritance::{apply_pending, stage_changes, withdraw_changes};

pub(crate) const FULLSCREEN_PENDING: &str = ".noxmera-fullscreen-settings";
/// Record explicit launcher ownership; Sodium's first-start defaults must not replace it.
pub(crate) fn stage_fullscreen(directory: &Path, options: &str) -> Result<(), String> {
    if !options.lines().any(|line| {
        matches!(
            line,
            "exclusiveFullscreen:false" | "exclusiveFullscreen:true"
        )
    }) {
        return Ok(());
    }
    let path = crate::storage::safe_relative(directory, FULLSCREEN_PENDING)?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    file.write_all(b"1\n").map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
pub use video::{affects_preset, minimum_version};
mod keybinds;
pub use keybinds::{GROUPS, KEY_NAMES, KEYBINDS, MOUSE_BUTTON};

/// A vanilla keybind (generated from Mojang's client jars).
#[derive(Clone, Copy, Debug)]
pub struct Keybind {
    /// `options.txt` key, e.g. `key_key.jump`.
    pub key: &'static str,
    /// One of [`GROUPS`], as the game's Key Binds screen groups it.
    pub group: &'static str,
    /// Explicit order inside the group (debug keys); ties sort by name.
    pub order: i32,
    pub english: &'static str,
    pub spanish: &'static str,
    pub default: &'static str,
    /// First release that has it; older instances never receive it.
    pub since: Option<&'static str>,
}
pub fn keybind(key: &str) -> Option<&'static Keybind> {
    KEYBINDS.iter().find(|k| k.key == key)
}
/// Settings known to the editor: definitions and vanilla keybinds.
fn known(key: &str) -> bool {
    DEFINITIONS.iter().any(|field| field.key == key) || keybind(key).is_some()
}

const LIMIT: u64 = 256 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Controls,
    Keybinds,
    Sounds,
    Accessibility,
    Video,
    Language,
}
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Number {
        min: f64,
        max: f64,
        scale: f64,
        offset: f64,
    },
    Boolean,
    Choice(&'static [&'static str]),
    NamedChoice(&'static [(&'static str, &'static str)]),
    Language,
    Resolution,
    Key,
}
#[derive(Clone, Copy, Debug)]
pub struct Definition {
    pub key: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub kind: Kind,
    pub default: &'static str,
}
macro_rules! number {
    ($key:literal,$label:literal,$cat:ident,$default:literal,$min:literal,$max:literal,$scale:literal,$offset:literal) => {
        Definition {
            key: $key,
            label: $label,
            category: Category::$cat,
            default: $default,
            kind: Kind::Number {
                min: $min,
                max: $max,
                scale: $scale,
                offset: $offset,
            },
        }
    };
}
macro_rules! boolean {
    ($key:literal,$label:literal,$default:literal) => {
        Definition {
            key: $key,
            label: $label,
            category: Category::Accessibility,
            default: $default,
            kind: Kind::Boolean,
        }
    };
}
macro_rules! video_bool {
    ($key:literal,$label:literal,$default:literal) => {
        Definition {
            key: $key,
            label: $label,
            category: Category::Video,
            default: $default,
            kind: Kind::Boolean,
        }
    };
}
macro_rules! video_choice {
    ($key:literal,$label:literal,$default:literal,$options:expr) => {
        Definition {
            key: $key,
            label: $label,
            category: Category::Video,
            default: $default,
            kind: Kind::NamedChoice($options),
        }
    };
}
macro_rules! sound {
    ($key:literal,$label:literal) => {
        number!($key, $label, Sounds, "1.0", 0.0, 100.0, 100.0, 0.0)
    };
}
pub const DEFINITIONS: &[Definition] = &[
    number!(
        "fov",
        "FOV (30–110°)",
        Controls,
        "0.0",
        30.0,
        110.0,
        40.0,
        70.0
    ),
    number!(
        "mouseSensitivity",
        "Sensitivity (0–200%)",
        Controls,
        "0.5",
        0.0,
        200.0,
        200.0,
        0.0
    ),
    sound!("soundCategory_master", "Master volume (%)"),
    sound!("soundCategory_music", "Music (%)"),
    sound!("soundCategory_record", "Jukebox / note blocks (%)"),
    sound!("soundCategory_weather", "Weather (%)"),
    sound!("soundCategory_block", "Blocks (%)"),
    sound!("soundCategory_hostile", "Hostile creatures (%)"),
    sound!("soundCategory_neutral", "Friendly creatures (%)"),
    sound!("soundCategory_player", "Players (%)"),
    sound!("soundCategory_ambient", "Ambient (%)"),
    sound!("soundCategory_voice", "Voice (%)"),
    sound!("soundCategory_ui", "UI (%)"),
    boolean!("autoJump", "Auto-jump", "false"),
    boolean!("bobView", "View bobbing", "true"),
    boolean!("showSubtitles", "Subtitles", "false"),
    boolean!("directionalAudio", "Directional audio", "false"),
    boolean!("toggleCrouch", "Toggle sneak", "false"),
    boolean!("toggleSprint", "Toggle sprint", "false"),
    boolean!("invertYMouse", "Invert vertical mouse", "false"),
    boolean!("highContrast", "High contrast", "false"),
    boolean!(
        "highContrastBlockOutline",
        "High contrast block outline",
        "false"
    ),
    boolean!("hideLightningFlashes", "Hide lightning flashes", "false"),
    boolean!("narratorHotkey", "Narrator shortcut", "true"),
    Definition {
        key: "narrator",
        label: "Narrator",
        category: Category::Accessibility,
        default: "0",
        kind: Kind::Choice(&["Off", "All", "Chat", "System"]),
    },
    number!(
        "fovEffectScale",
        "FOV effects (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "screenEffectScale",
        "Distortion effects (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "darknessEffectScale",
        "Darkness effects (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "damageTiltStrength",
        "Damage tilt (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "glintSpeed",
        "Glint speed (%)",
        Accessibility,
        "0.5",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "glintStrength",
        "Glint strength (%)",
        Accessibility,
        "0.75",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "textBackgroundOpacity",
        "Text background opacity (%)",
        Accessibility,
        "0.5",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "chatOpacity",
        "Chat opacity (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "chatScale",
        "Chat scale (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    number!(
        "notificationDisplayTime",
        "Notification time multiplier",
        Accessibility,
        "1.0",
        0.5,
        10.0,
        1.0,
        0.0
    ),
    number!(
        "panoramaScrollSpeed",
        "Panorama speed (%)",
        Accessibility,
        "1.0",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    Definition {
        key: "fullscreenResolution",
        label: "Exclusive fullscreen mode",
        category: Category::Video,
        default: "",
        kind: Kind::Resolution,
    },
    number!(
        "maxFps",
        "Max framerate (260 = Unlimited, step 10)",
        Video,
        "120",
        10.0,
        260.0,
        1.0,
        0.0
    ),
    video_bool!("enableVsync", "VSync", "true"),
    video_choice!(
        "inactivityFpsLimit",
        "Reduce FPS when",
        "afk",
        &[("minimized", "Minimized"), ("afk", "AFK")]
    ),
    number!(
        "guiScale",
        "GUI scale (0 = Auto)",
        Video,
        "0",
        0.0,
        32.0,
        1.0,
        0.0
    ),
    video_bool!("fullscreen", "Fullscreen", "false"),
    video_bool!("exclusiveFullscreen", "Exclusive fullscreen", "false"),
    number!(
        "gamma",
        "Brightness (%)",
        Video,
        "0.5",
        0.0,
        100.0,
        100.0,
        0.0
    ),
    video_choice!(
        "preferredGraphicsBackend",
        "Graphics API",
        "default",
        &[
            ("default", "Default"),
            ("opengl", "OpenGL"),
            ("vulkan", "Vulkan (experimental)")
        ]
    ),
    video_choice!(
        "graphicsPreset",
        "Graphics preset",
        "custom",
        &[
            ("custom", "Custom"),
            ("fast", "Fast"),
            ("fancy", "Fancy"),
            ("fabulous", "Fabulous")
        ]
    ),
    number!(
        "biomeBlendRadius",
        "Biome blend radius (0 = Off)",
        Video,
        "2",
        0.0,
        7.0,
        1.0,
        0.0
    ),
    number!(
        "renderDistance",
        "Render distance (chunks)",
        Video,
        "12",
        2.0,
        32.0,
        1.0,
        0.0
    ),
    video_choice!(
        "prioritizeChunkUpdates",
        "Chunk builder",
        "0",
        &[
            ("0", "Threaded"),
            ("1", "Semi-blocking"),
            ("2", "Fully blocking")
        ]
    ),
    number!(
        "simulationDistance",
        "Simulation distance (chunks)",
        Video,
        "12",
        5.0,
        32.0,
        1.0,
        0.0
    ),
    video_bool!("ao", "Smooth lighting", "true"),
    video_choice!(
        "renderClouds",
        "Clouds",
        "true",
        &[("false", "Off"), ("fast", "Fast"), ("true", "Fancy")]
    ),
    video_choice!(
        "particles",
        "Particles",
        "0",
        &[("0", "All"), ("1", "Decreased"), ("2", "Minimal")]
    ),
    number!(
        "mipmapLevels",
        "Mipmap levels",
        Video,
        "4",
        0.0,
        4.0,
        1.0,
        0.0
    ),
    video_bool!("entityShadows", "Entity shadows", "true"),
    number!(
        "entityDistanceScaling",
        "Entity distance (%)",
        Video,
        "1",
        50.0,
        500.0,
        100.0,
        0.0
    ),
    number!(
        "menuBackgroundBlurriness",
        "Menu background blur",
        Video,
        "5",
        0.0,
        10.0,
        1.0,
        0.0
    ),
    number!(
        "cloudRange",
        "Cloud distance (chunks)",
        Video,
        "128",
        2.0,
        128.0,
        1.0,
        0.0
    ),
    video_bool!("cutoutLeaves", "See-through leaves", "true"),
    video_bool!("improvedTransparency", "Improved transparency", "false"),
    video_choice!(
        "textureFiltering",
        "Texture filtering",
        "0",
        &[("0", "None"), ("1", "RGSS"), ("2", "Anisotropic")]
    ),
    video_choice!(
        "maxAnisotropyBit",
        "Anisotropic filtering",
        "2",
        &[("1", "2×"), ("2", "4×"), ("3", "8×")]
    ),
    number!(
        "weatherRadius",
        "Weather effect radius (blocks)",
        Video,
        "10",
        3.0,
        10.0,
        1.0,
        0.0
    ),
    video_bool!("showAutosaveIndicator", "Autosave indicator", "true"),
    video_bool!("vignette", "Show vignette", "true"),
    video_choice!(
        "attackIndicator",
        "Attack indicator",
        "1",
        &[("0", "Off"), ("1", "Crosshair"), ("2", "Hotbar")]
    ),
    number!(
        "chunkSectionFadeInTime",
        "Chunk fade (seconds, step 0.05)",
        Video,
        "0.75",
        0.0,
        2.0,
        1.0,
        0.0
    ),
    Definition {
        key: "lang",
        label: "Minecraft language",
        category: Category::Language,
        default: "en_us",
        kind: Kind::Language,
    },
];

impl Definition {
    /// Keep imported precision when the user leaves the rounded display untouched.
    pub fn edit_value(&self, current: &str, display: &str) -> Result<String, String> {
        if display.trim() == self.display_value(current) {
            validate_value(self.key, current)?;
            Ok(current.to_owned())
        } else {
            self.parse_display(display)
        }
    }
    pub fn display_value(&self, raw: &str) -> String {
        if matches!(self.kind, Kind::Resolution)
            && let Some(display) = video::display_resolution(raw)
        {
            return display;
        }
        if let Kind::Number { scale, offset, .. } = self.kind
            && let Ok(number) = raw.parse::<f64>()
        {
            return format!("{:.4}", number * scale + offset)
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned();
        }
        raw.to_owned()
    }
    pub fn parse_display(&self, value: &str) -> Result<String, String> {
        let value = value.trim();
        if matches!(self.kind, Kind::Resolution) {
            if value.is_empty() || value.eq_ignore_ascii_case("Current") {
                return Ok(String::new());
            }
            let normalized = value
                .replace('×', "x")
                .replace(' ', "")
                .replace("Hz", "")
                .replace("hz", "");
            let normalized = if normalized.contains(':') {
                normalized
            } else {
                format!("{normalized}:24")
            };
            if !video::valid_resolution(&normalized) {
                return Err("Exclusive fullscreen mode: use Current or 1920×1080 @ 60 Hz".into());
            }
            return Ok(normalized);
        }
        if let Kind::Number {
            min,
            max,
            scale,
            offset,
        } = self.kind
        {
            let number = value
                .parse::<f64>()
                .map_err(|_| format!("{}: enter a number", self.label))?;
            if !number.is_finite() || number < min || number > max {
                return Err(format!("{}: {min}–{max}", self.label));
            }
            let raw = ((number - offset) / scale).to_string();
            validate_value(self.key, &raw)?;
            return Ok(raw);
        }
        validate_value(self.key, value)?;
        Ok(value.to_owned())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedSettings {
    pub schema: u32,
    pub enabled: bool,
    #[serde(deserialize_with = "vanilla_values")]
    pub values: BTreeMap<String, String>,
    /// Mod keybindings saved here by an earlier build (schema 2). Read once and moved to
    /// the Extras profile (`extras_settings`); never written again.
    #[serde(default, skip_serializing, rename = "mod_keys")]
    pub(crate) legacy_mod_keys: BTreeMap<String, mod_keys::ModKey>,
}
/// `enabled` and the bindings an earlier build kept in this profile.
pub(crate) type LegacyModKeys = (bool, BTreeMap<String, mod_keys::ModKey>);
/// Mod keybindings live in Extras; a schema 2 file only differs by `mod_keys`.
const SCHEMA: u32 = 1;
/// Minecraft Sync carries vanilla settings only. Profiles saved by older builds could
/// hold mod keybinds read from a modded options.txt; they are dropped when read, and
/// each mod's own Sync (Xaero's, Litematica…) owns its keys.
fn vanilla_values<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let mut values = BTreeMap::<String, String>::deserialize(deserializer)?;
    values.retain(|key, _| !key.starts_with("key_") || keybind(key).is_some());
    Ok(values)
}
impl Default for SharedSettings {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            enabled: true,
            legacy_mod_keys: BTreeMap::new(),
            values: DEFINITIONS
                .iter()
                .map(|field| (field.key, field.default))
                .chain(KEYBINDS.iter().map(|k| (k.key, k.default)))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
        }
    }
}
impl SharedSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=2).contains(&self.schema) || self.values.len() > 512 {
            return Err("Unsupported Minecraft settings profile".into());
        }
        for (key, value) in &self.values {
            validate_value(key, value)?;
        }
        Ok(())
    }
    /// Imports only supported categories. Last duplicate wins, as in Minecraft.
    pub fn from_options(text: &str) -> Result<Self, String> {
        Self::read_options(text, true)
    }
    /// Only what the file holds, without defaults for absent settings (live Sync must not
    /// mistake a setting this version dropped for a change).
    pub(crate) fn from_options_present(text: &str) -> Result<Self, String> {
        Self::read_options(text, false)
    }
    fn read_options(text: &str, defaults: bool) -> Result<Self, String> {
        if text.len() as u64 > LIMIT {
            return Err("options.txt exceeds 256 KiB".into());
        }
        let mut profile = Self::default();
        if !defaults {
            profile.values.clear();
        }
        let mut recognized = 0;
        let mut skipped: Vec<String> = Vec::new();
        let source_schema = text
            .lines()
            .filter_map(|line| line.strip_prefix("version:"))
            .next_back()
            .and_then(|v| v.trim().parse::<u32>().ok());
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let (normalized_key, normalized_value) =
                video::normalize(key.trim(), value.trim(), source_schema);
            let key = match normalized_key.as_str() {
                "key_key.swapHands" => "key_key.swapOffhand",
                key => key,
            };
            // Mod loaders can append their own syntax (modifiers, contexts, etc.).
            // Their adapters own those bindings; Minecraft Sync imports vanilla only.
            if known(key) {
                recognized += 1;
                let mut value = normalized_value;
                let checked = (|| {
                    if valid_binding_key(key)
                        && let Ok(code) = value.parse::<i32>()
                    {
                        value = modern_key(code)
                            .ok_or_else(|| format!("Unsupported legacy key: {code}"))?;
                    }
                    validate_value(key, &value)
                })();
                match checked {
                    Ok(()) => {
                        profile.values.insert(key.to_owned(), value);
                    }
                    // Mods can widen a vanilla range (a render distance of 61). An import
                    // must report it; reading an instance for live Sync leaves out only that
                    // setting, instead of every change made in the game.
                    Err(_) if !defaults => {
                        profile.values.remove(key);
                        if !skipped.iter().any(|k| k == key) {
                            skipped.push(key.to_owned());
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        if !skipped.is_empty() {
            log::info!(
                "Minecraft options outside the supported values, left out of Sync: {}",
                skipped.join(", ")
            );
        }
        if recognized == 0 {
            return Err("No supported Minecraft settings found in options.txt".into());
        }
        // Reproduce the game's split of the old graphics mode, without replacing
        // independently configured render distance, particles or other quality values.
        if let Some(mode) = profile.values.get("graphicsPreset").cloned()
            && text
                .lines()
                .any(|l| l.starts_with("graphicsMode:") || l.starts_with("fancyGraphics:"))
        {
            let mode = mode.as_str();
            let fast = mode == "fast";
            let fabulous = mode == "fabulous";
            for (key, value) in [
                ("cutoutLeaves", (!fast).to_string()),
                ("weatherRadius", if fast { "5" } else { "10" }.into()),
                ("vignette", (!fast).to_string()),
                ("improvedTransparency", fabulous.to_string()),
            ] {
                if !text
                    .lines()
                    .any(|l| l.split_once(':').is_some_and(|(k, _)| k.trim() == key))
                {
                    profile.values.insert(key.into(), value);
                }
            }
        }
        profile.validate()?;
        Ok(profile)
    }
    pub fn set_graphics_preset(&mut self, name: &str) -> Result<(), String> {
        validate_value("graphicsPreset", name)?;
        self.values.insert("graphicsPreset".into(), name.into());
        for &(key, value) in video::preset(name) {
            self.values.insert(key.into(), value.into());
        }
        Ok(())
    }
    pub fn options_for(&self, minecraft: &str) -> Result<String, String> {
        self.validate()?;
        let legacy = legacy_version(minecraft);
        // Match the graphics format to avoid Minecraft data fixes resetting new fields.
        // 2558 remains the minimum modern format for key/chat migrations.
        let mut output = if legacy {
            String::new()
        } else {
            format!("version:{}\n", video::schema(minecraft))
        };
        for (key, value) in &self.values {
            let key = key.as_str();
            let mut value = value.clone();
            if key == "graphicsPreset"
                && value == "custom"
                && video::release(minecraft).is_some_and(|v| v < 12111)
            {
                // Older clients combine these independent visual settings in one mode.
                value = if self
                    .values
                    .get("improvedTransparency")
                    .is_some_and(|v| v == "true")
                {
                    "fabulous"
                } else if self
                    .values
                    .get("cutoutLeaves")
                    .is_some_and(|v| v == "false")
                {
                    "fast"
                } else {
                    "fancy"
                }
                .into();
            }
            if legacy && valid_binding_key(key) {
                let Some(code) = legacy_key(&value) else {
                    continue;
                };
                value = code.to_string();
            }
            let Some((encoded_key, value)) = video::encode(key, &value, minecraft) else {
                continue;
            };
            output.push_str(&encoded_key);
            output.push(':');
            output.push_str(&value);
            output.push('\n');
            // Pre-1.16 clients use swapHands; both aliases retain the same binding.
            if key == "key_key.swapOffhand" {
                output.push_str("key_key.swapHands:");
                output.push_str(&value);
                output.push('\n');
            }
        }
        Ok(output)
    }
}
fn valid_binding_key(key: &str) -> bool {
    key.starts_with("key_")
        && key.len() > 4
        && key.len() <= 200
        && key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}
pub fn valid_key(value: &str) -> bool {
    let suffix = value
        .strip_prefix("key.keyboard.")
        .or_else(|| value.strip_prefix("key.mouse."));
    suffix.is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix.len() <= 64
            && suffix
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_'))
    })
}
fn validate_value(key: &str, value: &str) -> Result<(), String> {
    if value.len() > 128 || value.chars().any(char::is_control) {
        return Err(format!("Invalid value: {key}"));
    }
    let kind = DEFINITIONS
        .iter()
        .find(|field| field.key == key)
        .map(|field| field.kind)
        .or_else(|| keybind(key).map(|_| Kind::Key))
        .ok_or_else(|| format!("Unsupported setting: {key}"))?;
    let valid = match kind {
        Kind::Boolean => matches!(value, "true" | "false"),
        Kind::NamedChoice(options) => options.iter().any(|&(id, _)| id == value),
        Kind::Language => languages::valid(value),
        Kind::Resolution => video::valid_resolution(value),
        Kind::Key => valid_key(value),
        Kind::Choice(options) => value
            .parse::<usize>()
            .is_ok_and(|index| index < options.len()),
        Kind::Number {
            min,
            max,
            scale,
            offset,
        } => value.parse::<f64>().is_ok_and(|v| {
            v.is_finite()
                && video::valid_number(key, v)
                && (min - 1e-8..=max + 1e-8).contains(&(v * scale + offset))
        }),
    };
    if valid {
        Ok(())
    } else {
        Err(format!("Invalid Minecraft setting: {key}"))
    }
}
fn legacy_version(version: &str) -> bool {
    if let Some(minor) = version
        .strip_prefix("1.")
        .and_then(|v| v.split(['.', '-']).next())
        .and_then(|v| v.parse::<u32>().ok())
    {
        return minor < 13;
    }
    if version.starts_with(['a', 'b'])
        || version.starts_with("rd-")
        || version.starts_with("inf-")
        || version.starts_with("c0.")
    {
        return true;
    }
    if let Some((year, week)) = version.split_once('w')
        && let (Ok(year), Ok(week)) = (
            year.parse::<u32>(),
            week.trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse::<u32>(),
        )
    {
        return year < 17 || (year == 17 && week < 43);
    }
    false
}
// LWJGL2 scan codes used by Minecraft <= 1.12; modern bindings stay symbolic in storage.
const LEGACY_KEYS: &[(i32, &str)] = &[
    (0, "unknown"),
    (1, "escape"),
    (2, "1"),
    (3, "2"),
    (4, "3"),
    (5, "4"),
    (6, "5"),
    (7, "6"),
    (8, "7"),
    (9, "8"),
    (10, "9"),
    (11, "0"),
    (12, "minus"),
    (13, "equal"),
    (14, "backspace"),
    (15, "tab"),
    (16, "q"),
    (17, "w"),
    (18, "e"),
    (19, "r"),
    (20, "t"),
    (21, "y"),
    (22, "u"),
    (23, "i"),
    (24, "o"),
    (25, "p"),
    (26, "left.bracket"),
    (27, "right.bracket"),
    (28, "enter"),
    (29, "left.control"),
    (30, "a"),
    (31, "s"),
    (32, "d"),
    (33, "f"),
    (34, "g"),
    (35, "h"),
    (36, "j"),
    (37, "k"),
    (38, "l"),
    (39, "semicolon"),
    (40, "apostrophe"),
    (41, "grave.accent"),
    (42, "left.shift"),
    (43, "backslash"),
    (44, "z"),
    (45, "x"),
    (46, "c"),
    (47, "v"),
    (48, "b"),
    (49, "n"),
    (50, "m"),
    (51, "comma"),
    (52, "period"),
    (53, "slash"),
    (54, "right.shift"),
    (56, "left.alt"),
    (57, "space"),
    (58, "caps.lock"),
    (59, "f1"),
    (60, "f2"),
    (61, "f3"),
    (62, "f4"),
    (63, "f5"),
    (64, "f6"),
    (65, "f7"),
    (66, "f8"),
    (67, "f9"),
    (68, "f10"),
    (87, "f11"),
    (88, "f12"),
    (157, "right.control"),
    (184, "right.alt"),
    (199, "home"),
    (200, "up"),
    (201, "page.up"),
    (203, "left"),
    (205, "right"),
    (207, "end"),
    (208, "down"),
    (209, "page.down"),
    (210, "insert"),
    (211, "delete"),
    (219, "left.win"),
    (220, "right.win"),
];
fn modern_key(code: i32) -> Option<String> {
    match code {
        -100 => Some("key.mouse.left".into()),
        -99 => Some("key.mouse.right".into()),
        -98 => Some("key.mouse.middle".into()),
        -97..=-1 => Some(format!("key.mouse.{}", code + 101)),
        _ => LEGACY_KEYS
            .iter()
            .find(|(number, _)| *number == code)
            .map(|(_, name)| format!("key.keyboard.{name}")),
    }
}
fn legacy_key(value: &str) -> Option<i32> {
    match value {
        "key.mouse.left" => Some(-100),
        "key.mouse.right" => Some(-99),
        "key.mouse.middle" => Some(-98),
        _ => {
            if let Some(mouse) = value
                .strip_prefix("key.mouse.")
                .and_then(|v| v.parse::<i32>().ok())
                .filter(|n| (4..=100).contains(n))
            {
                Some(mouse - 101)
            } else {
                LEGACY_KEYS
                    .iter()
                    .find(|(_, name)| value.strip_prefix("key.keyboard.") == Some(*name))
                    .map(|(code, _)| *code)
            }
        }
    }
}

#[derive(Clone)]
pub struct SettingsStore {
    paths: LauncherPaths,
}
#[derive(Clone, Debug, Default)]
pub struct ApplyProgress {
    pub completed: usize,
    pub total: usize,
    pub instance: String,
}
#[derive(Debug, Default)]
pub struct ApplyReport {
    pub applied: usize,
    pub failed: usize,
    /// Bounded detail, even for very large libraries.
    pub errors: Vec<String>,
}
impl SettingsStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }
    pub fn load(&self) -> Result<Option<SharedSettings>, String> {
        let path = self.paths.root().join("minecraft-settings.json");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
            Ok(_) => {}
        }
        match read_bounded(&path) {
            Ok(bytes) => {
                let profile: SharedSettings = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("Minecraft settings: {e}"))?;
                profile.validate()?;
                Ok(Some(profile))
            }
            Err(error) => Err(error),
        }
    }
    pub fn save(&self, profile: &SharedSettings) -> Result<(), String> {
        profile.validate()?;
        fs::create_dir_all(self.paths.root()).map_err(|e| e.to_string())?;
        let path = self.paths.root().join("minecraft-settings.json");
        reject_symlink(&path)?;
        let bytes = serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("Minecraft settings exceeds 256 KiB".into());
        }
        let mut file =
            tempfile::NamedTempFile::new_in(self.paths.root()).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(&path).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn import(&self, path: &Path) -> Result<SharedSettings, String> {
        let bytes = read_bounded(path)?;
        SharedSettings::from_options(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
    }
    pub fn paths(&self) -> &LauncherPaths {
        &self.paths
    }
    /// Mod keybindings an earlier build saved in this profile, removed from it here (the
    /// caller moves them to Extras). Returns the profile's `enabled` with them.
    pub(crate) fn take_legacy_mod_keys(&self) -> Result<Option<LegacyModKeys>, String> {
        let Some(mut profile) = self.load()? else {
            return Ok(None);
        };
        if profile.legacy_mod_keys.is_empty() {
            return Ok(None);
        }
        let mut keys = std::mem::take(&mut profile.legacy_mod_keys);
        keys.retain(|name, key| mod_keys::is_mod_key(name) && mod_keys::valid_value(&key.value));
        self.save(&profile)?;
        Ok(Some((profile.enabled, keys)))
    }
    /// The caller reserves each instance against concurrent launch/modification.
    /// Enabled controls future inheritance only; this explicit operation also works when disabled.
    pub fn apply_existing<G>(
        &self,
        profile: &SharedSettings,
        reserve: impl Fn(&str) -> Result<G, String>,
        progress: impl Fn(ApplyProgress),
    ) -> Result<ApplyReport, String> {
        profile.validate()?;
        let instances = crate::InstanceStore::new(self.paths.clone());
        let names = instances.names().map_err(|e| e.to_string())?;
        let total = names.len();
        progress(ApplyProgress {
            total,
            ..Default::default()
        });
        let mut report = ApplyReport::default();
        for (index, name) in names.into_iter().enumerate() {
            let result = (|| {
                let _guard = reserve(&name)?;
                let document = instances.load(&name).map_err(|e| e.to_string())?;
                let directory = instances.directory(&name).map_err(|e| e.to_string())?;
                let path = crate::storage::safe_relative(&directory, "options.txt")?;
                let previous = if path.exists() {
                    Some(read_bounded(&path)?)
                } else {
                    None
                };
                let text = previous
                    .as_deref()
                    .map(std::str::from_utf8)
                    .transpose()
                    .map_err(|_| "options.txt is not UTF-8")?
                    .unwrap_or("");
                let output = merge_options(profile, &document.instance.version, text)?;
                let mut file =
                    tempfile::NamedTempFile::new_in(&directory).map_err(|e| e.to_string())?;
                file.write_all(output.as_bytes())
                    .map_err(|e| e.to_string())?;
                file.as_file().sync_all().map_err(|e| e.to_string())?;
                // Do not overwrite an edit made by another application during the merge.
                reject_symlink(&path)?;
                let current = if path.exists() {
                    Some(read_bounded(&path)?)
                } else {
                    None
                };
                if current != previous {
                    return Err("options.txt changed during synchronization".into());
                }
                // All or nothing: a failure after options.txt is replaced restores it, so
                // the report never says "failed" while the preferences were changed.
                let marker = crate::storage::safe_relative(&directory, FULLSCREEN_PENDING)?;
                let had_marker = marker.exists();
                stage_fullscreen(&directory, &output)?;
                let undo_marker = || {
                    if !had_marker {
                        let _ = fs::remove_file(&marker);
                    }
                };
                if let Err(error) = file.persist(&path) {
                    undo_marker();
                    return Err(error.to_string());
                }
                #[cfg(feature = "network")]
                if let Err(error) = inheritance::clear_pending(&directory) {
                    let restored = match &previous {
                        Some(bytes) => {
                            crate::mod_settings::atomic(&path, bytes, Some(output.as_bytes()))
                        }
                        None if read_bounded(&path).ok().as_deref() == Some(output.as_bytes()) => {
                            fs::remove_file(&path).map_err(|e| e.to_string())
                        }
                        None => Err("options.txt changed during synchronization".into()),
                    };
                    undo_marker();
                    return Err(match restored {
                        Ok(()) => error,
                        Err(undo) => format!("{error}; options.txt could not be restored: {undo}"),
                    });
                }
                Ok::<_, String>(())
            })();
            match result {
                Ok(()) => report.applied += 1,
                Err(error) => {
                    report.failed += 1;
                    if report.errors.len() < 20 {
                        report.errors.push(format!("{name}: {error}"));
                    }
                }
            }
            progress(ApplyProgress {
                completed: index + 1,
                total,
                instance: name,
            });
        }
        Ok(report)
    }
}
fn merge_options(
    profile: &SharedSettings,
    minecraft: &str,
    previous: &str,
) -> Result<String, String> {
    // Never pretend an older options file has gone through Minecraft's own data fixes.
    // Those fixes can reset the graphics API/preset; let the game migrate it once first.
    if needs_migration(minecraft, previous) {
        return Err(
            "Launch Minecraft once to update options.txt, then apply this profile again".into(),
        );
    }
    merge_values(profile, minecraft, previous, true)
}
fn needs_migration(minecraft: &str, previous: &str) -> bool {
    video::schema(minecraft) > 2558
        && !previous.trim().is_empty()
        && previous
            .lines()
            .filter_map(|line| line.strip_prefix("version:"))
            .next_back()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(0)
            < video::schema(minecraft)
}
fn merge_values(
    profile: &SharedSettings,
    minecraft: &str,
    previous: &str,
    add_version: bool,
) -> Result<String, String> {
    let exported = profile.options_for(minecraft)?;
    let required_schema = video::schema(minecraft);
    let replacements: BTreeMap<_, _> = exported
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| *key != "version")
        .collect();
    let mut output = String::new();
    let mut has_version = false;
    for line in previous.lines() {
        if let Some((key, _)) = line.split_once(':') {
            has_version |= key == "version";
            if replacements.contains_key(key)
                || (key == "fullscreenResolution"
                    && profile.values.get(key).is_some_and(String::is_empty)
                    && video::release(minecraft).is_some_and(|v| v >= 11300))
            {
                continue;
            }
        }
        output.push_str(line);
        output.push('\n');
    }
    if add_version && !has_version && !legacy_version(minecraft) {
        output.push_str(&format!("version:{required_schema}\n"));
    }
    for (key, value) in replacements {
        output.push_str(key);
        output.push(':');
        output.push_str(value);
        output.push('\n');
    }
    if output.len() as u64 > LIMIT {
        return Err("options.txt exceeds 256 KiB after synchronization".into());
    }
    Ok(output)
}
fn reject_symlink(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(format!("Symbolic link not allowed: {}", path.display()));
    }
    Ok(())
}
fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    reject_symlink(path)?;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Minecraft settings exceeds 256 KiB".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, InstanceStore};
    #[test]
    fn explicit_sync_merges_shared_values_preserves_other_options_and_skips_busy_instances() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let instances = InstanceStore::new(paths.clone());
        for (name, version) in [
            ("modern", "26.3"),
            ("legacy", "1.12.2"),
            ("busy", "26.3"),
            ("missing", "26.3"),
        ] {
            instances
                .create(&Instance::new(name.into(), version.into()))
                .unwrap();
        }
        let previous = "version:5023\r\nfov:0.2\r\nfov:0.1\r\nrenderDistance:32\r\nresourcePacks:[\"file/test.zip\"]\r\nlastServer:host:25565\r\nkey_mod.keep:key.keyboard.m\r\n";
        for name in ["modern", "legacy", "busy"] {
            fs::write(paths.instances().join(name).join("options.txt"), previous).unwrap();
        }
        let mut profile =
            SharedSettings::from_options("fov:0.5\nkey_key.forward:key.keyboard.w\n").unwrap();
        profile.enabled = false; // Future inheritance and explicit application are independent.
        let mut events = Vec::new();
        let report = SettingsStore::new(paths.clone())
            .apply_existing(
                &profile,
                |name| {
                    if name == "busy" {
                        Err("running".into())
                    } else {
                        Ok(())
                    }
                },
                |_| {},
            )
            .unwrap();
        assert_eq!((report.applied, report.failed), (3, 1));
        let output = fs::read_to_string(paths.instances().join("modern/options.txt")).unwrap();
        assert_eq!(output.matches("fov:").count(), 1);
        for retained in [
            "version:5023",
            "renderDistance:12",
            "resourcePacks:[\"file/test.zip\"]",
            "lastServer:host:25565",
            "key_mod.keep:key.keyboard.m",
            "fov:0.5",
            "key_key.forward:key.keyboard.w",
        ] {
            assert!(output.contains(retained), "{retained}");
        }
        assert!(
            fs::read_to_string(paths.instances().join("legacy/options.txt"))
                .unwrap()
                .contains("key_key.forward:17\n")
        );
        assert!(paths.instances().join("missing/options.txt").is_file());
        assert_eq!(
            fs::read_to_string(paths.instances().join("busy/options.txt")).unwrap(),
            previous
        );
        // Progress also includes skipped entries, so the operation always reaches total.
        let events_cell = std::cell::RefCell::new(&mut events);
        SettingsStore::new(paths)
            .apply_existing(
                &profile,
                |_| Ok(()),
                |value| events_cell.borrow_mut().push(value),
            )
            .unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events.last().unwrap().completed, 4);
        assert_eq!(events.last().unwrap().total, 4);
    }
    #[test]
    fn sync_reports_corrupt_and_oversized_options_without_overwriting_them() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let instances = InstanceStore::new(paths.clone());
        for name in ["bad-utf8", "large", "corrupt"] {
            instances
                .create(&Instance::new(name.into(), "26.3".into()))
                .unwrap();
        }
        let bad = paths.instances().join("bad-utf8/options.txt");
        let large = paths.instances().join("large/options.txt");
        fs::write(&bad, [0xff]).unwrap();
        fs::write(&large, vec![b'x'; LIMIT as usize + 1]).unwrap();
        fs::write(paths.instances().join("corrupt/instance.json"), "{broken").unwrap();
        let report = SettingsStore::new(paths)
            .apply_existing(&SharedSettings::default(), |_| Ok(()), |_| {})
            .unwrap();
        assert_eq!((report.applied, report.failed), (0, 3));
        assert_eq!(fs::read(bad).unwrap(), [0xff]);
        assert_eq!(fs::metadata(large).unwrap().len(), LIMIT + 1);
    }
    /// Review A4: a failed instance keeps its original options.txt and marker state.
    #[test]
    fn failed_explicit_apply_leaves_options_unchanged() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let instances = InstanceStore::new(paths.clone());
        instances
            .create(&Instance::new("marker".into(), "26.3".into()))
            .unwrap();
        let directory = instances.directory("marker").unwrap();
        let options = directory.join("options.txt");
        let original = b"version:5023\nfullscreen:false\nexclusiveFullscreen:true\n";
        fs::write(&options, original).unwrap();
        // The fullscreen marker cannot be published over a directory.
        fs::create_dir(directory.join(FULLSCREEN_PENDING)).unwrap();
        let store = SettingsStore::new(paths);
        let report = store
            .apply_existing(&SharedSettings::default(), |_| Ok(()), |_| {})
            .unwrap();
        assert_eq!((report.applied, report.failed), (0, 1));
        assert_eq!(fs::read(&options).unwrap(), original);
        #[cfg(all(windows, feature = "network"))]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // The inheritance snapshot cannot be removed: options.txt is restored too.
            fs::remove_dir(directory.join(FULLSCREEN_PENDING)).unwrap();
            let pending = directory.join(".noxmera-minecraft-settings.json");
            fs::write(&pending, b"{}").unwrap();
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(3)
                .open(&pending)
                .unwrap();
            let report = store
                .apply_existing(&SharedSettings::default(), |_| Ok(()), |_| {})
                .unwrap();
            drop(held);
            assert_eq!((report.applied, report.failed), (0, 1));
            assert_eq!(fs::read(&options).unwrap(), original);
            assert!(!directory.join(FULLSCREEN_PENDING).exists());
            assert!(pending.is_file());
        }
    }
    #[test]
    fn saved_profiles_drop_mod_keybinds_and_reject_new_ones() {
        let mut json = serde_json::to_value(SharedSettings::default()).unwrap();
        json["values"]["key_gui.xaero_enlarge_map"] = "key.keyboard.n".into();
        json["values"]["key_key.freecam.toggle"] = "key.keyboard.f4".into();
        let profile: SharedSettings = serde_json::from_value(json).unwrap();
        assert!(profile.values.keys().all(|key| known(key)));
        assert_eq!(profile.values["key_key.forward"], "key.keyboard.w");
        profile.validate().unwrap();
        let mut modded = profile.clone();
        modded
            .values
            .insert("key_gui.xaero_enlarge_map".into(), "key.keyboard.n".into());
        assert!(modded.validate().is_err());
    }
    #[test]
    fn imports_only_shared_categories_and_last_duplicate_wins() {
        let profile=SharedSettings::from_options("version:5023\r\nfov:0.0\r\nfov:0.5\r\nmouseSensitivity:0.06582856514084508\r\nresourcePacks:[\"file/example.zip\"]\nlastServer:host:25565\nrenderDistance:32\nsoundCategory_music:0.25\nkey_gui.xaero_open_map:key.keyboard.m\n").unwrap();
        assert_eq!(profile.values["fov"], "0.5");
        assert_eq!(profile.values["soundCategory_music"], "0.25");
        for excluded in [
            "version",
            "resourcePacks",
            "lastServer",
            "key_gui.xaero_open_map",
        ] {
            assert!(!profile.values.contains_key(excluded));
        }
        let output = profile.options_for("26.3").unwrap();
        assert!(output.starts_with("version:5023\n"));
        assert!(!output.contains("key_gui.xaero_open_map:"));
    }
    #[test]
    fn foreign_mod_bindings_do_not_block_vanilla_sync_or_change_the_source() {
        let options = "mouseSensitivity:0.75\nkey_key.forward:key.keyboard.w\nkey_simplemagnets.keys.toggle:key.keyboard.m:IN_GAME\nkey_other.action:CTRL:key.keyboard.r\nkey_key.jei.showRecipe:unsupported:format\n";
        let profile = SharedSettings::from_options(options).unwrap();
        assert_eq!(profile.values["mouseSensitivity"], "0.75");
        assert_eq!(profile.values["key_key.forward"], "key.keyboard.w");
        assert!(profile.values.keys().all(|key| known(key)));
        let versioned = format!("version:{}\n{options}", video::schema("1.21.1"));
        let merged = merge_options(&profile, "1.21.1", &versioned).unwrap();
        assert!(merged.contains("key_simplemagnets.keys.toggle:key.keyboard.m:IN_GAME\n"));
        assert!(merged.contains("key_other.action:CTRL:key.keyboard.r\n"));
    }
    #[test]
    fn values_are_converted_and_checked_in_minecraft_units() {
        let fov = &DEFINITIONS[0];
        let sens = &DEFINITIONS[1];
        assert_eq!(fov.parse_display("90").unwrap(), "0.5");
        assert_eq!(fov.display_value("0"), "70");
        assert_eq!(sens.parse_display("13").unwrap(), "0.065");
        assert_eq!(sens.display_value("0.5"), "100");
        let exact = "0.06582856514084508";
        assert_eq!(
            sens.edit_value(exact, &sens.display_value(exact)).unwrap(),
            exact
        );
        assert_eq!(sens.edit_value(exact, "13").unwrap(), "0.065");
        for value in ["NaN", "inf", "111", "29", "a\nfov:0"] {
            assert!(fov.parse_display(value).is_err(), "{value}");
        }
        for text in [
            "fov:NaN",
            "showSubtitles:yes",
            "narrator:4",
            "soundCategory_music:2",
            "key_key.forward:key.keyboard.w:injected",
            "not an options file",
        ] {
            assert!(SharedSettings::from_options(text).is_err(), "{text}");
        }
    }
    #[test]
    fn live_sync_reading_leaves_out_only_values_mods_widened() {
        // A mod raised the render distance past vanilla's 32; the last duplicate wins.
        let text =
            "version:3955\nrenderDistance:12\nfov:0.5\nrenderDistance:61\nshowSubtitles:true\n";
        assert_eq!(
            SharedSettings::from_options(text).unwrap_err(),
            "Invalid Minecraft setting: renderDistance"
        );
        let present = SharedSettings::from_options_present(text).unwrap();
        assert!(!present.values.contains_key("renderDistance"));
        assert_eq!(present.values["fov"], "0.5");
        assert_eq!(present.values["showSubtitles"], "true");
    }
    #[test]
    fn generated_keybinds_are_grouped_valid_and_only_reach_versions_that_have_them() {
        let mut seen = std::collections::BTreeSet::new();
        for k in KEYBINDS {
            assert!(seen.insert(k.key), "{}", k.key);
            assert!(GROUPS.iter().any(|(id, _, _)| *id == k.group), "{}", k.key);
            assert!(valid_key(k.default), "{}", k.key);
            assert!(!k.english.is_empty() && !k.spanish.is_empty());
            assert!(k.since.is_none_or(|v| video::release(v).is_some()));
        }
        assert_eq!(
            keybind("key_key.sneak").unwrap().default,
            "key.keyboard.left.shift"
        );
        assert_eq!(keybind("key_key.debug.overlay").unwrap().group, "debug");
        let profile = SharedSettings::default();
        let old = profile.options_for("1.21.1").unwrap();
        assert!(old.contains("key_key.jump:key.keyboard.space\n"));
        assert!(!old.contains("key_key.debug.overlay"));
        assert!(!old.contains("key_key.friends"));
        let debug = profile.options_for("1.21.11").unwrap();
        assert!(debug.contains("key_key.debug.overlay:key.keyboard.f3\n"));
        assert!(!debug.contains("key_key.friends"));
        assert!(
            profile
                .options_for("26.2")
                .unwrap()
                .contains("key_key.friends:key.keyboard.o\n")
        );
        assert!(
            !profile
                .options_for("26.2")
                .unwrap()
                .contains("improvedTransparency:key")
        );
        assert!(
            profile
                .options_for("26.3")
                .unwrap()
                .contains("key_key.debug.improvedTransparency:key.keyboard.x\n")
        );
    }
    #[test]
    fn legacy_keybindings_roundtrip_without_losing_mouse_buttons() {
        let profile = SharedSettings::from_options(
            "key_key.forward:17\nkey_key.attack:-100\nkey_key.sneak:42\nkey_key.inventory:-97\nkey_key.swapHands:33\n",
        )
        .unwrap();
        assert_eq!(profile.values["key_key.forward"], "key.keyboard.w");
        assert_eq!(profile.values["key_key.inventory"], "key.mouse.4");
        assert_eq!(profile.values["key_key.swapOffhand"], "key.keyboard.f");
        for version in [
            "1.7.10",
            "1.12.2",
            "1.12.2-pre1",
            "16w32a",
            "17w42a",
            "b1.7.3",
        ] {
            let output = profile.options_for(version).unwrap();
            assert!(output.contains("key_key.forward:17\n"), "{version}");
            assert!(output.contains("key_key.attack:-100\n"));
            // The off hand (and its key) exists since 1.9; weekly snapshots get only common keys.
            assert_eq!(
                output.contains("key_key.swapHands:33\n"),
                version.starts_with("1.12"),
                "{version}"
            );
            assert!(!output.contains("key.keyboard."));
        }
        for version in ["1.13", "1.21.11", "26.3", "17w43a"] {
            assert!(
                profile
                    .options_for(version)
                    .unwrap()
                    .contains("key_key.forward:key.keyboard.w\n")
            );
        }
    }
    #[test]
    fn inherited_only_when_enabled_and_existing_instances_are_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let instances = InstanceStore::new(paths.clone());
        let settings = SettingsStore::new(paths.clone());
        instances
            .create(&Instance::new("existing".into(), "26.3".into()))
            .unwrap();
        let existing = paths.instances().join("existing/options.txt");
        fs::write(&existing, "fov:0.25\n").unwrap();
        let mut profile = SharedSettings::from_options("fov:0.5\nshowSubtitles:true\n").unwrap();
        settings.save(&profile).unwrap();
        instances
            .create(&Instance::new("new".into(), "26.3".into()))
            .unwrap();
        let output = fs::read_to_string(paths.instances().join("new/options.txt")).unwrap();
        assert!(output.contains("fov:0.5\n") && output.contains("showSubtitles:true\n"));
        assert_eq!(fs::read_to_string(&existing).unwrap(), "fov:0.25\n");
        profile.enabled = false;
        settings.save(&profile).unwrap();
        instances
            .create(&Instance::new("disabled".into(), "26.3".into()))
            .unwrap();
        assert!(!paths.instances().join("disabled/options.txt").exists());
        assert!(!settings.load().unwrap().unwrap().enabled);
    }
    #[test]
    fn invalid_profile_and_failed_creation_leave_no_half_created_instance() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let store = InstanceStore::new(paths.clone());
        fs::write(temp.path().join("minecraft-settings.json"), "{broken").unwrap();
        assert!(
            store
                .create(&Instance::new("broken".into(), "26.3".into()))
                .is_err()
        );
        assert!(!paths.instances().join("broken").exists());
        SettingsStore::new(paths.clone())
            .save(&SharedSettings::default())
            .unwrap();
        let mut instance = Instance::new("oversized".into(), "26.3".into());
        instance.extra.insert(
            "large".into(),
            serde_json::Value::String("a".repeat(300_000)),
        );
        assert!(store.create(&instance).is_err());
        assert!(!paths.instances().join("oversized").exists());
    }
    #[test]
    fn unsaved_profile_does_not_change_creation_and_reads_are_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let settings = SettingsStore::new(paths.clone());
        assert!(settings.load().unwrap().is_none());
        InstanceStore::new(paths.clone())
            .create(&Instance::new("vanilla".into(), "26.3".into()))
            .unwrap();
        assert!(!paths.instances().join("vanilla/options.txt").exists());
        let source = temp.path().join("large.txt");
        fs::write(&source, vec![b'a'; LIMIT as usize + 1]).unwrap();
        assert!(settings.import(&source).is_err());
        let mut profile = SharedSettings::default();
        profile.values.insert("version".into(), "5023".into());
        assert!(settings.save(&profile).is_err());
        assert!(settings.load().unwrap().is_none());
    }
    #[cfg(unix)]
    #[test]
    fn profiles_cannot_read_or_overwrite_symbolic_links() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("external");
        fs::write(&source, "keep me").unwrap();
        std::os::unix::fs::symlink(&source, temp.path().join("minecraft-settings.json")).unwrap();
        let settings = SettingsStore::new(LauncherPaths::new(temp.path()));
        assert!(settings.load().is_err());
        assert!(settings.save(&SharedSettings::default()).is_err());
        assert_eq!(fs::read_to_string(source).unwrap(), "keep me");
    }
}
