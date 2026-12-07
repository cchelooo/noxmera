//! Shared Sodium preferences. Never executes a mod or copies a complete config between versions.
use crate::{InstanceStore, LauncherPaths, storage::safe_relative};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

use crate::mod_settings::{LIMIT, atomic, read};
#[cfg(test)]
use std::{fs::File, io::Write};
pub const PENDING: &str = ".noxmera-sodium-settings.json";
const CONFIG: &str = "config/sodium-options.json";
mod adaptive;
mod clouds;
#[cfg(feature = "network")]
pub mod fullscreen;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Quality,
    Performance,
    Advanced,
}
#[derive(Clone, Copy)]
pub enum Kind {
    Boolean,
    Integer(u32, u32),
    Choice(&'static [(&'static str, &'static str)]),
}
pub struct Definition {
    pub key: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub kind: Kind,
    pub default: &'static str,
    pub versions: &'static str,
    minors: &'static [u32],
}
macro_rules! field {
    ($key:literal,$label:literal,$cat:ident,$kind:expr,$default:literal,$versions:literal,$minors:expr) => {
        Definition {
            key: $key,
            label: $label,
            category: Category::$cat,
            kind: $kind,
            default: $default,
            versions: $versions,
            minors: $minors,
        }
    };
}
const QUALITY: &[(&str, &str)] = &[("DEFAULT", "Default"), ("FANCY", "Fancy"), ("FAST", "Fast")];
pub const DEFINITIONS: &[Definition] = &[
    field!(
        "quality.weather_quality",
        "Weather quality",
        Quality,
        Kind::Choice(QUALITY),
        "DEFAULT",
        "0.2–0.7",
        &[2, 4, 5, 7]
    ),
    field!(
        "quality.leaves_quality",
        "Leaves quality",
        Quality,
        Kind::Choice(QUALITY),
        "DEFAULT",
        "0.4–0.7",
        &[4, 5, 7]
    ),
    field!(
        "quality.enable_vignette",
        "Show vignette",
        Quality,
        Kind::Boolean,
        "true",
        "0.2–0.7",
        &[2, 4, 5, 7]
    ),
    field!(
        "quality.clouds",
        "Clouds",
        Quality,
        Kind::Choice(&[
            ("DEFAULT", "Use Minecraft"),
            ("OFF", "OFF"),
            ("FAST", "Fast"),
            ("FANCY", "Fancy")
        ]),
        "DEFAULT",
        "0.2–0.9",
        &[] // Encoded separately: options.txt on modern versions, paired fields on 0.2.
    ),
    field!(
        "quality.smooth_lighting",
        "Smooth lighting",
        Quality,
        Kind::Choice(&[("HIGH", "High"), ("LOW", "Low"), ("OFF", "Off")]),
        "HIGH",
        "0.2",
        &[2]
    ),
    field!(
        "quality.hidden_fluid_culling",
        "Hide covered fluid surfaces",
        Quality,
        Kind::Boolean,
        "true",
        "0.8–0.9",
        &[8, 9]
    ),
    field!(
        "quality.improved_fluid_shaping",
        "Improved fluid shaping",
        Quality,
        Kind::Boolean,
        "false",
        "0.8–0.9",
        &[8, 9]
    ),
    field!(
        "quality.use_closest_point_entity_sort",
        "Closest-point entity sorting",
        Quality,
        Kind::Boolean,
        "false",
        "0.9",
        &[9]
    ),
    field!(
        "quality.pixel_filtering_mode",
        "Pixel filtering",
        Quality,
        Kind::Choice(&[("NEAREST", "Nearest"), ("LINEAR", "Linear")]),
        "NEAREST",
        "0.9",
        &[9]
    ),
    field!(
        "performance.chunk_builder_threads",
        "Chunk builder threads (0 = Auto)",
        Performance,
        Kind::Integer(0, 64),
        "0",
        "0.4–0.9",
        &[4, 5, 7, 8, 9]
    ),
    field!(
        "performance.chunk_build_defer_mode",
        "Defer chunk updates",
        Performance,
        Kind::Choice(&[
            ("ALWAYS", "Always"),
            ("ONE_FRAME", "One frame"),
            ("ZERO_FRAMES", "Zero frames")
        ]),
        "ALWAYS",
        "0.4–0.9",
        &[4, 5, 7, 8, 9]
    ),
    field!(
        "performance.animate_only_visible_textures",
        "Animate only visible textures",
        Performance,
        Kind::Boolean,
        "true",
        "0.2–0.9",
        &[2, 4, 5, 7, 8, 9]
    ),
    field!(
        "performance.use_entity_culling",
        "Entity culling",
        Performance,
        Kind::Boolean,
        "true",
        "0.2–0.9",
        &[2, 4, 5, 7, 8, 9]
    ),
    field!(
        "performance.use_particle_culling",
        "Particle culling",
        Performance,
        Kind::Boolean,
        "true",
        "0.2–0.4",
        &[2, 4]
    ),
    field!(
        "performance.use_fog_occlusion",
        "Fog occlusion",
        Performance,
        Kind::Boolean,
        "true",
        "0.2–0.9",
        &[2, 4, 5, 7, 8, 9]
    ),
    field!(
        "performance.use_block_face_culling",
        "Block face culling",
        Performance,
        Kind::Boolean,
        "true",
        "0.2–0.9",
        &[2, 4, 5, 7, 8, 9]
    ),
    field!(
        "performance.use_no_error_g_l_context",
        "Use no-error OpenGL context",
        Performance,
        Kind::Boolean,
        "true",
        "0.5–0.9",
        &[5, 7, 8, 9]
    ),
    field!(
        "performance.quad_splitting_mode",
        "Translucent quad splitting",
        Performance,
        Kind::Choice(&[("OFF", "Off"), ("SAFE", "Safe"), ("UNLIMITED", "Unlimited")]),
        "SAFE",
        "0.7–0.9",
        &[7, 8, 9]
    ),
    field!(
        "advanced.use_advanced_staging_buffers",
        "Advanced staging buffers",
        Advanced,
        Kind::Boolean,
        "true",
        "0.4–0.8",
        &[4, 5, 7, 8]
    ),
    field!(
        "advanced.cpu_render_ahead_limit",
        "CPU render-ahead limit",
        Advanced,
        Kind::Integer(0, 9),
        "3",
        "0.4–0.8",
        &[4, 5, 7, 8]
    ),
    field!(
        "advanced.arena_memory_allocator",
        "Chunk memory allocator",
        Advanced,
        Kind::Choice(&[("ASYNC", "Async"), ("SWAP", "Swap")]),
        "ASYNC",
        "0.4",
        &[4]
    ),
    field!(
        "advanced.allow_direct_memory_access",
        "Direct memory access",
        Advanced,
        Kind::Boolean,
        "true",
        "0.2–0.4",
        &[2, 4]
    ),
    field!(
        "advanced.use_vertex_array_objects",
        "Vertex array objects",
        Advanced,
        Kind::Boolean,
        "true",
        "0.2",
        &[2]
    ),
    field!(
        "advanced.use_chunk_multidraw",
        "Chunk multi-draw",
        Advanced,
        Kind::Boolean,
        "true",
        "0.2",
        &[2]
    ),
    field!(
        "advanced.use_compact_vertex_format",
        "Compact vertex format",
        Advanced,
        Kind::Boolean,
        "true",
        "0.2",
        &[2]
    ),
];

#[derive(Clone, Serialize)]
pub struct Profile {
    pub schema: u32,
    pub enabled: bool,
    pub values: BTreeMap<String, String>,
}
impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored {
            schema: u32,
            enabled: bool,
            values: BTreeMap<String, String>,
        }
        let stored = Stored::deserialize(deserializer)?;
        let mut profile = Self {
            schema: stored.schema,
            enabled: stored.enabled,
            values: stored.values,
        };
        clouds::migrate(&mut profile.values).map_err(serde::de::Error::custom)?;
        profile.validate().map_err(serde::de::Error::custom)?;
        Ok(profile)
    }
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
            return Err("Unsupported Sodium profile".into());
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
            let (group, key) = d.key.split_once('.').expect("defined path");
            let raw = document.get(group).and_then(|v| v.get(key)).or_else(|| {
                d.key
                    .strip_prefix("performance.")
                    .and_then(|key| document.get("advanced")?.get(key))
            });
            if let Some(raw) = raw {
                let value = match raw {
                    Value::String(v) => v.clone(),
                    _ => raw.to_string(),
                };
                validate_value(d.key, &value)?;
                profile.values.insert(d.key.into(), value);
                found += 1;
            }
        }
        for alias in [
            "always_defer_chunk_updates",
            "always_defer_chunk_updates_v2",
        ] {
            if let Some(raw) = document.get("performance").and_then(|v| v.get(alias)) {
                let value = raw.as_bool().ok_or("Invalid Sodium defer mode")?;
                if document
                    .pointer("/performance/chunk_build_defer_mode")
                    .is_none()
                {
                    profile.values.insert(
                        "performance.chunk_build_defer_mode".into(),
                        if value { "ALWAYS" } else { "ZERO_FRAMES" }.into(),
                    );
                }
                found += 1;
            }
        }
        found += clouds::import(&document, &mut profile.values)?;
        if found == 0 {
            return Err("No supported Sodium settings found".into());
        }
        Ok(profile)
    }
    pub fn merge(&self, previous: &[u8], minor: u32) -> Result<Vec<u8>, String> {
        self.validate()?;
        if ![2, 4, 5, 7, 8, 9].contains(&minor) {
            return Err("Unsupported Sodium version; configuration kept".into());
        }
        let mut document = if previous.is_empty() {
            json!({})
        } else {
            parse(previous)?
        };
        for d in DEFINITIONS.iter().filter(|d| d.minors.contains(&minor)) {
            let Some(value) = self.values.get(d.key) else {
                continue;
            };
            let (mut group, mut key) = d.key.split_once('.').expect("defined path");
            if minor == 2 && group == "performance" {
                group = "advanced";
            }
            let mut encoded = match d.kind {
                Kind::Boolean => json!(value == "true"),
                Kind::Integer(..) => json!(value.parse::<u32>().expect("validated integer")),
                Kind::Choice(_) => json!(value),
            };
            if key == "chunk_build_defer_mode" && minor < 7 {
                key = if minor == 4 {
                    "always_defer_chunk_updates"
                } else {
                    "always_defer_chunk_updates_v2"
                };
                encoded = json!(value == "ALWAYS");
            }
            let target = document
                .as_object_mut()
                .expect("validated object")
                .entry(group)
                .or_insert_with(|| json!({}));
            target
                .as_object_mut()
                .ok_or_else(|| format!("Sodium {group} must be an object"))?
                .insert(key.into(), encoded);
        }
        if minor == 2 {
            clouds::encode_legacy(
                &mut document,
                self.values.get("quality.clouds").map(String::as_str),
            )?;
        }
        let output = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
        if output.len() as u64 > LIMIT {
            return Err("Sodium config exceeds 256 KiB".into());
        }
        Ok(output)
    }
}
pub fn validate_value(key: &str, value: &str) -> Result<(), String> {
    let d = DEFINITIONS
        .iter()
        .find(|d| d.key == key)
        .ok_or("Unsupported Sodium preference")?;
    let valid = match d.kind {
        Kind::Boolean => matches!(value, "true" | "false"),
        Kind::Integer(min, max) => value.parse::<u32>().is_ok_and(|v| (min..=max).contains(&v)),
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
        return Err("Sodium config exceeds 256 KiB".into());
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("Sodium: {e}"))?;
    if !value.is_object() {
        return Err("Sodium config must be an object".into());
    }
    Ok(value)
}
/// Identify the actual active mod from bounded metadata, including renamed JARs.
pub fn installed_minor(directory: &Path) -> Result<Option<u32>, String> {
    crate::mod_settings::installed_version(directory, "sodium").map(|version| {
        version.map(|version| {
            let mut parts = version.split(['.', '+', '-']);
            if parts.next() == Some("0") {
                parts
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(u32::MAX)
            } else {
                u32::MAX
            }
        })
    })
}

