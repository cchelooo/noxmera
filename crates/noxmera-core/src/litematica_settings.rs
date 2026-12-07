//! Shared Litematica (malilib) preferences, edited like the in-game config
//! screen: Generic, Info Overlays, Visuals, Colors and Hotkeys. Never paths,
//! schematics, placements or selections. Every Litematica from 1.16.5 to 26.3
//! stores them in `config/litematica.json`; malilib reads a partial file and
//! keeps defaults for the rest, so only options set here are written.
//! `definitions.json` comes from the jars (scripts/litematica): types,
//! defaults, choices and the version from which a boolean has its own hotkey.
use crate::mod_settings::{LIMIT, atomic, compatibility::Selection, read};
use crate::{InstanceStore, LauncherPaths, storage::safe_relative};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::OnceLock,
};
mod keys;
#[cfg(test)]
mod tests;

pub const PENDING: &str = ".noxmera-litematica-settings.json";
const CONFIG: &str = "config/litematica.json";
const PROFILE: &str = "litematica-settings.json";
pub const HOTKEYS: &str = "Hotkeys";
/// In the order of Litematica's own config screen.
pub const CATEGORIES: [&str; 5] = ["Generic", "InfoOverlays", "Visuals", "Colors", HOTKEYS];
const MAX_KEYS: usize = 8;
const MAX_OPTIONS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bool,
    /// A boolean with its own hotkey (an object in newer Litematica).
    Toggle,
    Integer,
    Number,
    String,
    Color,
    Choice,
    Hotkey,
}
#[derive(Debug, Deserialize)]
pub struct Choice {
    pub value: String,
    pub english: String,
    pub spanish: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    pub category: String,
    pub name: String,
    pub english: String,
    pub spanish: String,
    pub description: String,
    pub spanish_description: String,
    pub kind: Kind,
    pub default: Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub choices: Vec<Choice>,
    /// Default keys of a toggle's hotkey.
    #[serde(default)]
    pub keys: Option<String>,
    /// First Litematica version storing this boolean as `{enabled, hotkey}`.
    #[serde(default)]
    pub toggle_since: Option<String>,
}
/// Options of the newest inspected Litematica, minus machine-specific ones.
pub fn definitions() -> &'static [Definition] {
    static DATA: OnceLock<Vec<Definition>> = OnceLock::new();
    DATA.get_or_init(|| {
        let all: Vec<Definition> =
            serde_json::from_str(include_str!("litematica_settings/definitions.json"))
                .expect("audited Litematica definitions");
        all.into_iter().filter(|d| !private(&d.name)).collect()
    })
}
pub fn definition(category: &str, name: &str) -> Option<&'static Definition> {
    definitions()
        .iter()
        .find(|d| d.category == category && d.name == name)
}
impl Definition {
    /// The value an instance has when nothing sets it, in the profile's shape.
    pub fn default_value(&self) -> Value {
        match self.kind {
            Kind::Toggle => json!({
                "enabled": self.default,
                "hotkey": {"keys": self.keys.clone().unwrap_or_default()},
            }),
            Kind::Hotkey => json!({"keys": self.default}),
            _ => self.default.clone(),
        }
    }
    fn accepts(&self, value: &Value) -> bool {
        let number = |n: f64| {
            n.is_finite()
                && self.min.is_none_or(|min| n >= min)
                && self.max.is_none_or(|max| n <= max)
        };
        match self.kind {
            Kind::Bool | Kind::Toggle => {
                value.is_boolean()
                    || value.as_object().is_some_and(|object| {
                        object.len() == 2
                            && object.get("enabled").is_some_and(Value::is_boolean)
                            && object.get("hotkey").is_some_and(valid_hotkey)
                    })
            }
            Kind::Integer => value.as_i64().is_some_and(|n| number(n as f64)),
            Kind::Number => value.as_f64().is_some_and(number),
            Kind::String => value.as_str().is_some_and(valid_text),
            Kind::Color => value.as_str().is_some_and(valid_color),
            Kind::Choice => value
                .as_str()
                .is_some_and(|v| self.choices.iter().any(|c| c.value == v)),
            Kind::Hotkey => valid_hotkey(value),
        }
    }
}
/// `addSelectionBox` → `Add selection box`, for options without a definition.
pub fn label(name: &str) -> String {
    let mut out = String::new();
    for (index, c) in name.chars().enumerate() {
        if index == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_ascii_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub schema: u32,
    pub enabled: bool,
    /// Category → option → value as malilib stores it. Only options set here
    /// are written; the rest keep each instance's own value.
    pub values: BTreeMap<String, BTreeMap<String, Value>>,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            schema: 1,
            enabled: true,
            values: BTreeMap::new(),
        }
    }
}
/// Saved profiles and pending snapshots; ignores the per-tab switch that
/// early test builds stored as `categories`.
fn read_profile(bytes: &[u8]) -> Result<Profile, String> {
    let mut value: Value =
        serde_json::from_slice(bytes).map_err(|_| "Unsupported Litematica profile".to_owned())?;
    if let Some(object) = value.as_object_mut() {
        object.remove("categories");
    }
    serde_json::from_value(value).map_err(|_| "Unsupported Litematica profile".to_owned())
}

