//! Independent, one-shot Minimap and World Map preferences. Never reads map/waypoint data.
use crate::{
    InstanceStore, LauncherPaths,
    mod_settings::{LIMIT, atomic, installed_version, read},
    storage::safe_relative,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
mod adaptive;
mod definitions;
pub use crate::minecraft_settings::ApplyProgress;
pub use definitions::DEFINITIONS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Component {
    Minimap,
    WorldMap,
}
impl Component {
    pub const ALL: [Self; 2] = [Self::Minimap, Self::WorldMap];
    pub fn label(self) -> &'static str {
        match self {
            Self::Minimap => "Minimap",
            Self::WorldMap => "World Map",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Minimap => "xaerominimap",
            Self::WorldMap => "xaeroworldmap",
        }
    }
    fn folder(self) -> &'static str {
        match self {
            Self::Minimap => "minimap",
            Self::WorldMap => "world-map",
        }
    }
    fn legacy_path(self) -> &'static str {
        match self {
            Self::Minimap => "config/xaerominimap.txt",
            Self::WorldMap => "config/xaeroworldmap.txt",
        }
    }
    pub const fn pending(self) -> &'static str {
        match self {
            Self::Minimap => ".noxmera-xaero-minimap-settings.json",
            Self::WorldMap => ".noxmera-xaero-worldmap-settings.json",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Minimap,
    Radar,
    Waypoints,
    WorldMap,
    Keybinds,
}
impl Category {
    pub fn component(self) -> Component {
        if self == Self::WorldMap {
            Component::WorldMap
        } else {
            Component::Minimap
        }
    }
}
#[derive(Clone, Copy)]
pub enum Kind {
    Key,
    Boolean,
    Number { min: f64, max: f64, step: f64 },
    Size,
    Choice(&'static [(&'static str, &'static str)]),
}
#[derive(Clone, Copy)]
enum Codec {
    Identity,
    Zoom,
    Milliseconds,
    AutoScale,
    LegacyMax(u32),
}
pub struct Definition {
    pub key: &'static str,
    pub label: &'static str,
    pub spanish: &'static str,
    pub category: Category,
    pub component: Component,
    pub kind: Kind,
    pub default: &'static str,
    modern: &'static str,
    legacy: Option<(&'static str, Codec)>,
}
impl Definition {
    pub fn versions(&self) -> &'static str {
        match (self.component, self.legacy.is_some()) {
            (Component::Minimap, true) => "23.9 / 26.6",
            (Component::Minimap, false) => "26.6",
            (Component::WorldMap, true) => "1.37 / 1.47",
            (Component::WorldMap, false) => "1.47",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub schema: u32,
    pub enabled: bool,
    pub values: BTreeMap<String, String>,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            schema: 1,
            enabled: true,
            values: DEFINITIONS
                .iter()
                .map(|d| (d.key.into(), d.default.into()))
                .collect(),
        }
    }
}
impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1 || self.values.len() > DEFINITIONS.len() {
            return Err("Unsupported Xaero’s profile".into());
        }
        for (key, value) in &self.values {
            validate_value(key, value)?;
        }
        Ok(())
    }
    /// Import one component into an existing draft so the other map's preferences survive.
    pub fn import_component(&mut self, component: Component, bytes: &[u8]) -> Result<(), String> {
        let text = text(bytes)?;
        let modern = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .any(|(key, _)| {
                DEFINITIONS
                    .iter()
                    .any(|d| d.component == component && d.modern.eq_ignore_ascii_case(key.trim()))
            });
        let mut imported = BTreeMap::new();
        for d in DEFINITIONS.iter().filter(|d| d.component == component) {
            let Some((key, codec)) = key(d, modern) else {
                continue;
            };
            if let Some(value) = value(text, key, modern) {
                let value = decode(d, value, codec)?;
                imported.insert(d.key.to_owned(), value);
            }
        }
        if imported.is_empty() {
            return Err("No supported Xaero’s preferences found in this file".into());
        }
        self.values.extend(imported);
        self.validate()
    }
    /// Only Xaero bindings are imported; Minecraft and other mods stay outside this profile.
    pub fn import_bindings(&mut self, bytes: &[u8]) -> Result<(), String> {
        let text = text(bytes)?;
        let mut imported = BTreeMap::new();
        for d in DEFINITIONS.iter().filter(|d| matches!(d.kind, Kind::Key)) {
            let current = value(text, &format!("key_{}", d.modern), false);
            let old = d
                .legacy
                .and_then(|(key, _)| value(text, &format!("key_{key}"), false));
            if let Some(value) = current.or(old) {
                validate_value(d.key, value)?;
                imported.insert(d.key.to_owned(), value.to_owned());
            }
        }
        if imported.is_empty() {
            return Err("No supported Xaero’s keybindings found in options.txt".into());
        }
        self.values.extend(imported);
        self.validate()
    }
}
pub fn validate_value(key: &str, value: &str) -> Result<(), String> {
    if value.len() > 64 {
        return Err("Xaero’s preference value is too long".into());
    }
    let d = DEFINITIONS
        .iter()
        .find(|d| d.key == key)
        .ok_or("Unknown Xaero’s preference")?;
    let valid = match d.kind {
        Kind::Key => crate::minecraft_settings::valid_key(value),
        Kind::Boolean => matches!(value, "true" | "false"),
        Kind::Choice(options) => options.iter().any(|&(id, _)| id == value),
        Kind::Size => value
            .parse::<u32>()
            .is_ok_and(|v| v == 0 || (55..=250).contains(&v)),
        Kind::Number { min, max, step } => value.parse::<f64>().is_ok_and(|v| {
            v.is_finite()
                && v >= min
                && v <= max
                && ((v - min) / step - ((v - min) / step).round()).abs() < 1e-6
        }),
    };
    if valid {
        Ok(())
    } else {
        Err(format!("{}: invalid value", d.label))
    }
}
fn text(bytes: &[u8]) -> Result<&str, String> {
    if bytes.len() as u64 > LIMIT {
        return Err("Xaero’s config exceeds 256 KiB".into());
    }
    std::str::from_utf8(bytes).map_err(|_| "Xaero’s config is not UTF-8".into())
}
fn value<'a>(text: &'a str, key: &str, modern: bool) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(if modern { '=' } else { ':' }))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
        .next_back()
}
fn key(d: &Definition, modern: bool) -> Option<(&str, Codec)> {
    if matches!(d.kind, Kind::Key) {
        return None;
    }
    if modern {
        Some((d.modern, Codec::Identity))
    } else {
        d.legacy
    }
}
fn decode(d: &Definition, value: &str, codec: Codec) -> Result<String, String> {
    let output = if matches!(d.kind, Kind::Boolean) {
        value.to_owned()
    } else {
        let mut v = value
            .parse::<f64>()
            .map_err(|_| format!("{}: invalid number", d.label))?;
        match codec {
            Codec::Identity => {}
            Codec::Zoom => v += 1.,
            Codec::Milliseconds => v /= 1000.,
            Codec::AutoScale => {
                if v == 0. {
                    v = 1.;
                }
            }
            Codec::LegacyMax(max) => {
                if v > max as f64 {
                    return Err(format!(
                        "{}: value not supported by legacy Xaero’s",
                        d.label
                    ));
                }
            }
        }
        v.to_string()
    };
    validate_value(d.key, &output)?;
    Ok(output)
}
fn encode(value: &str, codec: Codec) -> Option<String> {
    // Range options parse integers; normalize 5.0 / 5e0 to 5. Double options accept it too.
    let canonical = value
        .parse::<f64>()
        .map(|v| v.to_string())
        .unwrap_or_else(|_| value.to_owned());
    Some(match codec {
        Codec::Identity | Codec::AutoScale => canonical,
        Codec::Zoom => (value.parse::<f64>().expect("validated number") - 1.).to_string(),
        Codec::Milliseconds => (value.parse::<f64>().expect("validated number") * 1000.)
            .round()
            .to_string(),
        Codec::LegacyMax(max) => {
            if value.parse::<f64>().expect("validated number") > max as f64 {
                return None;
            }
            canonical
        }
    })
}
fn merge(
    profile: &Profile,
    component: Component,
    previous: &[u8],
    modern: bool,
) -> Result<Vec<u8>, String> {
    profile.validate()?;
    let text = text(previous)?;
    let mut edits = BTreeMap::new();
    for d in DEFINITIONS.iter().filter(|d| d.component == component) {
        if let (Some((key, codec)), Some(value)) = (key(d, modern), profile.values.get(d.key))
            && let Some(value) = encode(value, codec)
        {
            edits.insert(key, value);
        }
    }
    let separator = if modern { " = " } else { ":" };
    let mut output = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            let Some((key, _)) = line.split_once(if modern { '=' } else { ':' }) else {
                return Err("Malformed Xaero’s config; file kept".into());
            };
            if edits.keys().any(|k| k.eq_ignore_ascii_case(key.trim())) {
                continue;
            }
        }
        output.push_str(line);
        output.push('\n');
    }
    for (key, value) in edits {
        output.push_str(key);
        output.push_str(separator);
        output.push_str(&value);
        output.push('\n');
    }
    if output.len() as u64 > LIMIT {
        return Err("Xaero’s config exceeds 256 KiB".into());
    }
    Ok(output.into_bytes())
}
fn modern(component: Component, version: &str) -> Result<bool, String> {
    let release = version.split(['+', '-']).next().unwrap_or(version);
    match (component, release) {
        (Component::Minimap, "23.9.7") | (Component::WorldMap, "1.37.8") => Ok(false),
        (Component::Minimap, "26.6.0" | "26.6.1") | (Component::WorldMap, "1.47.0" | "1.47.1") => {
            Ok(true)
        }
        _ => Err(format!(
            "{} {version}: unverified config format; file kept",
            component.label()
        )),
    }
}
fn target(directory: &Path, component: Component, modern: bool) -> Result<PathBuf, String> {
    if !modern {
        return safe_relative(directory, component.legacy_path());
    }
    let client = safe_relative(
        directory,
        &format!("config/xaero/{}/client.cfg", component.folder()),
    )?;
    let bytes = read(&client)?;
    if let Some(bytes) = &bytes {
        for line in text(bytes)?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            if !line.contains('=') {
                return Err("Malformed Xaero’s active profile selection; files kept".into());
            }
        }
    }
    let selected = bytes
        .as_deref()
        .map(text)
        .transpose()?
        .and_then(|t| value(t, "current_profile", true))
        .unwrap_or("default");
    if selected.len() > 128 {
        return Err("Xaero’s profile name is too long".into());
    }
    crate::storage::validate_portable_name(selected)?;
    safe_relative(
        directory,
        &format!(
            "config/xaero/{}/profiles/{selected}.cfg",
            component.folder()
        ),
    )
}
/// Read the selected profile for each installed map, leaving absent components at defaults.
/// `defaults: false` keeps only what the files hold (live Sync).
pub(crate) fn import_instance_as(
    directory: &Path,
    installed: &crate::mod_settings::InstalledMods,
    defaults: bool,
) -> Result<(Profile, Vec<Component>), String> {
    let mut profile = Profile::default();
    if !defaults {
        profile.values.clear();
    }
    let mut found = Vec::new();
    for component in Component::ALL {
        let Some(module) = installed.get(component.id())? else {
            continue;
        };
        let Some((modern, _)) = adaptive::format_installed(directory, component, module)? else {
            return Err("Unsupported Xaero’s settings format".into());
        };
        let path = target(directory, component, modern)?;
        if let Some(bytes) = read(&path)? {
            profile.import_component(component, &bytes)?;
            found.push(component);
        }
    }
    if !found.is_empty()
        && let Some(bytes) = read(&safe_relative(directory, "options.txt")?)?
    {
        // Missing keybinds are normal in an instance that has not generated them yet.
        let mut keys = Profile {
            schema: 1,
            enabled: true,
            values: BTreeMap::new(),
        };
        match keys.import_bindings(&bytes) {
            Ok(()) => profile
                .values
                .extend(keys.values.into_iter().filter(|(key, _)| {
                    DEFINITIONS
                        .iter()
                        .any(|d| d.key == key && found.contains(&d.component))
                })),
            Err(error) if error == "No supported Xaero’s keybindings found in options.txt" => {}
            Err(error) => return Err(error),
        }
    }
    profile.validate()?;
    Ok((profile, found))
}
#[cfg(test)]
fn apply_component(
    directory: &Path,
    component: Component,
    profile: &Profile,
) -> Result<bool, String> {
    Ok(apply_component_report(directory, component, profile)?
        .is_some_and(|s| !s.applied.is_empty()))
}
fn apply_component_report(
    directory: &Path,
    component: Component,
    profile: &Profile,
) -> Result<Option<crate::mod_settings::compatibility::Selection>, String> {
    let Some(version) = installed_version(directory, component.id())? else {
        return Ok(None);
    };
    let Some((modern, verified)) = adaptive::format(directory, component, &version)? else {
        let keys = profile.values.keys().filter(|key| {
            DEFINITIONS
                .iter()
                .any(|d| d.key == key.as_str() && d.component == component)
        });
        return Ok(Some(
            crate::mod_settings::compatibility::Selection::waiting(keys),
        ));
    };
    let path = target(directory, component, modern)?;
    let previous = read(&path)?;
    let (filtered, mut selection) = adaptive::filter(
        profile,
        component,
        previous.as_deref().unwrap_or_default(),
        modern,
        verified,
    )?;
    let output = merge(
        &filtered,
        component,
        previous.as_deref().unwrap_or_default(),
        modern,
    )?;
    let bindings_path = safe_relative(directory, "options.txt")?;
    let has_minimap = component == Component::WorldMap
        && installed_version(directory, Component::Minimap.id())?.is_some();
    let mut edits = binding_edits(profile, component, modern, has_minimap);
    let old = if edits.is_empty() {
        None
    } else {
        read(&bindings_path)?
    };
    adaptive::filter_bindings(
        &mut edits,
        old.as_deref().unwrap_or_default(),
        &mut selection,
        profile,
        component,
        modern,
        // Audited versions and builds whose option and key-registration classes keep the
        // audited shape (compatibility::fingerprint) may create bindings before options.txt.
        verified,
    )?;
    let bindings = if edits.is_empty() {
        None
    } else {
        Some((
            old.clone(),
            merge_bindings(old.as_deref().unwrap_or_default(), edits)?,
        ))
    };
    if verified {
        selection.deferred.clear();
    }
    let wrote_config = !filtered.values.is_empty();
    if wrote_config {
        atomic(&path, &output, previous.as_deref())?;
    }
    if let Some((old, merged)) = bindings
        && let Err(error) = atomic(&bindings_path, &merged, old.as_deref())
    {
        // A failed second write must not leave a half-applied component.
        let rollback = if !wrote_config {
            Ok(())
        } else if let Some(previous) = previous {
            atomic(&path, &previous, Some(&output))
        } else if read(&path)?.as_deref() == Some(output.as_slice()) {
            fs::remove_file(&path).map_err(|e| e.to_string())
        } else {
            Err("Xaero’s config changed before rollback".into())
        };
        rollback.map_err(|rollback| format!("{error}; {rollback}"))?;
        return Err(error);
    }
    Ok(Some(selection))
}

