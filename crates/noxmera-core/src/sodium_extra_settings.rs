//! Shared Sodium Extra scalar preferences; dynamic particle/dimension rules remain local.
use crate::mod_settings::{LIMIT, atomic, read};
use crate::{InstanceStore, LauncherPaths, storage::safe_relative};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(test)]
use std::fs;
use std::{collections::BTreeMap, path::Path};
pub const PENDING: &str = ".noxmera-sodium-extra-settings.json";
const CONFIG: &str = "config/sodium-extra-options.json";
mod adaptive;
mod definitions;
pub use definitions::{DEFINITIONS, RELEASES};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Animations,
    Particles,
    Details,
    Render,
    Extra,
}
#[derive(Clone, Copy)]
pub enum Kind {
    Boolean,
    Integer(i32, i32),
    Choice(&'static [(&'static str, &'static str)]),
}
pub struct Definition {
    pub key: &'static str,
    pub label: &'static str,
    pub spanish: &'static str,
    pub category: Category,
    pub kind: Kind,
    pub default: &'static str,
    pub versions: &'static str,
    releases: &'static [&'static str],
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
            return Err("Unsupported Sodium Extra profile".into());
        }
        for (key, value) in &self.values {
            validate_value(key, value)?;
        }
        Ok(())
    }
    pub fn from_config(bytes: &[u8]) -> Result<Self, String> {
        Self::read_config(bytes, true)
    }
    /// Only what the file holds, without defaults for absent settings.
    pub(crate) fn from_config_present(bytes: &[u8]) -> Result<Self, String> {
        Self::read_config(bytes, false)
    }
    fn read_config(bytes: &[u8], defaults: bool) -> Result<Self, String> {
        let document = parse(bytes)?;
        let mut profile = Self::default();
        if !defaults {
            profile.values.clear();
        }
        let mut found = 0;
        for d in DEFINITIONS {
            let pointer = pointer(d.key);
            let alias = d
                .key
                .strip_prefix("animation_settings.")
                .map(|k| format!("/animation_settings/animate_{k}"));
            if let Some(raw) = document
                .pointer(&pointer)
                .or_else(|| alias.as_deref().and_then(|p| document.pointer(p)))
            {
                let value = match (d.kind, raw) {
                    (Kind::Boolean, Value::Bool(v)) => v.to_string(),
                    (Kind::Integer(..), Value::Number(v)) if v.is_i64() => v.to_string(),
                    (Kind::Choice(_), Value::String(v)) => v.clone(),
                    _ => return Err(format!("{}: invalid config type", d.label)),
                };
                validate_value(d.key, &value)?;
                profile.values.insert(d.key.into(), value);
                found += 1;
            }
        }
        if found == 0 {
            return Err("No supported Sodium Extra settings found".into());
        }
        Ok(profile)
    }
    pub fn merge(&self, previous: &[u8], release: &str) -> Result<Vec<u8>, String> {
        self.validate()?;
        if !RELEASES.contains(&release) {
            return Err("Unsupported Sodium Extra version; configuration kept".into());
        }
        let mut document = if previous.is_empty() {
            json!({})
        } else {
            parse(previous)?
        };
        for d in DEFINITIONS.iter().filter(|d| d.releases.contains(&release)) {
            let Some(value) = self.values.get(d.key) else {
                continue;
            };
            if matches!(release, "0.3.6" | "0.4.18")
                && d.key == "extra_settings.cloud_height"
                && !(0..=255).contains(&value.parse::<i32>().unwrap())
            {
                return Err(format!(
                    "Cloud height must be between 0 and 255 for Sodium Extra {release}"
                ));
            }
            let mut key = d.key.to_owned();
            if matches!(release, "0.3.6" | "0.3.7")
                && matches!(
                    key.as_str(),
                    "animation_settings.water"
                        | "animation_settings.lava"
                        | "animation_settings.fire"
                        | "animation_settings.portal"
                )
            {
                key = key.replacen("animation_settings.", "animation_settings.animate_", 1);
            }
            let encoded = match d.kind {
                Kind::Boolean => json!(value == "true"),
                Kind::Integer(..) => json!(value.parse::<i32>().expect("validated integer")),
                Kind::Choice(_) => json!(value),
            };
            set(&mut document, &mut key.split('.'), encoded)?;
        }
        let output = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
        if output.len() as u64 > LIMIT {
            return Err("Sodium Extra config exceeds 256 KiB".into());
        }
        Ok(output)
    }
}
fn pointer(key: &str) -> String {
    format!("/{}", key.replace('.', "/"))
}
fn set<'a>(
    document: &mut Value,
    path: &mut impl Iterator<Item = &'a str>,
    value: Value,
) -> Result<(), String> {
    let Some(key) = path.next() else {
        *document = value;
        return Ok(());
    };
    let map = document
        .as_object_mut()
        .ok_or("Sodium Extra config group must be an object")?;
    set(map.entry(key).or_insert_with(|| json!({})), path, value)
}
pub fn validate_value(key: &str, value: &str) -> Result<(), String> {
    let d = DEFINITIONS
        .iter()
        .find(|d| d.key == key)
        .ok_or("Unsupported Sodium Extra preference")?;
    let valid = match d.kind {
        Kind::Boolean => matches!(value, "true" | "false"),
        Kind::Integer(min, max) => value.parse::<i32>().is_ok_and(|v| (min..=max).contains(&v)),
        Kind::Choice(values) => values.iter().any(|&(id, _)| id == value),
    };
    if valid {
        Ok(())
    } else {
        Err(format!("{}: invalid value", d.label))
    }
}
fn parse(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() as u64 > LIMIT {
        return Err("Sodium Extra config exceeds 256 KiB".into());
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("Sodium Extra: {e}"))?;
    if !value.is_object() {
        return Err("Sodium Extra config must be an object".into());
    }
    Ok(value)
}
/// Release identifiers are scoped to the Minecraft builds actually inspected, especially backports.
fn release(version: &str) -> Option<&'static str> {
    for (prefix, id) in [
        ("0.3.6", "0.3.6"),
        ("0.3.7", "0.3.7"),
        ("0.4.7+mc1.19.2", "0.4.7"),
        ("0.4.18+mc1.16.5", "0.4.18"),
        ("0.5.4+mc1.20.4", "0.5.4"),
        ("0.6.0+mc1.21.1", "0.6.0"),
        ("0.8.7+mc26.1.1", "0.8.7"),
        ("0.9.4+mc26.3", "0.9.4"),
    ] {
        if version == prefix
            || version
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.starts_with("-build."))
        {
            return Some(id);
        }
    }
    None
}
pub fn installed_release(directory: &Path) -> Result<Option<String>, String> {
    crate::mod_settings::installed_version(directory, "sodium-extra")
        .map(|v| v.map(|v| release(&v).unwrap_or("unsupported").into()))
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
pub use crate::minecraft_settings::ApplyProgress;
impl SettingsStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }
    pub fn load(&self) -> Result<Option<Profile>, String> {
        read(&self.paths.root().join("sodium-extra-settings.json"))?
            .map(|bytes| {
                let profile: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                profile.validate()?;
                Ok(profile)
            })
            .transpose()
    }
    pub fn save(&self, profile: &Profile) -> Result<(), String> {
        profile.validate()?;
        let path = self.paths.root().join("sodium-extra-settings.json");
        let previous = read(&path)?;
        atomic(
            &path,
            &serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?,
            previous.as_deref(),
        )
    }
    pub fn import(&self, path: &Path) -> Result<Profile, String> {
        Profile::from_config(&read(path)?.ok_or("Sodium Extra config not found")?)
    }
    pub fn inherited(&self) -> Result<Option<Vec<u8>>, String> {
        self.load()?
            .filter(|p| p.enabled)
            .map(|p| serde_json::to_vec_pretty(&p).map_err(|e| e.to_string()))
            .transpose()
    }
    pub fn stage_new(&self, directory: &Path) -> Result<(), String> {
        let inherited = self.inherited()?;
        log::info!(
            "Sync Sodium Extra: saved inheritance active={}",
            inherited.is_some()
        );
        if let Some(bytes) = inherited {
            atomic(&safe_relative(directory, PENDING)?, &bytes, None)?;
        }
        Ok(())
    }
    #[cfg(feature = "network")]
    pub(crate) fn apply_saved(
        &self,
        directory: &Path,
    ) -> Result<Option<crate::mod_settings::compatibility::Selection>, String> {
        let Some(profile) = self.load()?.filter(|p| p.enabled) else {
            return Ok(None);
        };
        let Some(release) = installed_release(directory)? else {
            return Ok(None);
        };
        let journal = crate::mod_settings::Journal::start();
        let selection = apply_to(&profile, directory, &release)?;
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
            let result: Result<Option<crate::mod_settings::compatibility::Selection>, String> =
                (|| {
                    let _guard = reserve(&name)?;

                    let directory = store.directory(&name).map_err(|e| e.to_string())?;
                    let Some(release) = installed_release(&directory)? else {
                        return Ok(None);
                    };
                    let journal = crate::mod_settings::Journal::start();
                    let selection = apply_to(profile, &directory, &release)?;
                    // Explicit apply supersedes a not-yet-consumed inheritance snapshot.
                    let pending = safe_relative(&directory, PENDING)?;
                    let old = read(&pending)?;
                    journal
                        .consume(|| keep_pending(profile, &selection, &pending, old.as_deref()))?;
                    Ok(Some(selection))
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
fn apply_to(
    profile: &Profile,
    directory: &Path,
    release: &str,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    if !RELEASES.contains(&release) {
        let installed = crate::mod_settings::installed_mod(directory, "sodium-extra")?
            .ok_or("Sodium Extra not installed")?;
        if let Some(schema) =
            crate::mod_settings::compatibility::fingerprint(&installed, "sodium-extra")?
        {
            return apply_to(profile, directory, &schema);
        }
        let path = safe_relative(directory, CONFIG)?;
        let previous = read(&path)?;
        let (output, selection) =
            adaptive::merge(profile, previous.as_deref().unwrap_or_default())?;
        if !selection.applied.is_empty() {
            atomic(&path, &output, previous.as_deref())?;
        }
        return Ok(selection);
    }
    let path = safe_relative(directory, CONFIG)?;
    let previous = read(&path)?;
    let output = profile.merge(previous.as_deref().unwrap_or_default(), release)?;
    atomic(&path, &output, previous.as_deref())?;
    let mut selection = crate::mod_settings::compatibility::Selection::default();
    for d in DEFINITIONS.iter().filter(|d| d.releases.contains(&release)) {
        if profile.values.contains_key(d.key) {
            selection.accept(d.key);
        }
    }
    Ok(selection)
}
/// One-shot inheritance, consumed only after a supported Sodium Extra is actually installed.
pub fn apply_pending(directory: &Path) -> Result<bool, String> {
    Ok(!apply_pending_report(directory)?.applied.is_empty())
}
pub(crate) fn apply_pending_report(
    directory: &Path,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    let pending = safe_relative(directory, PENDING)?;
    let Some(bytes) = read(&pending)? else {
        return Ok(Default::default());
    };
    let Some(release) = installed_release(directory)? else {
        return Ok(Default::default());
    };
    let profile: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let journal = crate::mod_settings::Journal::start();
    let selection = apply_to(&profile, directory, &release)?;
    if !selection.applied.is_empty() || selection.deferred.is_empty() {
        journal.consume(|| keep_pending(&profile, &selection, &pending, Some(&bytes)))?;
    }
    Ok(selection)
}

#[cfg(test)]
mod tests;

fn keep_pending(
    profile: &Profile,
    selection: &crate::mod_settings::compatibility::Selection,
    path: &Path,
    expected: Option<&[u8]>,
) -> Result<(), String> {
    let mut remaining = profile.clone();
    remaining
        .values
        .retain(|key, _| selection.deferred.contains(key));
    crate::mod_settings::compatibility::pending(
        path,
        expected,
        (!remaining.values.is_empty()).then_some(&remaining),
    )
}
