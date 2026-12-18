//! A deselected delta retains the published value, including a deselected removal.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
/// Every publishable file may be unchecked (mods + packs + modpack files).
const MAX_EXCLUSIONS: usize = 20_000;
const EXCLUSIONS_BYTES: u64 = 12 * 1024 * 1024;

/// Key of the loader version's change. Shared files always sit in a folder, so no
/// file can have it.
pub const LOADER: &str = "loader";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Removed,
}
/// Groups of the change list, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeCategory {
    Loader,
    Mods,
    ResourcePacks,
    Shaders,
    Servers,
    Config,
    DefaultConfigs,
    Scripts,
    Datapacks,
    Other,
}
impl ChangeCategory {
    /// The category of a `PublishChange::key`.
    pub fn of(key: &str) -> Self {
        match key.split('/').next().unwrap_or_default() {
            LOADER => Self::Loader,
            "mods" => Self::Mods,
            "resourcepacks" => Self::ResourcePacks,
            "shaderpacks" => Self::Shaders,
            "servers" => Self::Servers,
            "config" => Self::Config,
            "defaultconfigs" => Self::DefaultConfigs,
            "kubejs" | "scripts" => Self::Scripts,
            "datapacks" | "global_packs" | "openloader" | "paxi" => Self::Datapacks,
            _ => Self::Other,
        }
    }
    /// After the first publication, `config/` changes start unchecked: they
    /// are mostly each player's preferences (the first publication shares the
    /// pack's defaults). Scripts, datapacks and `defaultconfigs` are the pack's
    /// content and the game does not rewrite them, so they stay checked.
    pub fn unchecked_by_default(self) -> bool {
        self == Self::Config
    }
}
#[derive(Clone, Debug)]
pub struct PublishChange {
    pub key: String,
    pub kind: ChangeKind,
}
#[derive(Clone, Default)]
pub struct PublishReview {
    pub baseline: Option<Manifest>,
    pub excluded: BTreeSet<String>,
    /// Address of the shared server new copies list first, if any. It must stay
    /// among the published servers (see `publish_selected`).
    pub default_server: Option<String>,
}
fn entries(manifest: &Manifest) -> BTreeMap<String, serde_json::Value> {
    let mut entries = BTreeMap::new();
    for file in &manifest.mods {
        entries.insert(
            format!("mods/{}", file.name),
            serde_json::to_value(file).unwrap(),
        );
    }
    for file in &manifest.content.resource_packs {
        entries.insert(
            format!("resourcepacks/{}", file.name),
            serde_json::to_value(file).unwrap(),
        );
    }
    for file in &manifest.content.pack_files {
        entries.insert(file.name.clone(), serde_json::to_value(file).unwrap());
    }
    for server in &manifest.content.servers {
        entries.insert(
            format!("servers/{}", server.address.to_lowercase()),
            serde_json::to_value(server).unwrap(),
        );
    }
    if !manifest.content.active_resource_packs.is_empty() {
        entries.insert(
            "resourcepacks/order".into(),
            serde_json::to_value(&manifest.content.active_resource_packs).unwrap(),
        );
    }
    entries
}
/// The published and local loader versions, when only the version differs. Another
/// Minecraft or loader needs a new Global instance.
pub fn loader_change<'a>(
    local: &'a Manifest,
    baseline: Option<&'a Manifest>,
) -> Option<(&'a str, &'a str)> {
    let old = baseline?;
    let versions = (
        old.loader_version.as_deref()?,
        local.loader_version.as_deref()?,
    );
    (old.minecraft == local.minecraft && old.loader == local.loader && versions.0 != versions.1)
        .then_some(versions)
}
/// Grouped by `ChangeCategory`, then by key.
pub fn publish_changes(local: &Manifest, baseline: Option<&Manifest>) -> Vec<PublishChange> {
    let loader = loader_change(local, baseline).map(|_| PublishChange {
        key: LOADER.into(),
        kind: ChangeKind::Modified,
    });
    let local = entries(local);
    let old = baseline.map(entries).unwrap_or_default();
    let mut changes: Vec<PublishChange> = local
        .keys()
        .chain(old.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|key| {
            let kind = match (old.get(&key), local.get(&key)) {
                (None, Some(_)) => ChangeKind::Added,
                (Some(_), None) => ChangeKind::Removed,
                (Some(a), Some(b)) if a != b => ChangeKind::Modified,
                _ => return None,
            };
            Some(PublishChange { key, kind })
        })
        .chain(loader)
        .collect();
    // Stable: keys stay alphabetical inside each group.
    changes.sort_by_key(|change| ChangeCategory::of(&change.key));
    changes
}
impl PublishReview {
    pub(super) fn apply(&self, source: &mut Manifest) {
        let baseline = self.baseline.as_ref();
        if let Some(old) = baseline
            && self.excluded.contains(LOADER)
            && old.loader == source.loader
        {
            source.loader_version = old.loader_version.clone();
        }
        fn files(
            local: &mut Vec<ModFile>,
            old: &[ModFile],
            excluded: &BTreeSet<String>,
            folder: &str,
        ) {
            let key = |file: &ModFile| {
                if folder.is_empty() {
                    file.name.clone()
                } else {
                    format!("{folder}/{}", file.name)
                }
            };
            local.retain(|file| !excluded.contains(&key(file)));
            local.extend(
                old.iter()
                    .filter(|file| excluded.contains(&key(file)))
                    .cloned(),
            );
            local.sort_by_key(|file| file.name.to_lowercase());
        }
        files(
            &mut source.mods,
            baseline.map_or(&[], |m| m.mods.as_slice()),
            &self.excluded,
            "mods",
        );
        files(
            &mut source.content.resource_packs,
            baseline.map_or(&[], |m| m.content.resource_packs.as_slice()),
            &self.excluded,
            "resourcepacks",
        );
        files(
            &mut source.content.pack_files,
            baseline.map_or(&[], |m| m.content.pack_files.as_slice()),
            &self.excluded,
            "",
        );
        source.content.servers.retain(|server| {
            !self
                .excluded
                .contains(&format!("servers/{}", server.address.to_lowercase()))
        });
        if let Some(old) = baseline {
            source.content.servers.extend(
                old.content
                    .servers
                    .iter()
                    .filter(|server| {
                        self.excluded
                            .contains(&format!("servers/{}", server.address.to_lowercase()))
                    })
                    .cloned(),
            );
        }
        source
            .content
            .servers
            .sort_by_key(|server| server.address.to_lowercase());
        if self.excluded.contains("resourcepacks/order") {
            source.content.active_resource_packs = baseline
                .map(|m| m.content.active_resource_packs.clone())
                .unwrap_or_default();
        }
        source.content.active_resource_packs.retain(|reference| {
            source
                .content
                .resource_packs
                .iter()
                .any(|f| f.name == reference.strip_prefix("file/").unwrap_or(reference))
        });
        source.content.default_server = self.default_server.as_ref().and_then(|wanted| {
            source
                .content
                .servers
                .iter()
                .find(|server| server.address.eq_ignore_ascii_case(wanted))
                .map(|server| server.address.clone())
        });
    }
}

