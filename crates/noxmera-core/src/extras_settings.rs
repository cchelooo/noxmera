//! Extras: settings of mods without a Sync adapter of their own. Today, their keybindings
//! (Create, Freecam, Dynamic FPS…), grouped by the mod that registers them. They follow
//! the same rules as the adapters (inherited by new instances, applied once, live Sync),
//! but Noxmera only knows each binding's `options.txt` line, not the mod's own format.
use crate::{
    LauncherPaths,
    minecraft_settings::mod_keys::{self, ModInfo, ModKey},
    mod_settings::{atomic, read},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

const FILE: &str = "extras-settings.json";
const ICONS: &str = "extras-icons";
const MAX_MODS: usize = 512;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub schema: u32,
    pub enabled: bool,
    #[serde(default)]
    pub keys: BTreeMap<String, ModKey>,
    /// Mods named by `ModKey::mod_id`.
    #[serde(default)]
    pub mods: BTreeMap<String, ModInfo>,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            schema: 1,
            enabled: true,
            keys: BTreeMap::new(),
            mods: BTreeMap::new(),
        }
    }
}
impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1 || self.mods.len() > MAX_MODS {
            return Err("Unsupported Extras profile".into());
        }
        mod_keys::validate(&self.keys)?;
        for (id, info) in &self.mods {
            if !mod_keys::valid_mod_id(id) || !mod_keys::valid_label(&info.name) {
                return Err(format!("Invalid mod in the Extras profile: {id}"));
            }
        }
        Ok(())
    }
    /// The bindings of one options.txt, each assigned to its mod when the instance's JARs
    /// tell which one (`directory` is that instance).
    pub fn from_options(text: &str, directory: Option<&Path>) -> Result<Self, String> {
        let mut profile = Self {
            keys: mod_keys::capture(text),
            ..Default::default()
        };
        if profile.keys.is_empty() {
            return Err("No mod keybindings found in options.txt".into());
        }
        if let Some(directory) = directory {
            profile.mods = mod_keys::describe(directory, &mut profile.keys);
        }
        profile.validate()?;
        Ok(profile)
    }
}

#[derive(Clone)]
pub struct SettingsStore {
    paths: LauncherPaths,
}
pub use crate::minecraft_settings::ApplyProgress;
#[derive(Debug, Default)]
pub struct ApplyReport {
    pub applied: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}