fn binding_edits(
    profile: &Profile,
    component: Component,
    modern: bool,
    has_minimap: bool,
) -> BTreeMap<String, String> {
    DEFINITIONS
        .iter()
        .filter_map(|d| {
            if d.component != component || !matches!(d.kind, Kind::Key) {
                return None;
            }
            // World Map registers these fallbacks only without Minimap.
            if has_minimap
                && matches!(
                    d.modern,
                    "gui.xaero_toggle_tracked_players" | "gui.xaero_toggle_pac_chunk_claims"
                )
            {
                return None;
            }
            let name = if modern { d.modern } else { d.legacy?.0 };
            Some((format!("key_{name}"), profile.values.get(d.key)?.clone()))
        })
        .collect()
}
fn merge_bindings(previous: &[u8], edits: BTreeMap<String, String>) -> Result<Vec<u8>, String> {
    let mut output = String::new();
    for line in text(previous)?.lines() {
        if let Some((key, _)) = line.split_once(':')
            && edits.contains_key(key)
        {
            continue;
        }
        output.push_str(line);
        output.push('\n');
    }
    for (key, value) in edits {
        output.push_str(&format!("{key}:{value}\n"));
    }
    if output.len() as u64 > LIMIT {
        return Err("Minecraft options exceed 256 KiB".into());
    }
    Ok(output.into_bytes())
}