pub fn read_publish_exclusions(
    store: &crate::InstanceStore,
    name: &str,
) -> Result<BTreeSet<String>, String> {
    let root = store.directory(name).map_err(|e| e.to_string())?;
    let path = crate::storage::safe_relative(&root, ".noxmera-global-selection.json")?;
    let values: BTreeSet<String> = crate::instance_files::read(&path, EXCLUSIONS_BYTES)?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|_| "Invalid Global publication selection".to_owned())
        })
        .transpose()?
        .unwrap_or_default();
    if values.len() > MAX_EXCLUSIONS || values.iter().any(|v| v.len() > 512) {
        return Err("Global publication selection exceeds limits".into());
    }
    Ok(values)
}
pub(super) fn save_exclusions(
    root: &std::path::Path,
    excluded: &BTreeSet<String>,
) -> Result<(), String> {
    if excluded.len() > MAX_EXCLUSIONS || excluded.iter().any(|v| v.len() > 512) {
        return Err("Global publication selection exceeds limits".into());
    }
    let path = crate::storage::safe_relative(root, ".noxmera-global-selection.json")?;
    let old = crate::instance_files::read(&path, EXCLUSIONS_BYTES)?;
    crate::instance_files::replace(
        &path,
        &serde_json::to_vec(excluded).map_err(|e| e.to_string())?,
        old.as_deref(),
        1024 * 1024,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_group_by_category_and_only_config_starts_unchecked() {
        for (key, category) in [
            (LOADER, ChangeCategory::Loader),
            ("mods/sodium.jar", ChangeCategory::Mods),
            ("resourcepacks/order", ChangeCategory::ResourcePacks),
            ("shaderpacks/complementary.zip", ChangeCategory::Shaders),
            ("servers/play.example.net", ChangeCategory::Servers),
            ("config/iris.properties", ChangeCategory::Config),
            (
                "defaultconfigs/ftbquests.snbt",
                ChangeCategory::DefaultConfigs,
            ),
            ("kubejs/server_scripts/main.js", ChangeCategory::Scripts),
            ("scripts/recipes.zs", ChangeCategory::Scripts),
            ("datapacks/x/pack.mcmeta", ChangeCategory::Datapacks),
            ("fancymenu_data/menu.txt", ChangeCategory::Other),
        ] {
            assert_eq!(ChangeCategory::of(key), category, "{key}");
            assert_eq!(
                category.unchecked_by_default(),
                category == ChangeCategory::Config
            );
        }
        let file = |name: &str| ModFile {
            name: name.into(),
            size: 1,
            sha1: "1".repeat(40),
            sha256: "1".repeat(64),
            chunks: vec![],
        };
        let mut local = Manifest {
            schema: SCHEMA,
            instance_id: "0".repeat(32),
            revision: 1,
            name: "Pack".into(),
            minecraft: "1.21.1".into(),
            loader: None,
            loader_version: None,
            mods: vec![file("z.jar")],
            content: SharedContent::default(),
        };
        local.content.pack_files = vec![
            file("config/a.toml"),
            file("kubejs/a.js"),
            file("config/b.toml"),
        ];
        let keys: Vec<_> = publish_changes(&local, None)
            .into_iter()
            .map(|c| c.key)
            .collect();
        assert_eq!(
            keys,
            [
                "mods/z.jar",
                "config/a.toml",
                "config/b.toml",
                "kubejs/a.js"
            ]
        );
    }
}
