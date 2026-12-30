//! Portable, typed Sync profiles. Importing never writes to a game directory.
use crate::{
    InstanceStore, LauncherPaths, extras_settings as extras, litematica_settings as litematica,
    minecraft_settings as minecraft,
    mod_settings::{InstalledMods, atomic, read},
    recipe_settings as recipe, sodium_extra_settings as extra, sodium_settings as sodium,
    storage::safe_relative,
    xaero_settings as xaero,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Component {
    Minecraft,
    Sodium,
    SodiumExtra,
    Xaero,
    Jei,
    Rei,
    Emi,
    Litematica,
    Extras,
}
impl Component {
    pub const ALL: [Self; 9] = [
        Self::Minecraft,
        Self::Sodium,
        Self::SodiumExtra,
        Self::Xaero,
        Self::Jei,
        Self::Rei,
        Self::Emi,
        Self::Litematica,
        Self::Extras,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Minecraft => "Minecraft",
            Self::Sodium => "Sodium",
            Self::SodiumExtra => "Sodium Extra",
            Self::Xaero => "Xaero’s",
            Self::Jei => "JEI",
            Self::Rei => "REI",
            Self::Emi => "EMI",
            Self::Litematica => "Litematica",
            Self::Extras => "Extras",
        }
    }
    pub fn filename(self) -> String {
        format!(
            "Noxmera-{}-sync.json",
            self.name().replace('’', "").replace(' ', "-")
        )
    }
    fn recipe(self) -> Option<recipe::Component> {
        match self {
            Self::Jei => Some(recipe::Component::Jei),
            Self::Rei => Some(recipe::Component::Rei),
            Self::Emi => Some(recipe::Component::Emi),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(
    tag = "component",
    content = "settings",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Profile {
    Minecraft(minecraft::SharedSettings),
    Sodium(sodium::Profile),
    SodiumExtra(extra::Profile),
    Xaero(xaero::Profile),
    Jei(recipe::Profile),
    Rei(recipe::Profile),
    Emi(recipe::Profile),
    Litematica(litematica::Profile),
    Extras(extras::Profile),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    schema: u32,
    profile: Profile,
}
impl Profile {
    pub fn component(&self) -> Component {
        match self {
            Self::Minecraft(_) => Component::Minecraft,
            Self::Sodium(_) => Component::Sodium,
            Self::SodiumExtra(_) => Component::SodiumExtra,
            Self::Xaero(_) => Component::Xaero,
            Self::Jei(_) => Component::Jei,
            Self::Rei(_) => Component::Rei,
            Self::Emi(_) => Component::Emi,
            Self::Litematica(_) => Component::Litematica,
            Self::Extras(_) => Component::Extras,
        }
    }
    fn recipe(profile: recipe::Profile) -> Self {
        match profile.component {
            recipe::Component::Jei => Self::Jei(profile),
            recipe::Component::Rei => Self::Rei(profile),
            recipe::Component::Emi => Self::Emi(profile),
        }
    }
    pub fn defaults(component: Component) -> Self {
        match component {
            Component::Minecraft => Self::Minecraft(Default::default()),
            Component::Sodium => Self::Sodium(Default::default()),
            Component::SodiumExtra => Self::SodiumExtra(Default::default()),
            Component::Xaero => Self::Xaero(Default::default()),
            Component::Litematica => Self::Litematica(Default::default()),
            Component::Extras => Self::Extras(Default::default()),
            c => Self::recipe(recipe::Profile::defaults(
                c.recipe().expect("recipe component"),
            )),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Minecraft(p) => p.validate(),
            Self::Sodium(p) => p.validate(),
            Self::SodiumExtra(p) => p.validate(),
            Self::Xaero(p) => p.validate(),
            Self::Litematica(p) => p.validate(),
            Self::Extras(p) => p.validate(),
            Self::Jei(p) | Self::Rei(p) | Self::Emi(p) => {
                if Some(p.component) != self.component().recipe() {
                    return Err("Sync profile belongs to another component".into());
                }
                p.validate()
            }
        }
    }
    fn set_enabled(&mut self, enabled: bool) {
        match self {
            Self::Minecraft(p) => p.enabled = enabled,
            Self::Sodium(p) => p.enabled = enabled,
            Self::SodiumExtra(p) => p.enabled = enabled,
            Self::Xaero(p) => p.enabled = enabled,
            Self::Litematica(p) => p.enabled = enabled,
            Self::Extras(p) => p.enabled = enabled,
            Self::Jei(p) | Self::Rei(p) | Self::Emi(p) => p.enabled = enabled,
        }
    }
    fn enabled(&self) -> bool {
        match self {
            Self::Minecraft(p) => p.enabled,
            Self::Sodium(p) => p.enabled,
            Self::SodiumExtra(p) => p.enabled,
            Self::Xaero(p) => p.enabled,
            Self::Litematica(p) => p.enabled,
            Self::Extras(p) => p.enabled,
            Self::Jei(p) | Self::Rei(p) | Self::Emi(p) => p.enabled,
        }
    }
    pub fn load(paths: &LauncherPaths, component: Component) -> Result<Self, String> {
        Ok(match component {
            Component::Minecraft => Self::Minecraft(
                minecraft::SettingsStore::new(paths.clone())
                    .load()?
                    .unwrap_or_default(),
            ),
            Component::Sodium => Self::Sodium(
                sodium::SettingsStore::new(paths.clone())
                    .load()?
                    .unwrap_or_default(),
            ),
            Component::SodiumExtra => Self::SodiumExtra(
                extra::SettingsStore::new(paths.clone())
                    .load()?
                    .unwrap_or_default(),
            ),
            Component::Xaero => Self::Xaero(
                xaero::SettingsStore::new(paths.clone())
                    .load()?
                    .unwrap_or_default(),
            ),
            Component::Litematica => Self::Litematica(
                litematica::SettingsStore::new(paths.clone())
                    .load()?
                    .unwrap_or_default(),
            ),
            Component::Extras => Self::Extras(
                extras::SettingsStore::new(paths.clone())
                    .load()?
                    .unwrap_or_default(),
            ),
            c => {
                let c = c.recipe().expect("recipe component");
                Self::recipe(
                    recipe::SettingsStore::new(paths.clone(), c)
                        .load()?
                        .unwrap_or_else(|| recipe::Profile::defaults(c)),
                )
            }
        })
    }
    /// Retain this computer's inheritance choice; a shared file cannot enable it.
    pub fn save(&self, paths: &LauncherPaths) -> Result<(), String> {
        self.validate()?;
        let mut p = self.clone();
        p.set_enabled(Self::load(paths, self.component())?.enabled());
        match &p {
            Self::Minecraft(p) => minecraft::SettingsStore::new(paths.clone()).save(p),
            Self::Sodium(p) => sodium::SettingsStore::new(paths.clone()).save(p),
            Self::SodiumExtra(p) => extra::SettingsStore::new(paths.clone()).save(p),
            Self::Xaero(p) => xaero::SettingsStore::new(paths.clone()).save(p),
            Self::Litematica(p) => litematica::SettingsStore::new(paths.clone()).save(p),
            Self::Extras(p) => extras::SettingsStore::new(paths.clone()).save(p),
            Self::Jei(p) | Self::Rei(p) | Self::Emi(p) => {
                recipe::SettingsStore::new(paths.clone(), p.component).save(p)
            }
        }
    }
    pub fn export(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(&Document {
            format: "noxmera-sync".into(),
            schema: 1,
            profile: self.clone(),
        })
        .map_err(|_| "Could not encode Sync profile")?;
        let previous = read(path)?;
        atomic(path, &bytes, previous.as_deref())
    }
    pub fn import(path: &Path, expected: Component) -> Result<Self, String> {
        let bytes = read(path)?.ok_or("Sync file not found")?;
        let document: Document =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid Noxmera Sync file")?;
        if document.format != "noxmera-sync" || document.schema != 1 {
            return Err("Unsupported Noxmera Sync file".into());
        }
        if document.profile.component() != expected {
            return Err("Sync file belongs to another component".into());
        }
        document.profile.validate()?;
        Ok(document.profile)
    }
}

#[derive(Clone)]
pub struct Preview {
    pub component: Component,
    pub result: Result<Profile, String>,
    /// Names of components whose settings were actually read; empty means defaults.
    pub found: Vec<String>,
}
/// Read only known settings, never entire config folders, worlds, maps or accounts.
pub fn from_instance(store: &InstanceStore, name: &str) -> Result<Vec<Preview>, String> {
    let started = std::time::Instant::now();
    store.load(name).map_err(|e| e.to_string())?;
    let directory = store.directory(name).map_err(|e| e.to_string())?;
    let installed = InstalledMods::for_sync(&directory);
    log::info!(
        "Sync import: mod metadata inspected in {} ms; JARs={}",
        started.elapsed().as_millis(),
        installed
            .as_ref()
            .map(|mods| mods.inspected)
            .unwrap_or_default()
    );
    let previews = Component::ALL
        .into_iter()
        .map(|component| {
            let mut found = Vec::new();
            let result = read_component(&directory, component, &mut found, &installed);
            Preview {
                component,
                result,
                found,
            }
        })
        .collect::<Vec<_>>();
    log::info!(
        "Sync import: preview finished in {} ms; component errors={}",
        started.elapsed().as_millis(),
        previews.iter().filter(|p| p.result.is_err()).count()
    );
    Ok(previews)
}
pub(crate) fn read_component(
    directory: &Path,
    component: Component,
    found: &mut Vec<String>,
    installed: &Result<InstalledMods, String>,
) -> Result<Profile, String> {
    read_component_as(directory, component, found, installed, true)
}
/// `defaults: false` keeps only the settings the instance's files hold, and skips the
/// names of mod keybindings (live Sync compares two readings of the same instance).
pub(crate) fn read_component_as(
    directory: &Path,
    component: Component,
    found: &mut Vec<String>,
    installed: &Result<InstalledMods, String>,
    defaults: bool,
) -> Result<Profile, String> {
    let file = |relative: &str| read(&safe_relative(directory, relative)?);
    let mut profile = Profile::defaults(component);
    match component {
        Component::Minecraft => {
            if let Some(bytes) = file("options.txt")? {
                let text = std::str::from_utf8(&bytes).map_err(|_| "options.txt is not UTF-8")?;
                let settings = if defaults {
                    minecraft::SharedSettings::from_options(text)?
                } else {
                    minecraft::SharedSettings::from_options_present(text)?
                };
                profile = Profile::Minecraft(settings);
                found.push(component.name().into());
            }
        }
        Component::Extras => {
            // Mod keybindings: the names and mods only matter for the editor.
            if let Some(bytes) = file("options.txt")? {
                let text = std::str::from_utf8(&bytes).map_err(|_| "options.txt is not UTF-8")?;
                let keys = minecraft::mod_keys::capture(text);
                if !keys.is_empty() {
                    let mut p = extras::Profile {
                        keys,
                        ..Default::default()
                    };
                    if defaults {
                        p.mods = minecraft::mod_keys::describe(directory, &mut p.keys);
                    }
                    profile = Profile::Extras(p);
                    found.push(component.name().into());
                }
            }
        }
        Component::Sodium | Component::SodiumExtra => {
            let (id, path) = if component == Component::Sodium {
                ("sodium", "config/sodium-options.json")
            } else {
                ("sodium-extra", "config/sodium-extra-options.json")
            };
            if installed.as_ref().map_err(Clone::clone)?.get(id)?.is_some()
                && let Some(bytes) = file(path)?
            {
                profile = match (component, defaults) {
                    (Component::Sodium, true) => {
                        Profile::Sodium(sodium::Profile::from_config(&bytes)?)
                    }
                    (Component::Sodium, false) => {
                        Profile::Sodium(sodium::Profile::from_config_present(&bytes)?)
                    }
                    (_, true) => Profile::SodiumExtra(extra::Profile::from_config(&bytes)?),
                    (_, false) => {
                        Profile::SodiumExtra(extra::Profile::from_config_present(&bytes)?)
                    }
                };
                found.push(component.name().into());
            }
        }
        Component::Xaero => {
            let (p, components) = xaero::import_instance_as(
                directory,
                installed.as_ref().map_err(Clone::clone)?,
                defaults,
            )?;
            profile = Profile::Xaero(p);
            found.extend(components.into_iter().map(|c| c.label().to_owned()));
        }
        Component::Litematica => {
            if installed
                .as_ref()
                .map_err(Clone::clone)?
                .get("litematica")?
                .is_some()
                && let Some(bytes) = file("config/litematica.json")?
            {
                profile = Profile::Litematica(litematica::Profile::from_config(&bytes)?);
                found.push(component.name().into());
            }
        }
        c => {
            let (id, candidates): (&str, &[&str]) = match c {
                Component::Jei => (
                    "jei",
                    &[
                        "config/jei/client/default/jei-client.ini",
                        "config/jei/client/jei-client.ini",
                    ],
                ),
                Component::Rei => (
                    "roughlyenoughitems",
                    &["config/roughlyenoughitems/config.json5"],
                ),
                Component::Emi => ("emi", &["config/emi.css"]),
                _ => unreachable!(),
            };
            if installed.as_ref().map_err(Clone::clone)?.get(id)?.is_some() {
                for path in candidates {
                    if file(path)?.is_some() {
                        let store = recipe::SettingsStore::new(
                            LauncherPaths::new(directory),
                            c.recipe().unwrap(),
                        );
                        let imported = store.import(&safe_relative(directory, path)?)?;
                        let mut p = recipe::Profile::defaults(imported.component);
                        if !defaults {
                            p.values.clear();
                        }
                        p.values.extend(imported.values);
                        p.validate()?;
                        profile = Profile::recipe(p);
                        found.push(c.name().into());
                        break;
                    }
                }
            }
        }
    }
    profile.validate()?;
    Ok(profile)
}

#[cfg(test)]
mod tests;