#[derive(Clone)]
pub struct SettingsStore {
    paths: LauncherPaths,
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
impl SettingsStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }
    pub fn load(&self) -> Result<Option<Profile>, String> {
        read(&self.paths.root().join("xaero-settings.json"))?
            .map(|bytes| {
                let p: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                p.validate()?;
                Ok(p)
            })
            .transpose()
    }
    pub fn save(&self, profile: &Profile) -> Result<(), String> {
        profile.validate()?;
        let path = self.paths.root().join("xaero-settings.json");
        let old = read(&path)?;
        atomic(
            &path,
            &serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?,
            old.as_deref(),
        )
    }
    pub fn import(
        &self,
        mut draft: Profile,
        component: Component,
        path: &Path,
    ) -> Result<Profile, String> {
        draft.import_component(component, &read(path)?.ok_or("Xaero’s config not found")?)?;
        Ok(draft)
    }
    pub fn import_bindings(&self, mut draft: Profile, path: &Path) -> Result<Profile, String> {
        draft.import_bindings(&read(path)?.ok_or("options.txt not found")?)?;
        Ok(draft)
    }
    pub fn stage_new(&self, directory: &Path) -> Result<(), String> {
        let saved = self.load()?;
        log::info!(
            "Sync Xaero: profile saved={}, inheritance enabled={}",
            saved.is_some(),
            saved.as_ref().is_some_and(|profile| profile.enabled)
        );
        if let Some(profile) = saved.filter(|p| p.enabled) {
            for component in Component::ALL {
                let mut snapshot = profile.clone();
                snapshot.values.retain(|key, _| {
                    DEFINITIONS
                        .iter()
                        .any(|d| d.key == key && d.component == component)
                });
                atomic(
                    &safe_relative(directory, component.pending())?,
                    &serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?,
                    None,
                )?;
            }
        }
        Ok(())
    }
    #[cfg(feature = "network")]
    pub(crate) fn apply_saved(
        &self,
        directory: &Path,
        component: Component,
    ) -> Result<Option<crate::mod_settings::compatibility::Selection>, String> {
        let Some(profile) = self.load()?.filter(|p| p.enabled) else {
            return Ok(None);
        };
        let journal = crate::mod_settings::Journal::start();
        let Some(selection) = apply_component_report(directory, component, &profile)? else {
            return Ok(None);
        };
        let pending = safe_relative(directory, component.pending())?;
        let old = read(&pending)?;
        journal
            .consume(|| keep_pending(&profile, component, &selection, &pending, old.as_deref()))?;
        Ok(Some(selection))
    }
    pub fn apply_existing<G>(
        &self,
        profile: &Profile,
        reserve: impl Fn(&str) -> Result<G, String>,
        progress: impl Fn(ApplyProgress),
    ) -> Result<ApplyReport, String> {
        profile.validate()?;
        let instances = InstanceStore::new(self.paths.clone());
        let names = instances.names().map_err(|e| e.to_string())?;
        let total = names.len();
        let mut report = ApplyReport::default();
        progress(ApplyProgress {
            total,
            ..Default::default()
        });
        for (index, name) in names.into_iter().enumerate() {
            let guarded = (|| {
                let guard = reserve(&name)?;
                instances.load(&name).map_err(|e| e.to_string())?;
                let directory = instances.directory(&name).map_err(|e| e.to_string())?;
                Ok::<_, String>((guard, directory))
            })();
            match guarded {
                Err(error) => {
                    report.failed += 1;
                    if report.errors.len() < 20 {
                        report.errors.push(format!("{name}: {error}"));
                    }
                }
                Ok((_guard, directory)) => {
                    for component in Component::ALL {
                        let result = (|| {
                            let journal = crate::mod_settings::Journal::start();
                            let Some(selection) =
                                apply_component_report(&directory, component, profile)?
                            else {
                                return Ok(None);
                            };
                            let pending = safe_relative(&directory, component.pending())?;
                            let old = read(&pending)?;
                            journal.consume(|| {
                                keep_pending(
                                    profile,
                                    component,
                                    &selection,
                                    &pending,
                                    old.as_deref(),
                                )
                            })?;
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
                                    report
                                        .errors
                                        .push(format!("{name} / {}: {error}", component.label()));
                                }
                            }
                        }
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
/// Each component consumes its snapshot independently; installing the other map later still works.
pub fn apply_pending(directory: &Path) -> Result<(), String> {
    apply_pending_report(directory).map(|_| ())
}
pub(crate) fn apply_pending_report(
    directory: &Path,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    let mut total = crate::mod_settings::compatibility::Selection::default();
    for component in Component::ALL {
        let selection = apply_pending_component(directory, component)?;
        total.applied.extend(selection.applied);
        total.deferred.extend(selection.deferred);
    }
    Ok(total)
}
pub(crate) fn apply_pending_component(
    directory: &Path,
    component: Component,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    let pending = safe_relative(directory, component.pending())?;
    let Some(bytes) = read(&pending)? else {
        return Ok(Default::default());
    };
    let profile: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    profile.validate()?;
    let journal = crate::mod_settings::Journal::start();
    let Some(selection) = apply_component_report(directory, component, &profile)? else {
        return Ok(Default::default());
    };
    if !selection.applied.is_empty() || selection.deferred.is_empty() {
        journal
            .consume(|| keep_pending(&profile, component, &selection, &pending, Some(&bytes)))?;
    }
    Ok(selection)
}

fn keep_pending(
    profile: &Profile,
    component: Component,
    selection: &crate::mod_settings::compatibility::Selection,
    path: &Path,
    expected: Option<&[u8]>,
) -> Result<(), String> {
    let mut remaining = profile.clone();
    remaining.values.retain(|key, _| {
        selection.deferred.contains(key)
            && DEFINITIONS
                .iter()
                .any(|d| d.key == key && d.component == component)
    });
    crate::mod_settings::compatibility::pending(
        path,
        expected,
        (!remaining.values.is_empty()).then_some(&remaining),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::File, io::Write};
    pub(super) fn jar(directory: &Path, component: Component, version: &str) {
        fs::create_dir_all(directory.join("mods")).unwrap();
        let mut zip = zip::ZipWriter::new(
            File::create(
                directory
                    .join("mods")
                    .join(format!("{}.jar", component.id())),
            )
            .unwrap(),
        );
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            serde_json::json!({"id":component.id(),"version":version})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        zip.finish().unwrap();
    }
    #[test]
    fn bindings_import_is_scoped_validated_and_handles_renamed_actions() {
        let mut profile = Profile::default();
        profile.import_bindings(b"key_key.forward:key.keyboard.p\nkey_gui.xaero_open_map:key.mouse.4\nkey_gui.xaero_new_waypoint:key.keyboard.n\nkey_gui.xaero_toggle_tracked_players:key.keyboard.t\n").unwrap();
        assert_eq!(profile.values["worldmap.gui.xaero_open_map"], "key.mouse.4");
        assert_eq!(
            profile.values["minimap.gui.xaero_new_waypoint"],
            "key.keyboard.n"
        );
        assert_eq!(
            profile.values["minimap.gui.xaero_toggle_tracked_players_on_map"],
            "key.keyboard.t"
        );
        assert!(!profile.values.contains_key("key_key.forward"));
        let before = profile.values.clone();
        assert!(
            profile
                .import_bindings(
                    b"key_gui.xaero_open_map:key.keyboard.m\nkey_gui.xaero_new_waypoint:injected\n"
                )
                .is_err()
        );
        assert_eq!(profile.values, before);
        assert!(
            profile
                .import_bindings(b"key_key.forward:key.keyboard.w\n")
                .is_err()
        );
        profile.import_bindings(b"key_gui.xaero_toggle_tracked_players:key.keyboard.a\nkey_gui.xaero_toggle_tracked_players_on_map:key.keyboard.b\n").unwrap();
        assert_eq!(
            profile.values["minimap.gui.xaero_toggle_tracked_players_on_map"],
            "key.keyboard.b"
        );
    }
    #[test]
    fn patch_revisions_consume_pending_profiles_and_disable_the_active_minimap_once() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let mut profile = Profile::default();
        profile
            .values
            .insert("minimap.display_minimap".into(), "false".into());
        let store = SettingsStore::new(paths);
        store.save(&profile).unwrap();
        let directory = root.path().join("zsurvival-fixture");
        fs::create_dir(&directory).unwrap();
        store.stage_new(&directory).unwrap();
        jar(&directory, Component::Minimap, "26.6.1");
        jar(&directory, Component::WorldMap, "1.47.1");
        let client = directory.join("config/xaero/minimap/client.cfg");
        fs::create_dir_all(client.parent().unwrap().join("profiles")).unwrap();
        fs::write(&client, b"current_profile = Personal\n").unwrap();
        let active = client.parent().unwrap().join("profiles/Personal.cfg");
        let other = client.parent().unwrap().join("profiles/default.cfg");
        fs::write(
            &active,
            b"profile_name = Personal\ndisplay_minimap = true\ncustom_extension = keep\n",
        )
        .unwrap();
        fs::write(&other, b"display_minimap = true\n").unwrap();
        fs::write(
            directory.join("options.txt"),
            b"key_key.forward:key.keyboard.i\n",
        )
        .unwrap();
        apply_pending(&directory).unwrap();
        let applied = fs::read(&active).unwrap();
        let applied_text = text(&applied).unwrap();
        assert_eq!(value(applied_text, "display_minimap", true), Some("false"));
        assert!(applied_text.contains("custom_extension = keep"));
        assert_eq!(fs::read(&client).unwrap(), b"current_profile = Personal\n");
        assert_eq!(fs::read(&other).unwrap(), b"display_minimap = true\n");
        assert!(
            fs::read_to_string(directory.join("options.txt"))
                .unwrap()
                .contains("key_key.forward:key.keyboard.i\n")
        );
        for c in Component::ALL {
            assert!(!directory.join(c.pending()).exists());
        }
        fs::write(&active, b"display_minimap = true\n").unwrap();
        apply_pending(&directory).unwrap();
        assert_eq!(fs::read(&active).unwrap(), b"display_minimap = true\n");
        assert!(modern(Component::Minimap, "26.6.2").is_err());
        assert!(modern(Component::WorldMap, "1.48.0").is_err());
    }
    #[test]
    #[ignore = "requires NOXMERA_XAERO_INSTANCE; read-only pending profile verification"]
    fn inspect_zsurvival_pending_profile_without_writing() {
        let directory = PathBuf::from(
            std::env::var_os("NOXMERA_XAERO_INSTANCE").expect("explicit instance path"),
        );
        for c in Component::ALL {
            let version = installed_version(&directory, c.id()).unwrap().unwrap();
            let modern = modern(c, &version).unwrap();
            let pending = read(&safe_relative(&directory, c.pending()).unwrap())
                .unwrap()
                .unwrap();
            let profile: Profile = serde_json::from_slice(&pending).unwrap();
            let path = target(&directory, c, modern).unwrap();
            let previous = read(&path).unwrap().unwrap();
            let output = merge(&profile, c, &previous, modern).unwrap();
            if c == Component::Minimap {
                assert_eq!(profile.values["minimap.display_minimap"], "false");
                assert_eq!(
                    value(text(&output).unwrap(), "display_minimap", modern),
                    Some("false")
                );
            }
            assert_eq!(read(&path).unwrap().unwrap(), previous);
            assert_eq!(
                read(&safe_relative(&directory, c.pending()).unwrap())
                    .unwrap()
                    .unwrap(),
                pending
            );
            eprintln!(
                "{} {version}: pending profile merges into the active config; originals unchanged",
                c.label()
            );
        }
    }
    #[test]
    fn bindings_apply_per_version_without_touching_other_controls_or_configs() {
        for (mini, world, modern) in [("26.6.0", "1.47.0", true), ("23.9.7", "1.37.8", false)] {
            let root = tempfile::tempdir().unwrap();
            let directory = root.path();
            jar(directory, Component::Minimap, mini);
            jar(directory, Component::WorldMap, world);
            fs::write(directory.join("options.txt"), "version:1234\nkey_key.forward:key.keyboard.i\nkey_other.mod:key.mouse.right\nkey_gui.xaero_open_map:key.keyboard.a\nkey_gui.xaero_open_map:key.keyboard.b\nresourcePacks:[\"vanilla\"]\n").unwrap();
            let mut profile = Profile::default();
            profile.values.insert(
                "worldmap.gui.xaero_open_map".into(),
                "key.keyboard.g".into(),
            );
            profile.values.insert(
                "minimap.gui.xaero_toggle_tracked_players_on_map".into(),
                "key.keyboard.t".into(),
            );
            apply_component(directory, Component::Minimap, &profile).unwrap();
            let mid = fs::read_to_string(directory.join("options.txt")).unwrap();
            apply_component(directory, Component::WorldMap, &profile).unwrap();
            let options = fs::read_to_string(directory.join("options.txt")).unwrap();
            for line in [
                "version:1234",
                "key_key.forward:key.keyboard.i",
                "key_other.mod:key.mouse.right",
                "resourcePacks:[\"vanilla\"]",
            ] {
                assert!(options.lines().any(|l| l == line));
            }
            assert_eq!(options.matches("key_gui.xaero_open_map:").count(), 1);
            assert!(options.contains("key_gui.xaero_open_map:key.keyboard.g\n"));
            let tracked = if modern { "on_map" } else { "" };
            let tracked = if tracked.is_empty() {
                "key_gui.xaero_toggle_tracked_players:key.keyboard.t\n".to_owned()
            } else {
                format!("key_gui.xaero_toggle_tracked_players_{tracked}:key.keyboard.t\n")
            };
            assert!(options.contains(&tracked));
            assert!(mid.contains(&tracked));
            assert_eq!(
                options.contains("key_gui.xaero_minimap_server_profiles:"),
                modern
            );
            assert_eq!(
                options.contains("key_gui.xaero_world_map_server_settings:"),
                modern
            );
            for c in Component::ALL {
                let config = fs::read_to_string(target(directory, c, modern).unwrap()).unwrap();
                assert!(!config.contains("gui.xaero_"));
            }
        }
        let root = tempfile::tempdir().unwrap();
        jar(root.path(), Component::WorldMap, "1.47.0");
        apply_component(root.path(), Component::WorldMap, &Profile::default()).unwrap();
        assert!(
            fs::read_to_string(root.path().join("options.txt"))
                .unwrap()
                .contains("key_gui.xaero_toggle_pac_chunk_claims:")
        );
    }
    #[test]
    fn old_profiles_preserve_bindings_and_new_snapshots_apply_each_map_only_once() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let store = SettingsStore::new(paths.clone());
        let mut profile = Profile::default();
        profile.values.retain(|key, _| !key.contains("gui.xaero_"));
        let directory = root.path().join("old");
        fs::create_dir_all(&directory).unwrap();
        jar(&directory, Component::Minimap, "26.6.0");
        fs::write(
            directory.join("options.txt"),
            "key_gui.xaero_new_waypoint:key.keyboard.q\n",
        )
        .unwrap();
        apply_component(&directory, Component::Minimap, &profile).unwrap();
        assert_eq!(
            fs::read(directory.join("options.txt")).unwrap(),
            b"key_gui.xaero_new_waypoint:key.keyboard.q\n"
        );
        profile = Profile::default();
        profile.values.insert(
            "minimap.gui.xaero_new_waypoint".into(),
            "key.keyboard.n".into(),
        );
        profile.values.insert(
            "worldmap.gui.xaero_open_map".into(),
            "key.keyboard.g".into(),
        );
        store.save(&profile).unwrap();
        InstanceStore::new(paths.clone())
            .create(&crate::Instance::new("future".into(), "26.3".into()))
            .unwrap();
        let directory = InstanceStore::new(paths).directory("future").unwrap();
        jar(&directory, Component::Minimap, "26.6.0");
        apply_pending(&directory).unwrap();
        assert!(directory.join(Component::WorldMap.pending()).exists());
        fs::write(
            directory.join("options.txt"),
            "key_gui.xaero_new_waypoint:key.keyboard.p\n",
        )
        .unwrap();
        jar(&directory, Component::WorldMap, "1.47.0");
        apply_pending(&directory).unwrap();
        let options = fs::read_to_string(directory.join("options.txt")).unwrap();
        assert!(options.contains("key_gui.xaero_open_map:key.keyboard.g\n"));
        assert!(options.contains("key_gui.xaero_new_waypoint:key.keyboard.p\n"));
        apply_pending(&directory).unwrap();
        assert_eq!(
            fs::read_to_string(directory.join("options.txt")).unwrap(),
            options
        );
    }
    #[test]
    fn unreadable_options_prevent_partial_config_application() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path();
        jar(directory, Component::Minimap, "26.6.0");
        fs::write(directory.join("options.txt"), [0xff]).unwrap();
        assert!(apply_component(directory, Component::Minimap, &Profile::default()).is_err());
        assert!(!directory.join("config").exists());
        assert_eq!(fs::read(directory.join("options.txt")).unwrap(), [0xff]);
    }
    #[test]
    fn defaults_ranges_and_imported_drafts_are_valid_and_component_specific() {
        let mut p = Profile::default();
        p.validate().unwrap();
        assert_eq!(DEFINITIONS.len(), 167);
        let original = p.values["worldmap.cave_mode_toggle_timer"].clone();
        p.import_component(Component::Minimap,b"# old\nzoom:3\ncaveZoom:2\nminimap:false\ndefaultWaypointTPCommandFormat:/execute if score a b=1\n").unwrap();
        assert_eq!(p.values["minimap.minimap_zoom"], "4");
        assert_eq!(p.values["minimap.minimap_cave_mode_extra_zoom"], "3");
        assert_eq!(p.values["minimap.display_minimap"], "false");
        p.import_component(Component::Minimap, b"uiScale:0\n")
            .unwrap();
        assert_eq!(p.values["minimap.minimap_ui_scale"], "1");
        assert_eq!(p.values["worldmap.cave_mode_toggle_timer"], original);
        p.import_component(
            Component::WorldMap,
            b"caveModeToggleTimer:2300\nlighting:false\n",
        )
        .unwrap();
        assert_eq!(p.values["worldmap.cave_mode_toggle_timer"], "2.3");
        let before = p.values.clone();
        assert!(
            p.import_component(Component::WorldMap, b"cave_mode_toggle_timer = 2.35\n")
                .is_err()
        );
        assert_eq!(p.values, before);
        for (key, value) in [
            ("minimap.minimap_zoom", "0"),
            ("minimap.minimap_zoom", "7"),
            ("minimap.minimap_size", "24"),
            ("worldmap.cave_mode_toggle_timer", "NaN"),
            ("worldmap.lighting", "yes"),
        ] {
            assert!(validate_value(key, value).is_err());
        }
        assert!(
            p.import_component(Component::Minimap, b"unknown = 1\n")
                .is_err()
        );
    }
    #[test]
    fn codecs_preserve_unmanaged_lines_comments_and_legacy_scale() {
        let mut p = Profile::default();
        p.values.insert("minimap.minimap_zoom".into(), "5e0".into());
        p.values
            .insert("worldmap.cave_mode_toggle_timer".into(), "2.3".into());
        let legacy=String::from_utf8(merge(&p,Component::Minimap,b"#keep\nzoom:0\nzoom:1\ninterface:gui.xaero_minimap:30:40:false:false:false:false\nprivateSetting:untouched\n",false).unwrap()).unwrap();
        assert!(legacy.contains("zoom:4\n"));
        assert_eq!(legacy.matches("\nzoom:").count(), 1);
        assert!(legacy.contains("interface:gui.xaero_minimap:30:40:false:false:false:false"));
        assert!(legacy.contains("privateSetting:untouched"));
        assert!(legacy.starts_with("#keep\n"));
        assert!(!legacy.contains("minimap_undiscovered_opacity")); // Modern-only preference omitted.
        let wm = String::from_utf8(merge(&p, Component::WorldMap, b"", false).unwrap()).unwrap();
        assert!(wm.contains("caveModeToggleTimer:2300\n"));
        let modern = String::from_utf8(
            merge(
                &p,
                Component::Minimap,
                b"profile_name = Personal\nmodded = keep\n",
                true,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(modern.contains("minimap_zoom = 5\n"));
        assert!(modern.contains("profile_name = Personal\nmodded = keep\n"));
        assert!(!modern.contains("zoom:"));
        assert!(merge(&p, Component::WorldMap, b"{broken", true).is_err());
        assert!(
            merge(
                &p,
                Component::WorldMap,
                &vec![b'x'; LIMIT as usize + 1],
                true
            )
            .is_err()
        );
    }
    #[test]
    fn modern_only_range_endpoints_preserve_legacy_preferences() {
        let mut profile = Profile::default();
        for (key, value) in [
            ("minimap.waypoint_icon_scale_on_minimap", "17"),
            ("minimap.minimap_compass_scale", "17"),
            ("minimap.minimap_enlarged_zoom", "6"),
        ] {
            profile.values.insert(key.into(), value.into());
        }
        let legacy = String::from_utf8(
            merge(
                &profile,
                Component::Minimap,
                b"waypointOnMapScale:2\ncompassDirectionScale:3\nzoomOnEnlarged:4\n",
                false,
            )
            .unwrap(),
        )
        .unwrap();
        for line in [
            "waypointOnMapScale:2\n",
            "compassDirectionScale:3\n",
            "zoomOnEnlarged:4\n",
        ] {
            assert!(legacy.contains(line));
        }
        let modern =
            String::from_utf8(merge(&profile, Component::Minimap, b"", true).unwrap()).unwrap();
        assert!(modern.contains("waypoint_icon_scale_on_minimap = 17\n"));
        assert!(modern.contains("minimap_compass_scale = 17\n"));
        assert!(modern.contains("minimap_enlarged_zoom = 6\n"));
        assert!(
            profile
                .import_component(Component::Minimap, b"zoomOnEnlarged:6\n")
                .is_err()
        );
    }
    #[test]
    fn inheritance_waits_for_each_component_and_runs_once_on_creation_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let settings = SettingsStore::new(paths.clone());
        let store = InstanceStore::new(paths);
        let mut profile = Profile::default();
        profile
            .values
            .insert("minimap.minimap_zoom".into(), "4".into());
        settings.save(&profile).unwrap();
        store
            .create(&crate::Instance::new("new".into(), "26.3".into()))
            .unwrap();
        let dir = store.directory("new").unwrap();
        for c in Component::ALL {
            assert!(dir.join(c.pending()).is_file());
        }
        apply_pending(&dir).unwrap();
        assert!(!dir.join("config").exists());
        profile
            .values
            .insert("minimap.minimap_zoom".into(), "6".into());
        settings.save(&profile).unwrap();
        jar(&dir, Component::Minimap, "26.6.0");
        apply_pending(&dir).unwrap();
        let mini = target(&dir, Component::Minimap, true).unwrap();
        assert!(
            fs::read_to_string(&mini)
                .unwrap()
                .contains("minimap_zoom = 4\n")
        );
        assert!(!dir.join(Component::Minimap.pending()).exists());
        assert!(dir.join(Component::WorldMap.pending()).exists());
        fs::write(&mini, b"minimap_zoom = 2\n").unwrap();
        jar(&dir, Component::WorldMap, "1.47.0");
        apply_pending(&dir).unwrap();
        assert_eq!(fs::read(&mini).unwrap(), b"minimap_zoom = 2\n");
        assert!(!dir.join(Component::WorldMap.pending()).exists());
        assert!(target(&dir, Component::WorldMap, true).unwrap().is_file());
        profile.enabled = false;
        settings.save(&profile).unwrap();
        store
            .create(&crate::Instance::new("disabled".into(), "26.3".into()))
            .unwrap();
        for c in Component::ALL {
            assert!(
                !store
                    .directory("disabled")
                    .unwrap()
                    .join(c.pending())
                    .exists()
            );
        }
    }
    #[test]
    fn explicit_apply_targets_active_profile_skips_busy_and_keeps_the_other_map_on_error() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let store = InstanceStore::new(paths.clone());
        for name in ["custom", "legacy", "busy", "broken"] {
            store
                .create(&crate::Instance::new(name.into(), "26.3".into()))
                .unwrap();
        }
        for name in ["custom", "busy", "broken"] {
            jar(
                &store.directory(name).unwrap(),
                Component::Minimap,
                "26.6.0",
            );
        }
        let custom = store.directory("custom").unwrap();
        let client = custom.join("config/xaero/minimap/client.cfg");
        fs::create_dir_all(client.parent().unwrap()).unwrap();
        fs::write(&client, b"current_profile = Personal\n").unwrap();
        let profile_path = target(&custom, Component::Minimap, true).unwrap();
        fs::create_dir_all(profile_path.parent().unwrap()).unwrap();
        fs::write(
            &profile_path,
            b"profile_name = Personal\ncustom_option = kept\n",
        )
        .unwrap();
        let legacy = store.directory("legacy").unwrap();
        jar(&legacy, Component::WorldMap, "1.37.8");
        let broken = store.directory("broken").unwrap();
        jar(&broken, Component::WorldMap, "1.47.0");
        let bad = target(&broken, Component::Minimap, true).unwrap();
        fs::create_dir_all(bad.parent().unwrap()).unwrap();
        fs::write(&bad, b"{broken").unwrap();
        let report = SettingsStore::new(paths)
            .apply_existing(
                &Profile::default(),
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
        assert_eq!((report.applied, report.skipped, report.failed), (3, 2, 2));
        assert!(
            fs::read_to_string(profile_path)
                .unwrap()
                .starts_with("profile_name = Personal\ncustom_option = kept\n")
        );
        assert!(
            !custom
                .join("config/xaero/minimap/profiles/default.cfg")
                .exists()
        );
        assert_eq!(fs::read(client).unwrap(), b"current_profile = Personal\n");
        assert_eq!(fs::read(bad).unwrap(), b"{broken");
        assert!(target(&broken, Component::WorldMap, true).unwrap().exists());
        assert!(!store.directory("busy").unwrap().join("config").exists());
    }
    #[test]
    fn unknown_versions_and_unsafe_profile_names_are_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path();
        jar(directory, Component::Minimap, "99.0.0");
        let snapshot = serde_json::to_vec(&Profile::default()).unwrap();
        fs::write(directory.join(Component::Minimap.pending()), &snapshot).unwrap();
        apply_pending(directory).unwrap();
        assert!(!directory.join("config").exists());
        assert_eq!(
            fs::read(directory.join(Component::Minimap.pending())).unwrap(),
            snapshot
        );
        jar(directory, Component::Minimap, "26.6.0");
        let client = directory.join("config/xaero/minimap/client.cfg");
        fs::create_dir_all(client.parent().unwrap()).unwrap();
        for name in ["../outside", "C:/outside", "..\\outside", "CON"] {
            fs::write(&client, format!("current_profile = {name}\n")).unwrap();
            assert!(apply_pending(directory).is_err());
        }
        assert!(directory.join(Component::Minimap.pending()).is_file());
    }
    #[test]
    #[ignore = "requires explicit NOXMERA_XAERO_INSTANCES; read-only reference inspection"]
    fn inspect_prepared_xaero_instances_without_writing() {
        let root = PathBuf::from(
            std::env::var_os("NOXMERA_XAERO_INSTANCES").expect("reference folder required"),
        );
        let mut count = 0;
        for item in fs::read_dir(root).unwrap() {
            let directory = item.unwrap().path();
            if !directory.is_dir() {
                continue;
            }
            for c in Component::ALL {
                let Some(version) = installed_version(&directory, c.id()).unwrap() else {
                    continue;
                };
                let modern = modern(c, &version).unwrap();
                let path = target(&directory, c, modern).unwrap();
                let before = read(&path).unwrap();
                let mut profile = Profile::default();
                if let Some(bytes) = &before {
                    profile.import_component(c, bytes).unwrap();
                }
                let output =
                    merge(&profile, c, before.as_deref().unwrap_or_default(), modern).unwrap();
                assert!(!output.is_empty());
                assert_eq!(read(&path).unwrap(), before);
                eprintln!(
                    "{}: {} {version}, modern={modern}",
                    directory.file_name().unwrap().to_string_lossy(),
                    c.label()
                );
                count += 1;
            }
        }
        assert!(count > 0);
        eprintln!("{count} component configs checked without writes");
    }
}