/// Machine-specific options are never shared (custom schematic folders).
fn private(option: &str) -> bool {
    let lower = option.to_ascii_lowercase();
    lower.contains("directory") || lower.contains("path") || lower.contains("folder")
}
fn valid_option(option: &str) -> bool {
    (1..=64).contains(&option.len())
        && option
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !private(option)
}
fn valid_text(value: &str) -> bool {
    value.len() <= 512 && !value.chars().any(char::is_control)
}
/// `#RRGGBB` or `#AARRGGBB`, as malilib writes colors.
pub fn valid_color(value: &str) -> bool {
    value
        .strip_prefix('#')
        .is_some_and(|hex| matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn known_key(name: &str) -> bool {
    keys::LEGACY.contains(&name)
        || keys::CURRENT.contains(&name)
        || keys::RENAMED.iter().any(|(_, current)| *current == name)
        || name
            .strip_prefix("BUTTON_")
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=8).contains(&n))
}
/// A key captured as Minecraft names it (`key.keyboard.left.control`,
/// `key.mouse.left`) in malilib's legacy spelling (`LEFT_CONTROL`, `BUTTON_1`).
pub fn key_from_minecraft(value: &str) -> Option<String> {
    if let Some(mouse) = value.strip_prefix("key.mouse.") {
        let number = match mouse {
            "left" => 1,
            "right" => 2,
            "middle" => 3,
            other => other.parse::<u8>().ok()?,
        };
        return (1..=8)
            .contains(&number)
            .then(|| format!("BUTTON_{number}"));
    }
    let key = value.strip_prefix("key.keyboard.")?;
    let name = match key {
        "left.win" => "LEFT_SUPER".to_owned(),
        "right.win" => "RIGHT_SUPER".to_owned(),
        key => match key.strip_prefix("keypad.") {
            Some(rest) => format!("KP_{}", rest.replace('.', "_").to_ascii_uppercase()),
            None => key.replace('.', "_").to_ascii_uppercase(),
        },
    };
    keys::LEGACY.contains(&name.as_str()).then_some(name)
}
/// `LEFT_CONTROL,M` → `LEFT CONTROL + M`, like Litematica shows them
/// (in the spelling most versions use).
pub fn keys_label(keys: &str) -> String {
    canonical(keys)
        .split(',')
        .map(|key| key.replace('_', " "))
        .collect::<Vec<_>>()
        .join(" + ")
}
/// `""` (unbound) or up to eight distinct malilib key names joined by commas.
pub fn valid_keys(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let parts: Vec<_> = value.split(',').collect();
    parts.len() <= MAX_KEYS
        && parts.iter().all(|part| known_key(part))
        && parts.iter().collect::<BTreeSet<_>>().len() == parts.len()
}
fn valid_hotkey(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object.len() <= 2
        && object
            .get("keys")
            .and_then(Value::as_str)
            .is_some_and(valid_keys)
        && object.get("settings").is_none_or(|settings| {
            settings.as_object().is_some_and(|settings| {
                settings.len() <= 16
                    && settings.iter().all(|(name, value)| {
                        valid_option(name)
                            && (value.is_boolean()
                                || value.as_str().is_some_and(|s| s.len() <= 32)
                                || value.is_number())
                    })
            })
        })
        && object.keys().all(|key| key == "keys" || key == "settings")
}
/// Options of other Litematica versions, without a definition here.
fn valid_unknown(category: &str, value: &Value) -> bool {
    if category == HOTKEYS {
        return valid_hotkey(value);
    }
    match value {
        Value::Bool(_) => true,
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::String(s) => valid_text(s),
        Value::Object(object) => {
            object.len() == 2
                && object.get("enabled").is_some_and(Value::is_boolean)
                && object.get("hotkey").is_some_and(valid_hotkey)
        }
        _ => false,
    }
}
fn valid_value(category: &str, option: &str, value: &Value) -> bool {
    match definition(category, option) {
        Some(d) => d.accepts(value),
        None => valid_unknown(category, value),
    }
}

