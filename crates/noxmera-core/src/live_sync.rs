//! Sync en vivo, opt-in per component: what the player changes inside the game in one
//! instance updates the personal Sync profile and reaches the other instances before
//! their next launch. Nothing watches files while the game runs: Noxmera takes a snapshot
//! of each component's settings right before Java starts (after its own Sync writes) and
//! compares when Minecraft closes. Only the fields the player changed travel, written as
//! the ordinary one-shot inheritance markers, so each adapter keeps translating between
//! versions and an open instance is never written to.
use crate::{
    InstanceStore, LauncherPaths, litematica_settings as litematica,
    minecraft_settings as minecraft,
    mod_settings::{InstalledMods, atomic, read},
    recipe_settings as recipe, sodium_extra_settings as extra, sodium_settings as sodium,
    storage::safe_relative,
    sync_transfer::{Component, Profile, read_component_as},
    xaero_settings as xaero,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const SETTINGS: &str = "live-sync.json";
pub(crate) const BASE: &str = ".noxmera-sync-base.json";
/// Window options follow how the instance is launched (size, fullscreen), not a choice made
/// in the game; carrying them would resize every other instance.
const WINDOW: &[&str] = &[
    "fullscreen",
    "fullscreenResolution",
    "overrideWidth",
    "overrideHeight",
];

/// Components whose in-game changes reach the other instances. Off by default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub components: BTreeSet<Component>,
    /// Recent chat commands, shared through [`crate::command_history`].
    #[serde(default)]
    pub command_history: bool,
}
impl Settings {
    pub fn load(paths: &LauncherPaths) -> Result<Self, String> {
        match read(&paths.root().join(SETTINGS))? {
            Some(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| "Invalid live Sync settings".into())
            }
            None => Ok(Self::default()),
        }
    }
    pub fn save(&self, paths: &LauncherPaths) -> Result<(), String> {
        let path = paths.root().join(SETTINGS);
        let previous = read(&path)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        atomic(&path, &bytes, previous.as_deref())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Base {
    components: BTreeMap<Component, BTreeMap<String, Value>>,
}

/// Comparable fields of a profile: one entry per setting.
fn fields(profile: &Profile) -> BTreeMap<String, Value> {
    let text = |values: &BTreeMap<String, String>| {
        values
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect::<BTreeMap<_, _>>()
    };
    match profile {
        Profile::Minecraft(p) => text(&p.values),
        Profile::Extras(p) => p
            .keys
            .iter()
            .map(|(name, key)| (name.clone(), Value::String(key.value.clone())))
            .collect(),
        Profile::Sodium(p) => text(&p.values),
        Profile::SodiumExtra(p) => text(&p.values),
        Profile::Xaero(p) => text(&p.values),
        Profile::Jei(p) | Profile::Rei(p) | Profile::Emi(p) => p.values.clone(),
        Profile::Litematica(p) => p
            .values
            .iter()
            .flat_map(|(category, options)| {
                options
                    .iter()
                    .map(move |(option, value)| (format!("{category}/{option}"), value.clone()))
            })
            .collect(),
    }
}
/// Writes `changes` (from [`fields`]) into a profile of the same component.
fn set_fields(profile: &mut Profile, changes: &BTreeMap<String, Value>) {
    for (key, value) in changes {
        let text = value.as_str().map(str::to_owned);
        match profile {
            Profile::Minecraft(p) => {
                if let Some(v) = text {
                    p.values.insert(key.clone(), v);
                }
            }
            Profile::Extras(p) => {
                if let Some(v) = text {
                    p.keys.entry(key.clone()).or_default().value = v;
                }
            }
            Profile::Sodium(p) => {
                if let Some(v) = text {
                    p.values.insert(key.clone(), v);
                }
            }
            Profile::SodiumExtra(p) => {
                if let Some(v) = text {
                    p.values.insert(key.clone(), v);
                }
            }
            Profile::Xaero(p) => {
                if let Some(v) = text {
                    p.values.insert(key.clone(), v);
                }
            }
            Profile::Jei(p) | Profile::Rei(p) | Profile::Emi(p) => {
                p.values.insert(key.clone(), value.clone());
            }
            Profile::Litematica(p) => {
                if let Some((category, option)) = key.split_once('/') {
                    p.values
                        .entry(category.to_owned())
                        .or_default()
                        .insert(option.to_owned(), value.clone());
                }
            }
        }
    }
}
/// A profile of `component` that holds only `changes`.
fn subset(component: Component, changes: &BTreeMap<String, Value>) -> Profile {
    let mut profile = Profile::defaults(component);
    match &mut profile {
        Profile::Minecraft(p) => p.values.clear(),
        Profile::Extras(p) => {
            p.keys.clear();
            p.mods.clear();
        }
        Profile::Sodium(p) => p.values.clear(),
        Profile::SodiumExtra(p) => p.values.clear(),
        Profile::Xaero(p) => p.values.clear(),
        Profile::Jei(p) | Profile::Rei(p) | Profile::Emi(p) => p.values.clear(),
        Profile::Litematica(p) => p.values.clear(),
    }
    set_fields(&mut profile, changes);
    profile
}

/// What the instance holds now, for the components that are actually there.
fn current(
    directory: &Path,
    components: &BTreeSet<Component>,
) -> BTreeMap<Component, BTreeMap<String, Value>> {
    // Minecraft reads only options.txt; opening every JAR is for the mod components.
    let installed = if components.iter().any(|c| *c != Component::Minecraft) {
        InstalledMods::for_sync(directory)
    } else {
        Ok(InstalledMods::default())
    };
    let mut out = BTreeMap::new();
    for &component in components {
        let mut found = Vec::new();
        match read_component_as(directory, component, &mut found, &installed, false) {
            Ok(profile) if !found.is_empty() => {
                out.insert(component, fields(&profile));
            }
            Ok(_) => {}
            Err(error) => log::warn!("Live Sync {}: {error}", component.name()),
        }
    }
    out
}

/// Called after `prepare_pending`, right before Java starts.
pub(crate) fn snapshot(paths: &LauncherPaths, directory: &Path) -> Result<(), String> {
    let path = safe_relative(directory, BASE)?;
    let previous = read(&path)?;
    let settings = Settings::load(paths)?;
    if settings.command_history {
        crate::command_history::before_launch(paths, directory)?;
    }
    if settings.components.is_empty() {
        if previous.is_some() {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let base = Base {
        components: current(directory, &settings.components),
    };
    let bytes = serde_json::to_vec(&base).map_err(|e| e.to_string())?;
    atomic(&path, &bytes, previous.as_deref())
}

/// Called when Minecraft has closed, before the instance can launch again. Returns lines
/// for the instance console.
pub(crate) fn collect(store: &InstanceStore, name: &str) -> Result<Vec<String>, String> {
    let paths = store.paths();
    let directory = store.directory(name).map_err(|e| e.to_string())?;
    let settings = Settings::load(paths)?;
    let mut messages = Vec::new();
    if settings.command_history {
        match crate::command_history::after_close(paths, &directory) {
            Ok(0) => {}
            Ok(count) => {
                log::info!("Live Sync: {count} new chat commands kept for the other instances")
            }
            Err(error) => messages.push(format!("[Noxmera Sync] Command history: {error}")),
        }
    }
    let path = safe_relative(&directory, BASE)?;
    let Some(bytes) = read(&path)? else {
        return Ok(messages);
    };
    std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    let base: Base = serde_json::from_slice(&bytes).map_err(|_| "Invalid live Sync snapshot")?;
    let components: BTreeSet<_> = base
        .components
        .keys()
        .copied()
        .filter(|c| settings.components.contains(c))
        .collect();
    let now = current(&directory, &components);
    for component in components {
        let (Some(before), Some(after)) = (base.components.get(&component), now.get(&component))
        else {
            continue;
        };
        let changes: BTreeMap<_, _> = after
            .iter()
            .filter(|(key, _)| {
                !(component == Component::Minecraft && WINDOW.contains(&key.as_str()))
            })
            .filter(|(key, value)| before.get(*key).is_some_and(|old| !same(old, value)))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if changes.is_empty() {
            continue;
        }
        let mut profile = Profile::load(paths, component)?;
        set_fields(&mut profile, &changes);
        profile.save(paths)?;
        // This game's change is the newest: older values another instance sent for the
        // same settings must not replace it before the next launch.
        let discarded = withdraw(&directory, component, &changes)?;
        let mut reached = 0;
        let update = subset(component, &changes);
        for other in store.names().map_err(|e| e.to_string())? {
            if other == name {
                continue;
            }
            let result = (|| {
                let document = store.load(&other).map_err(|e| e.to_string())?;
                let target = store.directory(&other).map_err(|e| e.to_string())?;
                propagate(&target, &document.instance.version, &update)
            })();
            match result {
                Ok(()) => reached += 1,
                Err(error) => log::warn!("Live Sync {} to {other}: {error}", component.name()),
            }
        }
        log::info!(
            "Live Sync {}: {} changed settings saved and sent to {reached} instances",
            component.name(),
            changes.len()
        );
        messages.push(format!(
            "[Noxmera Sync] {}: {} settings changed in this game were saved to your Sync and will reach {reached} other instances before their next launch.",
            component.name(),
            changes.len()
        ));
        if discarded > 0 {
            messages.push(format!(
                "[Noxmera Sync] {}: {discarded} settings sent earlier by another instance were replaced by this game's newer values.",
                component.name()
            ));
        }
    }
    Ok(messages)
}

/// Games rewrite numbers in their own format (`1` → `1.0`); that is not a change.
fn same(a: &Value, b: &Value) -> bool {
    let number = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    };
    a == b || matches!((number(a), number(b)), (Some(x), Some(y)) if x == y)
}
/// Merges `update` into the JSON marker at `file`, or creates it.
fn merge_marker<T: Serialize + DeserializeOwned + Clone>(
    directory: &Path,
    file: &str,
    update: &T,
    merge: impl Fn(&mut T, &T),
) -> Result<(), String> {
    let path = safe_relative(directory, file)?;
    let previous = read(&path)?;
    let mut value = update.clone();
    if let Some(bytes) = &previous
        && let Ok(mut old) = serde_json::from_slice::<T>(bytes)
    {
        merge(&mut old, update);
        value = old;
    }
    let bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    atomic(&path, &bytes, previous.as_deref())
}
/// Leaves the changed settings as one-shot inheritance for `directory`.
fn propagate(directory: &Path, minecraft_version: &str, update: &Profile) -> Result<(), String> {
    update.validate()?;
    match update {
        Profile::Minecraft(p) => {
            if p.values.is_empty() {
                return Ok(());
            }
            minecraft::stage_changes(directory, minecraft_version, &p.values)
        }
        Profile::Extras(p) => minecraft::mod_keys::stage(directory, &p.keys),
        Profile::Sodium(p) => merge_marker(directory, sodium::PENDING, p, |old, new| {
            old.values.extend(new.values.clone())
        }),
        Profile::SodiumExtra(p) => merge_marker(directory, extra::PENDING, p, |old, new| {
            old.values.extend(new.values.clone())
        }),
        Profile::Xaero(p) => {
            for map in xaero::Component::ALL {
                let mut part = p.clone();
                part.values.retain(|key, _| {
                    xaero::DEFINITIONS
                        .iter()
                        .any(|d| d.key == key && d.component == map)
                });
                if !part.values.is_empty() {
                    merge_marker(directory, map.pending(), &part, |old, new| {
                        old.values.extend(new.values.clone())
                    })?;
                }
            }
            Ok(())
        }
        Profile::Jei(p) | Profile::Rei(p) | Profile::Emi(p) => {
            merge_marker(directory, p.component.pending(), p, |old, new| {
                old.values.extend(new.values.clone())
            })
        }
        Profile::Litematica(p) => merge_marker(directory, litematica::PENDING, p, |old, new| {
            for (category, options) in &new.values {
                old.values
                    .entry(category.clone())
                    .or_default()
                    .extend(options.clone());
            }
        }),
    }
}
/// Removes `changes` from this instance's own pending markers. Returns how many were there.
fn withdraw(
    directory: &Path,
    component: Component,
    changes: &BTreeMap<String, Value>,
) -> Result<usize, String> {
    fn drop_keys<T: Serialize + DeserializeOwned>(
        directory: &Path,
        file: &str,
        remove: impl Fn(&mut T) -> usize,
        empty: impl Fn(&T) -> bool,
    ) -> Result<usize, String> {
        let path = safe_relative(directory, file)?;
        let Some(bytes) = read(&path)? else {
            return Ok(0);
        };
        let Ok(mut value) = serde_json::from_slice::<T>(&bytes) else {
            return Ok(0);
        };
        let removed = remove(&mut value);
        if removed > 0 {
            crate::mod_settings::compatibility::pending(
                &path,
                Some(&bytes),
                (!empty(&value)).then_some(&value),
            )?;
        }
        Ok(removed)
    }
    let keys: BTreeSet<&str> = changes.keys().map(String::as_str).collect();
    let strings = |values: &mut BTreeMap<String, String>| {
        let before = values.len();
        values.retain(|k, _| !keys.contains(k.as_str()));
        before - values.len()
    };
    Ok(match component {
        Component::Minecraft => {
            let names: BTreeSet<String> = keys.iter().map(|k| k.to_string()).collect();
            minecraft::withdraw_changes(directory, &names)?
        }
        Component::Extras => {
            let names: BTreeSet<String> = keys.iter().map(|k| k.to_string()).collect();
            minecraft::mod_keys::withdraw(directory, &names)?
        }
        Component::Sodium => drop_keys(
            directory,
            sodium::PENDING,
            |p: &mut sodium::Profile| strings(&mut p.values),
            |p| p.values.is_empty(),
        )?,
        Component::SodiumExtra => drop_keys(
            directory,
            extra::PENDING,
            |p: &mut extra::Profile| strings(&mut p.values),
            |p| p.values.is_empty(),
        )?,
        Component::Xaero => {
            let mut total = 0;
            for map in xaero::Component::ALL {
                total += drop_keys(
                    directory,
                    map.pending(),
                    |p: &mut xaero::Profile| strings(&mut p.values),
                    |p| p.values.is_empty(),
                )?;
            }
            total
        }
        Component::Jei | Component::Rei | Component::Emi => {
            let file = match component {
                Component::Jei => recipe::Component::Jei,
                Component::Rei => recipe::Component::Rei,
                _ => recipe::Component::Emi,
            }
            .pending();
            drop_keys(
                directory,
                file,
                |p: &mut recipe::Profile| {
                    let before = p.values.len();
                    p.values.retain(|k, _| !keys.contains(k.as_str()));
                    before - p.values.len()
                },
                |p| p.values.is_empty(),
            )?
        }
        Component::Litematica => drop_keys(
            directory,
            litematica::PENDING,
            |p: &mut litematica::Profile| {
                let mut removed = 0;
                for (category, options) in p.values.iter_mut() {
                    let before = options.len();
                    options.retain(|option, _| {
                        !keys.contains(format!("{category}/{option}").as_str())
                    });
                    removed += before - options.len();
                }
                p.values.retain(|_, options| !options.is_empty());
                removed
            },
            |p| p.values.is_empty(),
        )?,
    })
}

#[cfg(test)]
mod tests;