/// Only audited releases may create missing fields directly. New patch versions use the
/// common fingerprint/field fallback too, even when their minor number is familiar.
pub(crate) fn installed_sync_minor(directory: &Path) -> Result<Option<u32>, String> {
    let Some(installed) = crate::mod_settings::installed_mod(directory, "sodium")? else {
        return Ok(None);
    };
    let reference = [
        ("0.2.0+build.4", 2),
        ("0.4.0-alpha5+build.9", 4),
        ("0.4.4+build.18", 4),
        ("0.5.13+mc1.20.1", 5),
        ("0.7.3+mc1.21.8", 7),
        ("0.8.9+mc26.1.1", 8),
        ("0.9.2+mc26.3", 9),
    ]
    .into_iter()
    .find(|(version, _)| *version == installed.version);
    if let Some((_, minor)) = reference {
        return Ok(Some(minor));
    }
    // Plain audited identifiers are also used by metadata without Minecraft suffixes.
    if let Some((_, minor)) = [
        ("0.2.0", 2),
        ("0.4.4", 4),
        ("0.5.13", 5),
        ("0.7.3", 7),
        ("0.8.9", 8),
        ("0.9.2", 9),
    ]
    .into_iter()
    .find(|(version, _)| *version == installed.version)
    {
        return Ok(Some(minor));
    }
    Ok(Some(
        crate::mod_settings::compatibility::fingerprint(&installed, "sodium")?
            .and_then(|schema| schema.parse().ok())
            .unwrap_or(u32::MAX),
    ))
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
        read(&self.paths.root().join("sodium-settings.json"))?
            .map(|bytes| {
                let profile: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                profile.validate()?;
                Ok(profile)
            })
            .transpose()
    }
    pub fn save(&self, profile: &Profile) -> Result<(), String> {
        profile.validate()?;
        let path = self.paths.root().join("sodium-settings.json");
        let previous = read(&path)?;
        atomic(
            &path,
            &serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?,
            previous.as_deref(),
        )
    }
    pub fn import(&self, path: &Path) -> Result<Profile, String> {
        Profile::from_config(&read(path)?.ok_or("Sodium config not found")?)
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
            "Sync Sodium: saved inheritance active={}",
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
        minecraft: &str,
    ) -> Result<Option<crate::mod_settings::compatibility::Selection>, String> {
        let Some(profile) = self.load()?.filter(|p| p.enabled) else {
            return Ok(None);
        };
        let Some(minor) = installed_sync_minor(directory)? else {
            return Ok(None);
        };
        let journal = crate::mod_settings::Journal::start();
        let selection = apply_to(&profile, directory, minor, minecraft)?;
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
                    let document = store.load(&name).map_err(|e| e.to_string())?;
                    let directory = store.directory(&name).map_err(|e| e.to_string())?;
                    let Some(minor) = installed_sync_minor(&directory)? else {
                        return Ok(None);
                    };
                    let journal = crate::mod_settings::Journal::start();
                    let selection =
                        apply_to(profile, &directory, minor, &document.instance.version)?;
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
    minor: u32,
    minecraft: &str,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    if ![2, 4, 5, 7, 8, 9].contains(&minor) {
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
    let options_path = safe_relative(directory, "options.txt")?;
    let options = read(&options_path)?;
    let (resolved, updated_options) =
        clouds::resolve(profile, options.as_deref(), minecraft, minor)?;
    let output = resolved.merge(previous.as_deref().unwrap_or_default(), minor)?;
    atomic(&path, &output, previous.as_deref())?;
    if let Some(updated) = updated_options
        && let Err(error) = atomic(&options_path, &updated, options.as_deref())
    {
        // Best-effort rollback, guarded against replacing a subsequent external edit.
        if let Some(old) = &previous {
            let _ = atomic(&path, old, Some(&output));
        } else if read(&path)?.as_deref() == Some(output.as_slice()) {
            let _ = fs::remove_file(&path);
        }
        return Err(error);
    }
    let mut selection = crate::mod_settings::compatibility::Selection::default();
    for d in DEFINITIONS
        .iter()
        .filter(|d| d.minors.contains(&minor) || d.key == "quality.clouds")
    {
        if profile.values.contains_key(d.key) {
            selection.accept(d.key);
        }
    }
    Ok(selection)
}
/// One-shot inheritance, consumed only after a supported Sodium is actually installed.
pub fn apply_pending(directory: &Path, minecraft: &str) -> Result<bool, String> {
    Ok(!apply_pending_report(directory, minecraft)?
        .applied
        .is_empty())
}
pub(crate) fn apply_pending_report(
    directory: &Path,
    minecraft: &str,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    let pending = safe_relative(directory, PENDING)?;
    let Some(bytes) = read(&pending)? else {
        return Ok(Default::default());
    };
    let Some(minor) = installed_sync_minor(directory)? else {
        return Ok(Default::default());
    };
    let profile: Profile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let journal = crate::mod_settings::Journal::start();
    let selection = apply_to(&profile, directory, minor, minecraft)?;
    if !selection.applied.is_empty() || selection.deferred.is_empty() {
        journal.consume(|| keep_pending(&profile, &selection, &pending, Some(&bytes)))?;
    }
    Ok(selection)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Instance;
    pub(super) fn jar(directory: &Path, name: &str, version: &str) {
        fs::create_dir_all(directory.join("mods")).unwrap();
        let mut archive =
            zip::ZipWriter::new(File::create(directory.join("mods").join(name)).unwrap());
        archive
            .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive
            .write_all(
                json!({"id":"sodium","version":version})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        archive.finish().unwrap();
    }
    #[test]
    fn fields_and_aliases_follow_all_seven_local_versions() {
        let mut profile = Profile::default();
        profile.values.insert(
            "performance.chunk_build_defer_mode".into(),
            "ONE_FRAME".into(),
        );
        for minor in [2, 4, 5, 7, 8, 9] {
            let output=profile.merge(br#"{"notifications":{"keep":true},"debug":{"terrain_sorting_enabled":false},"quality":{"custom":17}}"#,minor).unwrap();
            let value: Value = serde_json::from_slice(&output).unwrap();
            assert_eq!(value["notifications"]["keep"], true);
            assert_eq!(value["quality"]["custom"], 17);
            assert_eq!(value["debug"]["terrain_sorting_enabled"], false);
            assert_eq!(
                value.pointer("/quality/weather_quality").is_some(),
                minor <= 7
            );
            assert_eq!(
                value.pointer("/quality/hidden_fluid_culling").is_some(),
                minor >= 8
            );
            assert_eq!(
                value.pointer("/quality/pixel_filtering_mode").is_some(),
                minor == 9
            );
            assert_eq!(
                value.pointer("/advanced/cpu_render_ahead_limit").is_some(),
                (4..=8).contains(&minor)
            );
            assert_eq!(
                value.pointer("/performance/use_particle_culling").is_some(),
                minor == 4
            );
            if minor == 2 {
                assert_eq!(value["advanced"]["use_entity_culling"], true);
                assert!(value.get("performance").is_none());
            }
            if minor == 4 {
                assert_eq!(value["performance"]["always_defer_chunk_updates"], false);
            }
            if minor == 5 {
                assert_eq!(value["performance"]["always_defer_chunk_updates_v2"], false);
            }
            if minor >= 7 {
                assert_eq!(value["performance"]["chunk_build_defer_mode"], "ONE_FRAME");
            }
        }
        assert!(profile.merge(b"{}", 6).is_err());
        assert!(profile.merge(b"[]", 9).is_err());
    }
    #[test]
    fn import_uses_known_fields_and_validates_without_copying_notifications() {
        let profile=Profile::from_config(br#"{"advanced":{"use_entity_culling":false},"performance":{"always_defer_chunk_updates":false},"notifications":{"hide_donation_button":true}}"#).unwrap();
        assert_eq!(profile.values["performance.use_entity_culling"], "false");
        assert_eq!(
            profile.values["performance.chunk_build_defer_mode"],
            "ZERO_FRAMES"
        );
        assert!(
            !profile
                .values
                .keys()
                .any(|k| k.starts_with("notifications"))
        );
        for bytes in [
            br#"{"performance":{"chunk_builder_threads":-1}}"#.as_slice(),
            br#"{"quality":{"weather_quality":"ULTRA"}}"#,
            b"null",
            br#"{"notifications":{}}"#,
        ] {
            assert!(Profile::from_config(bytes).is_err());
        }
        assert!(Profile::from_config(&vec![b' '; LIMIT as usize + 1]).is_err());
    }
    #[test]
    fn inheritance_is_a_creation_snapshot_consumed_once_after_sodium_is_installed() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let settings = SettingsStore::new(paths.clone());
        let instances = InstanceStore::new(paths);
        let mut profile = Profile::default();
        profile
            .values
            .insert("performance.chunk_builder_threads".into(), "2".into());
        settings.save(&profile).unwrap();
        instances
            .create(&Instance::new("new".into(), "26.3".into()))
            .unwrap();
        let directory = instances.directory("new").unwrap();
        assert!(directory.join(PENDING).is_file());
        assert!(!apply_pending(&directory, "26.3").unwrap());
        profile
            .values
            .insert("performance.chunk_builder_threads".into(), "4".into());
        settings.save(&profile).unwrap();
        jar(&directory, "renamed.jar", "0.9.2+mc26.3");
        assert!(apply_pending(&directory, "26.3").unwrap());
        let value: Value =
            serde_json::from_slice(&fs::read(directory.join(CONFIG)).unwrap()).unwrap();
        assert_eq!(value["performance"]["chunk_builder_threads"], 2);
        assert!(!directory.join(PENDING).exists());
        fs::write(directory.join(CONFIG), b"{}").unwrap();
        assert!(!apply_pending(&directory, "26.3").unwrap());
        assert_eq!(fs::read(directory.join(CONFIG)).unwrap(), b"{}");
        profile.enabled = false;
        settings.save(&profile).unwrap();
        instances
            .create(&Instance::new("disabled".into(), "26.3".into()))
            .unwrap();
        assert!(
            !instances
                .directory("disabled")
                .unwrap()
                .join(PENDING)
                .exists()
        );
    }
    #[test]
    fn explicit_application_skips_non_sodium_and_busy_instances_and_preserves_bad_files() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let store = InstanceStore::new(paths.clone());
        for name in ["good", "no-mod", "busy", "bad", "future"] {
            store
                .create(&Instance::new(name.into(), "26.3".into()))
                .unwrap();
        }
        for name in ["good", "busy", "bad"] {
            jar(&store.directory(name).unwrap(), "sodium.jar", "0.9.2");
        }
        jar(&store.directory("future").unwrap(), "sodium.jar", "1.0.0");
        let bad = store.directory("bad").unwrap().join(CONFIG);
        fs::create_dir_all(bad.parent().unwrap()).unwrap();
        fs::write(&bad, b"{bad").unwrap();
        let events = std::cell::RefCell::new(Vec::new());
        let profile = Profile {
            enabled: false,
            ..Default::default()
        };
        let report = SettingsStore::new(paths)
            .apply_existing(
                &profile,
                |name| {
                    if name == "busy" {
                        Err("running".into())
                    } else {
                        Ok(())
                    }
                },
                |p| events.borrow_mut().push(p),
            )
            .unwrap();
        assert_eq!((report.applied, report.skipped, report.failed), (1, 1, 2));
        assert_eq!(fs::read(&bad).unwrap(), b"{bad");
        assert!(!store.directory("busy").unwrap().join(CONFIG).exists());
        assert_eq!(events.borrow().last().unwrap().completed, 5);
    }
    #[test]
    fn detection_ignores_disabled_jars_and_rejects_duplicates() {
        let root = tempfile::tempdir().unwrap();
        jar(root.path(), "a.jar.disabled", "0.4.4");
        assert_eq!(installed_minor(root.path()).unwrap(), None);
        jar(root.path(), "renamed.JAR", "0.4.0-alpha5+build.9");
        assert_eq!(installed_minor(root.path()).unwrap(), Some(4));
        jar(root.path(), "second.jar", "0.5.13");
        assert!(installed_minor(root.path()).is_err());
    }
    #[test]
    fn atomic_update_rejects_concurrent_edits_and_invalid_profiles() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.json");
        fs::write(&path, b"newer").unwrap();
        assert!(atomic(&path, b"overwrite", Some(b"older")).is_err());
        assert_eq!(fs::read(path).unwrap(), b"newer");
        let settings = SettingsStore::new(LauncherPaths::new(root.path()));
        let mut profile = Profile::default();
        profile
            .values
            .insert("advanced.ignore_driver_blacklist".into(), "true".into());
        assert!(settings.save(&profile).is_err());
        assert!(settings.load().unwrap().is_none());
    }
    #[test]
    fn failed_inheritance_leaves_snapshot_and_existing_config_untouched() {
        let root = tempfile::tempdir().unwrap();
        let settings = SettingsStore::new(LauncherPaths::new(root.path()));
        settings.save(&Profile::default()).unwrap();
        let directory = root.path().join("staging");
        fs::create_dir(&directory).unwrap();
        settings.stage_new(&directory).unwrap();
        jar(&directory, "sodium.jar", "0.9.2");
        fs::create_dir(directory.join("config")).unwrap();
        fs::write(directory.join(CONFIG), b"broken").unwrap();
        assert!(apply_pending(&directory, "26.3").is_err());
        assert!(directory.join(PENDING).is_file());
        assert_eq!(fs::read(directory.join(CONFIG)).unwrap(), b"broken");
    }
    /// Review A1: a marker that cannot be consumed must not leave its fields applied,
    /// otherwise the retry would overwrite a later in-game edit.
    #[cfg(windows)]
    #[test]
    fn failed_marker_consumption_undoes_the_applied_config() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let directory = root.path();
        jar(directory, "sodium.jar", "0.9.2");
        fs::create_dir_all(directory.join("config")).unwrap();
        let config = directory.join(CONFIG);
        let pending = directory.join(PENDING);
        let original = br#"{"performance":{"use_entity_culling":true}}"#;
        let profile = Profile {
            values: BTreeMap::from([("performance.use_entity_culling".into(), "false".into())]),
            ..Default::default()
        };
        fs::write(&config, original).unwrap();
        fs::write(&pending, serde_json::to_vec(&profile).unwrap()).unwrap();
        // Readable but not deletable, as when another program holds the marker open.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&pending)
            .unwrap();
        assert!(apply_pending(directory, "26.3").is_err());
        assert_eq!(fs::read(&config).unwrap(), original);
        assert!(pending.is_file());
        drop(held);
        // The retry is the first real consumption: it applies once and removes the marker.
        assert!(apply_pending(directory, "26.3").unwrap());
        let after: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        assert_eq!(after["performance"]["use_entity_culling"], false);
        assert!(!pending.exists());
        // A later edit in the game is never touched again.
        fs::write(&config, original).unwrap();
        assert!(!apply_pending(directory, "26.3").unwrap());
        assert_eq!(fs::read(&config).unwrap(), original);
    }
}