/// Key names in their pre-26.3 spelling, which every inspected malilib reads.
fn canonical(keys: &str) -> String {
    keys.split(',')
        .map(|key| {
            keys::RENAMED
                .iter()
                .find(|(_, current)| *current == key)
                .map_or(key, |(legacy, _)| *legacy)
        })
        .collect::<Vec<_>>()
        .join(",")
}
/// For a target malilib: current names on 26.3+, legacy names before (None
/// when a key does not exist there, e.g. a media key).
fn for_target(keys: &str, modern: bool) -> Option<String> {
    if keys.is_empty() {
        return Some(String::new());
    }
    keys.split(',')
        .map(|key| {
            if modern {
                Some(
                    keys::RENAMED
                        .iter()
                        .find(|(legacy, _)| *legacy == key)
                        .map_or(key, |(_, current)| *current)
                        .to_owned(),
                )
            } else {
                let key = canonical(key);
                (keys::LEGACY.contains(&key.as_str()) || key.starts_with("BUTTON_")).then_some(key)
            }
        })
        .collect::<Option<Vec<_>>>()
        .map(|keys| keys.join(","))
}
fn map_hotkey(value: &mut Value, map: &dyn Fn(&str) -> Option<String>) -> bool {
    match value {
        Value::Object(object) if object.contains_key("keys") => {
            let Some(keys) = object.get("keys").and_then(Value::as_str).and_then(map) else {
                return false;
            };
            object.insert("keys".into(), keys.into());
            true
        }
        Value::Object(object) if object.contains_key("hotkey") => object
            .get_mut("hotkey")
            .is_some_and(|hotkey| map_hotkey(hotkey, map)),
        _ => true,
    }
}
fn same_shape(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(_), Value::Bool(_))
        | (Value::Number(_), Value::Number(_))
        | (Value::String(_), Value::String(_)) => true,
        (Value::Object(a), Value::Object(b)) => {
            a.contains_key("keys") == b.contains_key("keys")
                && a.contains_key("enabled") == b.contains_key("enabled")
        }
        _ => false,
    }
}
fn parse(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    if bytes.len() as u64 > LIMIT {
        return Err("Litematica config exceeds 256 KiB".into());
    }
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("Litematica config must be an object".into()),
        Err(_) => Err("Litematica: invalid JSON; file kept".into()),
    }
}
fn version_parts(version: &str) -> [u64; 3] {
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().unwrap_or(0));
    [
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ]
}

/// The Litematica of one instance: its version (for value shapes) and the
/// key table of its malilib.
#[derive(Clone, Debug, Default)]
pub(crate) struct Target {
    pub modern_keys: bool,
    pub version: Option<String>,
}
impl Target {
    /// `Some(true)` when this Litematica stores the option as `{enabled, hotkey}`.
    fn toggle(&self, category: &str, option: &str) -> Option<bool> {
        let d = definition(category, option)?;
        if !matches!(d.kind, Kind::Bool | Kind::Toggle) {
            return None;
        }
        Some(match (&d.toggle_since, &self.version) {
            (None, _) => false,
            (Some(since), Some(version)) => version_parts(version) >= version_parts(since),
            (Some(_), None) => return None,
        })
    }
}

impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1 || !self.values.keys().all(|c| CATEGORIES.contains(&c.as_str())) {
            return Err("Unsupported Litematica profile".into());
        }
        for (category, options) in &self.values {
            if options.len() > MAX_OPTIONS {
                return Err("Unsupported Litematica profile".into());
            }
            for (option, value) in options {
                if !valid_option(option) || !valid_value(category, option, value) {
                    return Err(format!("Litematica {option}: invalid value"));
                }
            }
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() as u64 > LIMIT {
            return Err("Litematica profile exceeds 256 KiB".into());
        }
        Ok(())
    }
    pub fn value(&self, category: &str, option: &str) -> Option<&Value> {
        self.values.get(category)?.get(option)
    }
    /// `None` returns the option to each instance's own value.
    pub fn set(
        &mut self,
        category: &str,
        option: &str,
        value: Option<Value>,
    ) -> Result<(), String> {
        if !CATEGORIES.contains(&category) {
            return Err("Unsupported Litematica profile".into());
        }
        let options = self.values.entry(category.into()).or_default();
        match value {
            None => {
                options.remove(option);
            }
            Some(mut value) => {
                map_hotkey(&mut value, &|keys| Some(canonical(keys)));
                if !valid_option(option) || !valid_value(category, option, &value) {
                    if options.is_empty() {
                        self.values.remove(category);
                    }
                    return Err(format!("Litematica {option}: invalid value"));
                }
                options.insert(option.into(), value);
            }
        }
        if self.values.get(category).is_some_and(BTreeMap::is_empty) {
            self.values.remove(category);
        }
        Ok(())
    }
    pub fn hotkey(&self, name: &str) -> Option<&str> {
        self.value(HOTKEYS, name)?
            .get("keys")
            .and_then(Value::as_str)
    }
    /// Keeps a saved hotkey's activation settings; `None` unsets it.
    pub fn set_hotkey(&mut self, name: &str, keys: Option<&str>) -> Result<(), String> {
        let value = keys.map(|keys| {
            let mut value = self
                .value(HOTKEYS, name)
                .cloned()
                .unwrap_or_else(|| json!({}));
            value["keys"] = canonical(keys).into();
            value
        });
        self.set(HOTKEYS, name, value)
    }
    /// Every shareable option of a `litematica.json`; invalid or private ones
    /// are left out instead of failing the whole import.
    pub fn from_config(bytes: &[u8]) -> Result<Self, String> {
        let document = parse(bytes)?;
        let mut profile = Self::default();
        for category in CATEGORIES {
            let Some(Value::Object(options)) = document.get(category) else {
                continue;
            };
            for (option, value) in options {
                if profile.values.get(category).map_or(0, BTreeMap::len) >= MAX_OPTIONS {
                    break;
                }
                let _ = profile.set(category, option, Some(value.clone()));
            }
        }
        if profile.values.is_empty() {
            return Err("No Litematica settings found".into());
        }
        profile.validate()?;
        Ok(profile)
    }
    /// Shared options over an instance's file (or a new one). Hotkeys keep the
    /// instance's own activation settings unless the profile has them; booleans
    /// take the shape that Litematica version uses; anything else whose kind
    /// differs there, or keys that malilib does not know, waits.
    fn merge(
        &self,
        previous: Option<&[u8]>,
        target: &Target,
    ) -> Result<(Vec<u8>, Selection), String> {
        self.validate()?;
        let mut document = previous.map(parse).transpose()?.unwrap_or_default();
        let mut selection = Selection::default();
        for (category, options) in &self.values {
            let section = document
                .entry(category.clone())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .ok_or("Litematica config category must be an object")?;
            for (option, value) in options {
                let key = format!("{category}.{option}");
                let mut value = value.clone();
                if !map_hotkey(&mut value, &|keys| for_target(keys, target.modern_keys)) {
                    selection.deferred.insert(key);
                    continue;
                }
                let toggle = target.toggle(category, option);
                match (section.get_mut(option), &value) {
                    // A boolean over a toggle: only `enabled` changes.
                    (Some(Value::Object(existing)), Value::Bool(enabled))
                        if existing.contains_key("enabled") =>
                    {
                        existing.insert("enabled".into(), (*enabled).into());
                    }
                    // A toggle over an older plain boolean.
                    (Some(existing @ Value::Bool(_)), Value::Object(new))
                        if new.contains_key("enabled") =>
                    {
                        *existing = new["enabled"].clone();
                    }
                    (Some(existing), _) if !same_shape(existing, &value) => {
                        selection.deferred.insert(key);
                        continue;
                    }
                    (Some(Value::Object(existing)), Value::Object(new)) => {
                        for (field, next) in new {
                            if let (Some(Value::Object(old)), Value::Object(new)) =
                                (existing.get_mut(field), next)
                                && field == "hotkey"
                            {
                                old.insert("keys".into(), new["keys"].clone());
                                if let Some(settings) = new.get("settings") {
                                    old.insert("settings".into(), settings.clone());
                                }
                            } else {
                                existing.insert(field.clone(), next.clone());
                            }
                        }
                    }
                    (Some(existing), _) => *existing = value,
                    // New option in this file: the shape of that version.
                    (None, _) => {
                        let written = match (toggle, &value) {
                            (Some(true), Value::Bool(enabled)) => {
                                let mut written = definition(category, option)
                                    .expect("toggle definition")
                                    .default_value();
                                written["enabled"] = (*enabled).into();
                                map_hotkey(&mut written, &|keys| {
                                    for_target(keys, target.modern_keys)
                                });
                                written
                            }
                            (Some(false), Value::Object(new)) => new["enabled"].clone(),
                            _ => value,
                        };
                        section.insert(option.clone(), written);
                    }
                }
                selection.accept(&key);
            }
        }
        let output =
            serde_json::to_vec_pretty(&Value::Object(document)).map_err(|e| e.to_string())?;
        if output.len() as u64 > LIMIT {
            return Err("Litematica config exceeds 256 KiB".into());
        }
        Ok((output, selection))
    }
}

