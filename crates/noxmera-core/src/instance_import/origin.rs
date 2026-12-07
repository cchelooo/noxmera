use super::{DetectedInstance, Source, is_link, read_bounded, regular_dir};
use crate::{Instance, InstanceStore};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

const ORIGIN: &str = "noxmeraImport";
pub(super) type Inventory = (BTreeMap<String, u64>, Option<Vec<u8>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportStatus {
    /// A surviving instance records this exact launcher/source path.
    Recorded,
    /// An older, unmarked profile matches name/version/loader and installed data.
    LegacyMatch,
}
fn path_key(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.into_owned()
    }
}
fn source_key(candidate: &DetectedInstance) -> &'static str {
    if candidate.archive.is_some() {
        return "prism-zip";
    }
    match candidate.source {
        Source::Prism => "prism",
        Source::CurseForge => "curseforge",
        Source::ModrinthApp => "modrinth-app",
        Source::MultiMC => "multimc",
    }
}
pub(super) fn stamp(candidate: &DetectedInstance) -> Instance {
    let mut instance = candidate.instance.clone();
    instance.extra.insert(
        ORIGIN.into(),
        json!({"schema":1, "source":source_key(candidate), "path":path_key(&candidate.directory)}),
    );
    instance
}

/// Read-only lookup. Receipts live in instance.json, survive rename/restart, and
/// disappear on deletion. Legacy matches are advisory, never proof of provenance.
pub fn imported_statuses(
    store: &InstanceStore,
    candidates: &[DetectedInstance],
) -> Result<HashMap<PathBuf, ImportStatus>, String> {
    let mut statuses = HashMap::new();
    let mut legacy = Vec::new();
    let mut sources: HashMap<&str, HashMap<String, &DetectedInstance>> = HashMap::new();
    for candidate in candidates {
        sources
            .entry(source_key(candidate))
            .or_default()
            .insert(path_key(&candidate.directory), candidate);
    }
    for name in store.names().map_err(|e| e.to_string())? {
        let Ok(document) = store.load(&name) else {
            continue;
        };
        let existing = document.instance;
        let mut recorded = false;
        if let Some(origin) = existing
            .extra
            .get(ORIGIN)
            .filter(|o| o["schema"].as_u64() == Some(1))
            && let Some(candidate) = origin["source"]
                .as_str()
                .and_then(|key| sources.get(key))
                .and_then(|paths| origin["path"].as_str().and_then(|path| paths.get(path)))
            && same_version(&existing, &candidate.instance)
        {
            statuses.insert(candidate.directory.clone(), ImportStatus::Recorded);
            recorded = true;
        }
        if !recorded
            && existing.version.len() <= 96
            && existing
                .loader_version
                .as_ref()
                .is_none_or(|v| v.len() <= 96)
        {
            // Do not retain icons, launch arguments or arbitrary extra JSON for every instance.
            legacy.push(Instance {
                name: existing.name,
                version: existing.version,
                loader: existing.loader,
                loader_version: existing.loader_version,
                ..Default::default()
            });
        }
    }
    for candidate in candidates {
        if statuses.contains_key(&candidate.directory) {
            continue;
        }
        let matching: Vec<_> = legacy
            .iter()
            .filter(|existing| {
                same_version(existing, &candidate.instance)
                    && matching_name(&existing.name, &candidate.instance.name)
            })
            .collect();
        if matching.is_empty() {
            continue;
        }
        let inventory = if let Some(path) = &candidate.archive {
            #[cfg(feature = "mods")]
            {
                super::archive::legacy_inventory(path).ok()
            }
            #[cfg(not(feature = "mods"))]
            {
                let _ = path;
                None
            }
        } else {
            file_inventory(&candidate.game_dir).ok()
        };
        let Some((mods, options)) = inventory else {
            continue;
        };
        // Empty, never-launched profiles have no identifying game data.
        if mods.is_empty() && options.is_none() {
            continue;
        }
        for existing in matching {
            let Ok(directory) = store.directory(&existing.name) else {
                continue;
            };
            let Ok((other_mods, other_options)) = file_inventory(&directory) else {
                continue;
            };
            if mods == other_mods && (!mods.is_empty() || options == other_options) {
                statuses.insert(candidate.directory.clone(), ImportStatus::LegacyMatch);
                break;
            }
        }
    }
    Ok(statuses)
}
fn same_version(a: &Instance, b: &Instance) -> bool {
    a.version == b.version
        && a.loader.as_deref().filter(|s| *s != "vanilla")
            == b.loader.as_deref().filter(|s| *s != "vanilla")
        && a.loader_version == b.loader_version
}
fn matching_name(existing: &str, source: &str) -> bool {
    existing == source
        || existing
            .strip_prefix(source)
            .and_then(|s| s.strip_prefix('('))
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|n| n >= 2)
}
pub(super) fn file_inventory(directory: &Path) -> Result<Inventory, String> {
    regular_dir(directory)?;
    let mods_dir = directory.join("mods");
    let mut mods = BTreeMap::new();
    if mods_dir.try_exists().map_err(|e| e.to_string())? {
        regular_dir(&mods_dir)?;
        for (index, entry) in fs::read_dir(mods_dir)
            .map_err(|e| e.to_string())?
            .enumerate()
        {
            if index >= 4096 {
                return Err("Demasiados mods para comparar un perfil legacy".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if meta.is_dir() && !is_link(&meta) && entry.file_name() == ".index" {
                continue;
            }
            if is_link(&meta) || !meta.is_file() {
                return Err("Perfil de mods no comparable".into());
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "Nombre no Unicode")?;
            if is_mod(&name) {
                mods.insert(name, meta.len());
            }
        }
    }
    let path = directory.join("options.txt");
    let options = if path.try_exists().map_err(|e| e.to_string())? {
        Some(read_bounded(&path, 1024 * 1024)?)
    } else {
        None
    };
    Ok((mods, options))
}
pub(super) fn is_mod(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".jar") || name.ends_with(".jar.disabled") || name.ends_with(".zip")
}