impl SettingsStore {
    pub fn new(paths: LauncherPaths) -> Self {
        Self { paths }
    }
    pub fn load(&self) -> Result<Option<Profile>, String> {
        let path = self.paths.root().join(FILE);
        if let Some(bytes) = read(&path)? {
            let profile: Profile =
                serde_json::from_slice(&bytes).map_err(|e| format!("Extras: {e}"))?;
            profile.validate()?;
            return Ok(Some(profile));
        }
        // Earlier builds kept mod keys in the Minecraft profile: move them here once.
        let legacy = crate::minecraft_settings::SettingsStore::new(self.paths.clone())
            .take_legacy_mod_keys()?;
        let Some((enabled, keys)) = legacy else {
            return Ok(None);
        };
        let profile = Profile {
            enabled,
            keys,
            ..Default::default()
        };
        self.save(&profile)?;
        Ok(Some(profile))
    }
    pub fn save(&self, profile: &Profile) -> Result<(), String> {
        profile.validate()?;
        let path = self.paths.root().join(FILE);
        let previous = read(&path)?;
        let bytes = serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?;
        atomic(&path, &bytes, previous.as_deref())?;
        self.write_icons(profile)
    }
    fn write_icons(&self, profile: &Profile) -> Result<(), String> {
        for (id, info) in &profile.mods {
            if let Some(icon) = &info.icon {
                let path = self.icon(id);
                let old = read(&path).ok().flatten();
                if old.as_deref() != Some(icon.as_slice()) {
                    atomic(&path, icon, old.as_deref())?;
                }
            }
        }
        Ok(())
    }
    pub fn paths(&self) -> &LauncherPaths {
        &self.paths
    }
    /// Where a mod's icon is kept (it may not exist).
    pub fn icon(&self, id: &str) -> std::path::PathBuf {
        self.paths.root().join(ICONS).join(format!("{id}.png"))
    }
    /// From an instance's options.txt; names and mods come from that instance's JARs.
    pub fn import(&self, path: &Path) -> Result<Profile, String> {
        let bytes = read(path)?.ok_or("options.txt not found")?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "options.txt is not UTF-8")?;
        let profile = Profile::from_options(text, path.parent())?;
        // Icons are a cache: shown right away, before the profile is saved.
        if let Err(error) = self.write_icons(&profile) {
            log::warn!("Extras: could not keep mod icons: {error}");
        }
        Ok(profile)
    }
    pub fn stage_new(&self, directory: &Path) -> Result<(), String> {
        match self.load()?.filter(|p| p.enabled) {
            Some(profile) => mod_keys::stage(directory, &profile.keys),
            None => Ok(()),
        }
    }
    /// Explicit application to one instance (Apply my Sync).
    #[cfg(feature = "network")]
    pub(crate) fn apply_saved(
        &self,
        directory: &Path,
        minecraft: &str,
    ) -> Result<Option<crate::mod_settings::compatibility::Selection>, String> {
        let Some(profile) = self.load()?.filter(|p| p.enabled) else {
            return Ok(None);
        };
        Ok(Some(apply_to(&profile, directory, minecraft)?))
    }
    pub fn apply_existing<G>(
        &self,
        profile: &Profile,
        reserve: impl Fn(&str) -> Result<G, String>,
        progress: impl Fn(ApplyProgress),
    ) -> Result<ApplyReport, String> {
        profile.validate()?;
        let store = crate::InstanceStore::new(self.paths.clone());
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
                let document = store.load(&name).map_err(|e| e.to_string())?;
                let directory = store.directory(&name).map_err(|e| e.to_string())?;
                apply_to(profile, &directory, &document.instance.version)
            })();
            match result {
                Ok(_) => report.applied += 1,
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
/// Bindings whose line the instance has are applied now; the rest wait for their mod.
fn apply_to(
    profile: &Profile,
    directory: &Path,
    minecraft: &str,
) -> Result<crate::mod_settings::compatibility::Selection, String> {
    mod_keys::stage(directory, &profile.keys)?;
    let (_, waiting) = mod_keys::apply_pending(directory, minecraft)?;
    let mut selection = crate::mod_settings::compatibility::Selection::default();
    if waiting < profile.keys.len() {
        selection.applied.insert("Extras".into());
    }
    if waiting > 0 {
        selection.deferred.insert("Extras".into());
    }
    Ok(selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_mod_keys_move_from_the_minecraft_profile_once() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        std::fs::write(
            root.path().join("minecraft-settings.json"),
            r#"{"schema":2,"enabled":false,"values":{"renderDistance":"9"},"mod_keys":{"key_key.freecam.toggle":{"value":"key.keyboard.f6"}}}"#,
        )
        .unwrap();
        let store = SettingsStore::new(paths.clone());
        let profile = store.load().unwrap().unwrap();
        assert!(!profile.enabled);
        assert_eq!(
            profile.keys["key_key.freecam.toggle"].value,
            "key.keyboard.f6"
        );
        // Moved, not copied: the Minecraft profile keeps only its own settings.
        let minecraft =
            std::fs::read_to_string(root.path().join("minecraft-settings.json")).unwrap();
        assert!(!minecraft.contains("mod_keys"));
        assert!(minecraft.contains("renderDistance"));
        assert_eq!(store.load().unwrap().unwrap(), profile);
    }
    #[test]
    fn icons_are_files_next_to_the_profile() {
        let root = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(LauncherPaths::new(root.path()));
        let mut profile = Profile::default();
        profile.mods.insert(
            "freecam".into(),
            ModInfo {
                name: "Freecam".into(),
                icon: Some(b"\x89PNG\r\n\x1a\nicon".to_vec()),
            },
        );
        store.save(&profile).unwrap();
        assert_eq!(
            std::fs::read(store.icon("freecam")).unwrap(),
            b"\x89PNG\r\n\x1a\nicon"
        );
        let saved = std::fs::read_to_string(root.path().join(FILE)).unwrap();
        assert!(!saved.contains("icon"));
        assert!(
            store.load().unwrap().unwrap().mods["freecam"]
                .icon
                .is_none()
        );
    }
}