/// Litematica of an instance, when installed (with its malilib key table).
fn installed(directory: &Path) -> Result<Option<Target>, String> {
    let mods = crate::mod_settings::InstalledMods::scan_where(
        directory,
        &["litematica", "malilib"],
        |name| {
            let name = name.to_ascii_lowercase();
            name.contains("litematica") || name.contains("malilib")
        },
    )?;
    let Some(litematica) = mods.get("litematica")? else {
        return Ok(None);
    };
    let modern_keys = match mods.get("malilib")? {
        Some(malilib) => crate::mods::archive(&malilib.path)?
            .by_name("fi/dy/masa/malilib/util/input/KeyCodes.class")
            .is_ok(),
        None => false,
    };
    Ok(Some(Target {
        modern_keys,
        version: Some(litematica.version.clone()),
    }))
}
fn apply_to(profile: &Profile, directory: &Path, target: &Target) -> Result<Selection, String> {
    let path = safe_relative(directory, CONFIG)?;
    let previous = read(&path)?;
    let (output, selection) = profile.merge(previous.as_deref(), target)?;
    if !selection.applied.is_empty() && previous.as_deref() != Some(output.as_slice()) {
        atomic(&path, &output, previous.as_deref())?;
    }
    Ok(selection)
}
fn keep_pending(
    profile: &Profile,
    selection: &Selection,
    path: &Path,
    expected: Option<&[u8]>,
) -> Result<(), String> {
    let mut remaining = profile.clone();
    for (category, options) in &mut remaining.values {
        options.retain(|option, _| selection.deferred.contains(&format!("{category}.{option}")));
    }
    remaining.values.retain(|_, options| !options.is_empty());
    crate::mod_settings::compatibility::pending(
        path,
        expected,
        (!remaining.values.is_empty()).then_some(&remaining),
    )
}

#[derive(Default)]
pub struct ApplyReport {
    pub settings_applied: usize,
    pub settings_pending: usize,
    pub applied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}
pub use crate::minecraft_settings::ApplyProgress;

