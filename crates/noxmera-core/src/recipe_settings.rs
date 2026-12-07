//! Personal recipe-viewer preferences. Never shares favorites, history or server commands.
use crate::{
    InstanceStore, LauncherPaths,
    mod_settings::{atomic, compatibility, read},
    storage::safe_relative,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::OnceLock,
};
mod codecs;
#[cfg(test)]
mod tests;
mod text;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Component {
    Jei,
    Rei,
    Emi,
}
impl Component {
    pub const ALL: [Self; 3] = [Self::Jei, Self::Rei, Self::Emi];
    pub fn id(self) -> &'static str {
        match self {
            Self::Jei => "jei",
            Self::Rei => "roughlyenoughitems",
            Self::Emi => "emi",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Jei => "JEI",
            Self::Rei => "REI",
            Self::Emi => "EMI",
        }
    }
    pub fn pending(self) -> &'static str {
        match self {
            Self::Jei => ".noxmera-jei-settings.json",
            Self::Rei => ".noxmera-rei-settings.json",
            Self::Emi => ".noxmera-emi-settings.json",
        }
    }
    fn profile(self) -> &'static str {
        match self {
            Self::Jei => "jei-settings.json",
            Self::Rei => "rei-settings.json",
            Self::Emi => "emi-settings.json",
        }
    }
    fn schema(self) -> &'static str {
        match self {
            Self::Jei => "recipe-jei-26.2",
            Self::Rei => "recipe-rei-26.2",
            Self::Emi => "recipe-emi-26.2",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bool,
    Integer,
    Number,
    Choice,
    List,
    Keys,
    Integers,
    Alignment,
    Panels,
}
#[derive(Debug, Deserialize)]
pub struct Definition {
    #[serde(rename = "mod")]
    pub component: Component,
    pub key: String,
    pub label: String,
    pub spanish: String,
    pub category: String,
    pub kind: Kind,
    pub default: Value,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub modifiers: bool,
    #[serde(default)]
    pub option: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
}
pub fn definitions() -> &'static [Definition] {
    static DATA: OnceLock<Vec<Definition>> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("recipe_settings/definitions.json"))
            .expect("audited recipe settings definitions")
    })
}
pub const SIDEBARS: &[&str] = &[
    "index",
    "craftables",
    "favorites",
    "lookup-history",
    "craft-history",
    "empty",
    "chess",
];
pub fn valid_binding(value: &str, modifiers: bool) -> bool {
    let parts: Vec<_> = value.split_ascii_whitespace().collect();
    let Some(key) = parts.last() else {
        return false;
    };
    if value.len() > 128 || !crate::minecraft_settings::valid_key(key) {
        return false;
    }
    let mut seen = BTreeSet::new();
    parts[..parts.len() - 1]
        .iter()
        .all(|part| modifiers && ["ctrl", "alt", "shift"].contains(part) && seen.insert(*part))
        && (*key != "key.keyboard.unknown" || parts.len() == 1)
}
impl Definition {
    pub fn valid(&self, value: &Value) -> bool {
        let number = |v: &Value| {
            v.as_f64().is_some_and(|n| {
                n.is_finite()
                    && self.min.is_none_or(|min| n >= min)
                    && self.max.is_none_or(|max| n <= max)
            })
        };
        let unique = |a: &[Value]| {
            a.iter()
                .map(Value::to_string)
                .collect::<BTreeSet<_>>()
                .len()
                == a.len()
        };
        match self.kind {
            Kind::Bool => value.is_boolean(),
            Kind::Integer => value.as_i64().is_some() && number(value),
            Kind::Number => number(value),
            Kind::Choice => value
                .as_str()
                .is_some_and(|s| self.choices.iter().any(|c| c == s)),
            Kind::List => value.as_array().is_some_and(|a| {
                a.len() <= self.choices.len()
                    && unique(a)
                    && a.iter().all(|v| {
                        v.as_str()
                            .is_some_and(|s| self.choices.iter().any(|c| c == s))
                    })
            }),
            Kind::Keys => value.as_array().is_some_and(|a| {
                !a.is_empty()
                    && a.len() <= self.max.unwrap_or(1.) as usize
                    && unique(a)
                    && a.iter()
                        .all(|v| v.as_str().is_some_and(|s| valid_binding(s, self.modifiers)))
            }),
            Kind::Integers => value.as_array().is_some_and(|a| {
                a.len() == self.labels.len() && a.iter().all(|v| v.as_i64().is_some() && number(v))
            }),
            Kind::Alignment => value.as_array().is_some_and(|a| {
                a.len() == 2
                    && a[0]
                        .as_str()
                        .is_some_and(|s| ["left", "center", "right"].contains(&s))
                    && a[1]
                        .as_str()
                        .is_some_and(|s| ["top", "center", "bottom"].contains(&s))
            }),
            Kind::Panels => value.as_array().is_some_and(|a| {
                a.len() <= SIDEBARS.len()
                    && a.iter().all(|v| {
                        v.as_object().is_some_and(|m| {
                            m.len() == 2
                                && m.get("page")
                                    .and_then(Value::as_str)
                                    .is_some_and(|s| SIDEBARS.contains(&s))
                                && m.get("rows")
                                    .and_then(Value::as_i64)
                                    .is_some_and(|n| (1..=1000).contains(&n))
                        })
                    })
                    && a.iter()
                        .filter_map(|v| v.get("page").and_then(Value::as_str))
                        .collect::<BTreeSet<_>>()
                        .len()
                        == a.len()
            }),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub schema: u32,
    pub component: Component,
    pub enabled: bool,
    pub values: BTreeMap<String, Value>,
}
impl Profile {
    pub fn defaults(component: Component) -> Self {
        Self {
            schema: 1,
            component,
            enabled: true,
            values: definitions()
                .iter()
                .filter(|d| d.component == component)
                .map(|d| (d.key.clone(), d.default.clone()))
                .collect(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1 || self.values.len() > definitions().len() {
            return Err("Unsupported recipe-viewer profile".into());
        }
        for (key, value) in &self.values {
            let d = definitions()
                .iter()
                .find(|d| d.component == self.component && d.key == *key)
                .ok_or("Unknown recipe-viewer preference")?;
            if !d.valid(value) {
                return Err(format!("{}: invalid value", d.label));
            }
        }
        if self.component == Component::Emi {
            for side in ["left", "right", "top", "bottom"] {
                if let (Some(pages), Some(panels)) = (
                    self.values
                        .get(&format!("ui.{side}-sidebar-pages"))
                        .and_then(Value::as_array),
                    self.values
                        .get(&format!("ui.{side}-sidebar-subpanels"))
                        .and_then(Value::as_array),
                ) && panels
                    .iter()
                    .any(|panel| pages.iter().any(|page| Some(page) == panel.get("page")))
                {
                    return Err("A sidebar page cannot also be a subpanel".into());
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct SettingsStore {
    paths: LauncherPaths,
    component: Component,
}
pub use crate::minecraft_settings::ApplyProgress;
#[derive(Default, Debug)]
pub struct ApplyReport {
    pub applied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub settings_applied: usize,
    pub settings_pending: usize,
    pub errors: Vec<String>,
}
impl SettingsStore {
    pub fn new(paths: LauncherPaths, component: Component) -> Self {
        Self { paths, component }
    }
    pub fn load(&self) -> Result<Option<Profile>, String> {
        read(&self.paths.root().join(self.component.profile()))?
            .map(|bytes| {
                let profile: Profile =
                    serde_json::from_slice(&bytes).map_err(|_| "Invalid recipe-viewer profile")?;
                if profile.component != self.component {
                    return Err("Profile belongs to another recipe viewer".into());
                }
                profile.validate()?;
                Ok(profile)
            })
            .transpose()
    }
    pub fn save(&self, profile: &Profile) -> Result<(), String> {
        profile.validate()?;
        if profile.component != self.component {
            return Err("Profile belongs to another recipe viewer".into());
        }
        let path = self.paths.root().join(self.component.profile());
        let previous = read(&path)?;
        atomic(
            &path,
            &serde_json::to_vec_pretty(profile).map_err(|_| "Invalid recipe profile")?,
            previous.as_deref(),
        )
    }
    /// Imports supported fields only. Unrecognized values never become defaults or schema trust.
    pub fn import(&self, path: &Path) -> Result<Profile, String> {
        let bytes = read(path)?.ok_or("Recipe-viewer config not found")?;
        codecs::import(self.component, path, &bytes)
    }
    pub fn stage_new(&self, directory: &Path) -> Result<(), String> {
        let profile = self.load()?.filter(|p| p.enabled);
        log::info!(
            "Sync {}: saved inheritance active={}",
            self.component.name(),
            profile.is_some()
        );
        if let Some(profile) = profile {
            let marker = safe_relative(directory, self.component.pending())?;
            let previous = read(&marker)?;
            atomic(
                &marker,
                &serde_json::to_vec_pretty(&profile).map_err(|_| "Invalid recipe profile")?,
                previous.as_deref(),
            )?;
        }
        Ok(())
    }
    #[cfg(feature = "network")]
    pub(crate) fn apply_saved(
        &self,
        directory: &Path,
    ) -> Result<Option<compatibility::Selection>, String> {
        let Some(profile) = self.load()?.filter(|p| p.enabled) else {
            return Ok(None);
        };
        if crate::mod_settings::installed_mod(directory, self.component.id())?.is_none() {
            return Ok(None);
        }
        let marker = safe_relative(directory, self.component.pending())?;
        let previous = read(&marker)?;
        let journal = crate::mod_settings::Journal::start();
        let selection = apply_to(&profile, directory)?;
        journal.consume(|| keep_pending(&profile, &selection, &marker, previous.as_deref()))?;
        Ok(Some(selection))
    }
    pub fn apply_existing<G>(
        &self,
        profile: &Profile,
        reserve: impl Fn(&str) -> Result<G, String>,
        progress: impl Fn(ApplyProgress),
    ) -> Result<ApplyReport, String> {
        profile.validate()?;
        if profile.component != self.component {
            return Err("Profile belongs to another recipe viewer".into());
        }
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
                if crate::mod_settings::installed_mod(&directory, self.component.id())?.is_none() {
                    return Ok(None);
                }
                let marker = safe_relative(&directory, self.component.pending())?;
                let previous = read(&marker)?;
                let journal = crate::mod_settings::Journal::start();
                let selection = apply_to(profile, &directory)?;
                journal
                    .consume(|| keep_pending(profile, &selection, &marker, previous.as_deref()))?;
                Ok::<_, String>(Some(selection))
            })();
            match result {
                Ok(Some(s)) => {
                    report.settings_applied += s.applied.len();
                    report.settings_pending += s.deferred.len();
                    if !s.applied.is_empty() {
                        report.applied += 1;
                    }
                }
                Ok(None) => report.skipped += 1,
                Err(e) => {
                    report.failed += 1;
                    if report.errors.len() < 20 {
                        report.errors.push(format!("{name}: {e}"));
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
fn keep_pending(
    profile: &Profile,
    selection: &compatibility::Selection,
    path: &Path,
    expected: Option<&[u8]>,
) -> Result<(), String> {
    let mut remaining = profile.clone();
    remaining
        .values
        .retain(|k, _| selection.deferred.contains(k));
    compatibility::pending(
        path,
        expected,
        (!remaining.values.is_empty()).then_some(&remaining),
    )
}
pub fn apply_pending(directory: &Path, component: Component) -> Result<(usize, usize), String> {
    let path = safe_relative(directory, component.pending())?;
    let Some(bytes) = read(&path)? else {
        return Ok((0, 0));
    };
    let profile: Profile =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid recipe-viewer inheritance")?;
    profile.validate()?;
    if profile.component != component {
        return Err("Wrong recipe-viewer inheritance".into());
    }
    // An absent viewer keeps its marker silently, like the other adapters.
    if crate::mod_settings::installed_mod(directory, component.id())?.is_none() {
        return Ok((0, 0));
    }
    let journal = crate::mod_settings::Journal::start();
    let selection = apply_to(&profile, directory)?;
    journal.consume(|| keep_pending(&profile, &selection, &path, Some(&bytes)))?;
    Ok((selection.applied.len(), selection.deferred.len()))
}
fn apply_to(profile: &Profile, directory: &Path) -> Result<compatibility::Selection, String> {
    profile.validate()?;
    let Some(installed) = crate::mod_settings::installed_mod(directory, profile.component.id())?
    else {
        return Ok(compatibility::Selection::waiting(profile.values.keys()));
    };
    let schema = compatibility::fingerprint(&installed, profile.component.id())?;
    // Older audited builds of the 26.2 formats.
    let variant = match (profile.component, schema.as_deref()) {
        // REI 8.4–21.9 (Minecraft 1.18.2–1.21.10): no `forceLocalRecipes`.
        (Component::Rei, Some(REI_WITHOUT_LOCAL_RECIPES)) => Some(codecs::Variant {
            absent: &["advanced.miscellaneous.forceLocalRecipes"],
            ..Default::default()
        }),
        // JEI 19.x (Minecraft 1.21.1): `resourceLocationSearchMode`.
        (Component::Jei, Some(JEI_RESOURCE_LOCATION)) => Some(codecs::Variant {
            renamed: codecs::JEI_RESOURCE_LOCATION,
            ..Default::default()
        }),
        _ => None,
    };
    let mut trusted = schema.as_deref() == Some(profile.component.schema()) || variant.is_some();
    if profile.component == Component::Jei {
        // JEI bundles mezz_config inside its own JAR; a standalone copy in `mods/` (usually
        // newer, which the loader prefers) takes precedence.
        let dependency =
            crate::mod_settings::installed_mod(directory, "mezz_config")?.unwrap_or(installed);
        trusted &= compatibility::fingerprint(&dependency, "mezz_config")?.as_deref()
            == Some("recipe-jei-paths-26.2");
    }
    let keys_trusted = if profile.component == Component::Rei {
        if let Some(dependency) = crate::mod_settings::installed_mod(directory, "cloth-config")? {
            compatibility::fingerprint(&dependency, "cloth-config")?.as_deref()
                == Some("recipe-rei-input-26.2")
        } else {
            false
        }
    } else {
        true
    };
    codecs::apply_with(
        profile,
        directory,
        trusted,
        keys_trusted,
        variant.unwrap_or_default(),
    )
}
const REI_WITHOUT_LOCAL_RECIPES: &str = "recipe-rei-16";
const JEI_RESOURCE_LOCATION: &str = "recipe-jei-19";
