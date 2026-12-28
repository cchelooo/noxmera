//! Metadata snapshot owned by one inspection, never a persistent/stale mod cache.
use crate::{mods::JarArchive, storage::safe_relative};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(crate) const SYNC_IDS: &[&str] = &[
    "sodium",
    "sodium-extra",
    "xaerominimap",
    "xaeroworldmap",
    "jei",
    "roughlyenoughitems",
    "emi",
    "litematica",
];

#[derive(Clone)]
pub(crate) struct InstalledMod {
    pub version: String,
    pub path: PathBuf,
}
#[derive(Default)]
pub(crate) struct InstalledMods {
    mods: BTreeMap<String, Vec<InstalledMod>>,
    pub inspected: usize,
}
impl InstalledMods {
    pub fn for_sync(directory: &Path) -> Result<Self, String> {
        Self::scan(directory, SYNC_IDS)
    }
    pub fn scan(directory: &Path, ids: &[&str]) -> Result<Self, String> {
        Self::scan_where(directory, ids, |_| true)
    }
    /// Opens only JARs whose file name passes `keep`; metadata still decides the id.
    pub fn scan_where(
        directory: &Path,
        ids: &[&str],
        keep: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        let folder = safe_relative(directory, "mods")?;
        let mut snapshot = Self::default();
        if !folder.exists() {
            return Ok(snapshot);
        }
        for item in fs::read_dir(folder).map_err(|e| e.to_string())? {
            let path = item.map_err(|e| e.to_string())?.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
            {
                continue;
            }
            if !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(&keep)
            {
                continue;
            }
            snapshot.inspected += 1;
            if snapshot.inspected > 4096 {
                return Err("Too many mods to identify settings format".into());
            }
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 512 * 1024 * 1024 {
                continue;
            }
            let Ok(mut archive) = crate::mods::archive(&path) else {
                continue;
            };
            for (id, version) in metadata(&mut archive)? {
                if ids.contains(&id.as_str()) {
                    let entries = snapshot.mods.entry(id).or_default();
                    // A Forge JAR can repeat its metadata in both descriptors.
                    if !entries.iter().any(|entry| entry.path == path) {
                        entries.push(InstalledMod {
                            version,
                            path: path.clone(),
                        });
                    }
                }
            }
        }
        Ok(snapshot)
    }
    pub fn get(&self, id: &str) -> Result<Option<&InstalledMod>, String> {
        match self.mods.get(id).map(Vec::as_slice).unwrap_or_default() {
            [] => Ok(None),
            [entry] => Ok(Some(entry)),
            _ => Err("Multiple active mod JARs; configuration kept".into()),
        }
    }
}
fn metadata(archive: &mut JarArchive) -> Result<Vec<(String, String)>, String> {
    let mut modules = Vec::new();
    if let Ok(mut entry) = archive.by_name("fabric.mod.json") {
        if entry.size() > 64 * 1024 {
            return Ok(modules);
        }
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(64 * 1024 + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() > 64 * 1024 {
            return Ok(modules);
        }
        if let Ok(meta) = serde_json::from_slice::<Value>(&data)
            && let (Some(id), Some(version)) = (meta["id"].as_str(), meta["version"].as_str())
        {
            modules.push((id.into(), version.into()));
        }
        return Ok(modules);
    }
    for name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        let Ok(mut entry) = archive.by_name(name) else {
            continue;
        };
        if entry.size() > 64 * 1024 {
            continue;
        }
        let mut data = String::new();
        entry
            .by_ref()
            .take(64 * 1024 + 1)
            .read_to_string(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() > 64 * 1024 {
            continue;
        }
        if let Ok(meta) = toml::from_str::<toml::Value>(&data)
            && let Some(mods) = meta.get("mods").and_then(toml::Value::as_array)
        {
            for module in mods {
                if let (Some(id), Some(version)) = (
                    module.get("modId").and_then(toml::Value::as_str),
                    module.get("version").and_then(toml::Value::as_str),
                ) {
                    modules.push((id.into(), version.into()));
                }
            }
        }
    }
    Ok(modules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn renamed_neoforge_multi_mod_jar_and_duplicate_descriptors_share_one_identity() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("mods")).unwrap();
        let path = root.path().join("mods/renamed.JAR");
        let mut jar = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, text) in [
            (
                "META-INF/neoforge.mods.toml",
                "[[mods]]\nmodId='jei'\nversion='19.0.0'\n[[mods]]\nmodId='roughlyenoughitems'\nversion='16.0.0'\n[[mods]]\nmodId='unrelated'\nversion='1.0'\n",
            ),
            (
                "META-INF/mods.toml",
                "[[mods]]\nmodId='jei'\nversion='19.0.0'\n",
            ),
        ] {
            jar.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            jar.write_all(text.as_bytes()).unwrap();
        }
        jar.finish().unwrap();
        fs::copy(&path, root.path().join("mods/duplicate.jar.disabled")).unwrap();
        let found = InstalledMods::for_sync(root.path()).unwrap();
        assert_eq!(found.get("jei").unwrap().unwrap().version, "19.0.0");
        assert_eq!(
            found.get("roughlyenoughitems").unwrap().unwrap().version,
            "16.0.0"
        );
        assert!(found.get("unrelated").unwrap().is_none());
        assert!(found.get("sodium").unwrap().is_none());
    }
}