#[derive(Clone)]
pub struct SettingsStore {
    paths: LauncherPaths,
}
impl SettingsStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }
    pub fn load(&self) -> Result<Option<Profile>, String> {
        read(&self.paths.root().join(PROFILE))?
            .map(|bytes| {
                let profile = read_profile(&bytes)?;
                profile.validate()?;
                Ok(profile)
            })
            .transpose()
    }
    pub fn save(&self, profile: &Profile) -> Result<(), String> {
        profile.validate()?;
        let path = self.paths.root().join(PROFILE);
        let previous = read(&path)?;
        atomic(
            &path,
            &serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?,
            previous.as_deref(),
        )
    }
    pub fn import(&self, path: &Path) -> Result<Profile, String> {
        Profile::from_config(&read(path)?.ok_or("Litematica config not found")?)
    }
    fn inherited(&self) -> Result<Option<Profile>, String> {
        Ok(self.load()?.filter(|p| p.enabled && !p.values.is_empty()))
    }
    /// New instances: the profile waits beside the instance until Litematica
    /// is installed there (applied right away by the callers that can).
    pub fn stage_new(&self, directory: &Path) -> Result<(), String> {
        let inherited = self.inherited()?;
        log::info!(
            "Sync Litematica: saved inheritance active={}",
            inherited.is_some()
        );
        if let Some(profile) = inherited {
            atomic(
                &safe_relative(directory, PENDING)?,
                &serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?,
                None,
            )?;
        }
        Ok(())
    }
    #[cfg(feature = "network")]
    pub(crate) fn apply_saved(&self, directory: &Path) -> Result<Option<Selection>, String> {
        let Some(profile) = self.inherited()? else {
            return Ok(None);
        };
        let Some(target) = installed(directory)? else {
            return Ok(None);
        };
        let journal = crate::mod_settings::Journal::start();
        let selection = apply_to(&profile, directory, &target)?;
        let pending = safe_relative(directory, PENDING)?;
        let old = read(&pending)?;
        journal.consume(|| keep_pending(&profile, &selection, &pending, old.as_deref()))?;
        Ok(Some(selection))
    }
    pub fn apply_existing<G>(
        &self,
        profile: &Profile,
        reserve: impl Fn(&str) -> Result<G, String>,
        progress: impl Fn(ApplyProgress),
    ) -> Result<ApplyReport, String> {
        profile.validate()?;
        let store = InstanceStore::new(self.paths.clone());
        let names = store.names().map_err(|e| e.to_string())?;
        let total = names.len();
        let mut report = ApplyReport::default();
        progress(ApplyProgress {
            total,
            ..Default::default()
        });
        for (index, name) in names.into_iter().enumerate() {
            let result = (|| {
                let _guard = reserve(&name)?;
                let directory = store.directory(&name).map_err(|e| e.to_string())?;
                let Some(target) = installed(&directory)? else {
                    return Ok(None);
                };
                let journal = crate::mod_settings::Journal::start();
                let selection = apply_to(profile, &directory, &target)?;
                // Explicit apply supersedes a not-yet-consumed inheritance snapshot.
                let pending = safe_relative(&directory, PENDING)?;
                let old = read(&pending)?;
                journal.consume(|| keep_pending(profile, &selection, &pending, old.as_deref()))?;
                Ok::<_, String>(Some(selection))
            })();
            match result {
                Ok(Some(selection)) => {
                    report.settings_applied += selection.applied.len();
                    report.settings_pending += selection.deferred.len();
                    if !selection.applied.is_empty() {
                        report.applied += 1;
                    }
                }
                Ok(None) => report.skipped += 1,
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

/// One-shot inheritance, consumed once Litematica is installed in the instance.
pub fn apply_pending(directory: &Path) -> Result<bool, String> {
    Ok(!apply_pending_report(directory)?.applied.is_empty())
}
pub(crate) fn apply_pending_report(directory: &Path) -> Result<Selection, String> {
    let pending = safe_relative(directory, PENDING)?;
    let Some(bytes) = read(&pending)? else {
        return Ok(Default::default());
    };
    let Some(target) = installed(directory)? else {
        return Ok(Default::default());
    };
    let profile = read_profile(&bytes)?;
    let journal = crate::mod_settings::Journal::start();
    let selection = apply_to(&profile, directory, &target)?;
    journal.consume(|| keep_pending(&profile, &selection, &pending, Some(&bytes)))?;
    Ok(selection)
}
