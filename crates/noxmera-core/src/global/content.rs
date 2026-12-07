//! Explicitly shared files and server addresses; never arbitrary Minecraft options.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedContent {
    #[serde(default)]
    pub resource_packs: Vec<ModFile>,
    #[serde(default)]
    pub servers: Vec<SharedServer>,
    #[serde(default)]
    pub active_resource_packs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pack_files: Vec<ModFile>,
    /// Address of the shared server that new copies list first in Multiplayer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_server: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedServer {
    pub name: String,
    pub address: String,
}
impl SharedContent {
    pub fn is_empty(&self) -> bool {
        self.resource_packs.is_empty()
            && self.servers.is_empty()
            && self.active_resource_packs.is_empty()
            && self.pack_files.is_empty()
    }
    pub(super) fn validate(&self, mut total: u64) -> Result<(), String> {
        if self.resource_packs.len() > 256 || self.servers.len() > 128 {
            return Err("Too much shared Global content".into());
        }
        let mut names = BTreeSet::new();
        for file in &self.resource_packs {
            file.validate_file(true)?;
            if !names.insert(file.name.to_lowercase()) {
                return Err("Duplicate Global resource pack".into());
            }
            total = total
                .checked_add(file.size)
                .ok_or("Invalid Global content size")?;
        }
        if total > MAX_PACK_BYTES {
            return Err("Global instance exceeds 8 GiB".into());
        }
        super::pack::validate(&self.pack_files, total)?;
        let mut active = BTreeSet::new();
        for reference in &self.active_resource_packs {
            let name = reference.strip_prefix("file/").unwrap_or(reference);
            if !self.resource_packs.iter().any(|file| file.name == name) || !active.insert(name) {
                return Err("Invalid shared resource pack order".into());
            }
        }
        names.clear();
        for server in &self.servers {
            crate::servers::validate(&server.name, &server.address)?;
            if server.address != server.address.trim()
                || server.name != server.name.trim()
                || !names.insert(server.address.to_lowercase())
            {
                return Err("Duplicate or invalid shared server address".into());
            }
        }
        if let Some(default) = &self.default_server
            && !self.servers.iter().any(|server| &server.address == default)
        {
            return Err("The default server must be one of the shared servers".into());
        }
        Ok(())
    }
}

pub(super) fn scan(
    store: &crate::InstanceStore,
    name: &str,
    root: &std::path::Path,
    control: &crate::mod_catalog::DownloadControl,
    index: &mut super::local::HashIndex,
) -> Result<SharedContent, String> {
    use crate::storage::safe_relative;
    let folder = safe_relative(root, "resourcepacks")?;
    let mut content = SharedContent {
        pack_files: super::pack::scan_indexed(root, control, index)?,
        ..Default::default()
    };
    match std::fs::read_dir(&folder) {
        Ok(entries) => {
            for entry in entries {
                control.check()?;
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "Invalid resource pack filename")?;
                if !name.ends_with(".zip") {
                    continue;
                }
                let path = safe_relative(&folder, &name)?;
                let file =
                    index.file(&format!("resourcepacks/{name}"), &path, name, true, control)?;
                content.resource_packs.push(file);
                if content.resource_packs.len() > 256 {
                    return Err("Too many shared resource packs".into());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    content
        .resource_packs
        .sort_by_key(|file| file.name.to_lowercase());
    for server in crate::servers::ServerStore::new(store.clone(), name.into())
        .load()?
        .entries()
    {
        content.servers.push(SharedServer {
            name: server.name.trim().into(),
            address: server.address.trim().into(),
        });
    }
    content
        .servers
        .sort_by_key(|server| server.address.to_lowercase());
    let bytes = crate::instance_files::read(&safe_relative(root, "options.txt")?, 2 * 1024 * 1024)?;
    let active = read_active(bytes.as_deref())?;
    content.active_resource_packs = active
        .into_iter()
        .filter(|reference| {
            content
                .resource_packs
                .iter()
                .any(|file| file.name == reference.strip_prefix("file/").unwrap_or(reference))
        })
        .collect();
    content.validate(0)?;
    Ok(content)
}
fn read_active(bytes: Option<&[u8]>) -> Result<Vec<String>, String> {
    let Some(bytes) = bytes else {
        return Ok(vec!["vanilla".into()]);
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "Invalid options.txt; file kept")?;
    let mut lines = text
        .lines()
        .filter_map(|line| line.strip_prefix("resourcePacks:"));
    let Some(value) = lines.next() else {
        return Ok(vec!["vanilla".into()]);
    };
    if lines.next().is_some() {
        return Err("Duplicate resourcePacks setting; file kept".into());
    }
    let values: Vec<String> =
        serde_json::from_str(value).map_err(|_| "Invalid resourcePacks setting; file kept")?;
    if values.len() > 1024 || values.iter().any(|v| v.len() > 512) {
        return Err("Resource pack order exceeds limits".into());
    }
    Ok(values)
}
pub(super) fn merge_options(
    bytes: Option<&[u8]>,
    old: &SharedContent,
    next: &SharedContent,
) -> Result<Vec<u8>, String> {
    let mut active = read_active(bytes)?;
    active.retain(|reference| {
        !old.resource_packs
            .iter()
            .chain(&next.resource_packs)
            .any(|file| file.name == reference.strip_prefix("file/").unwrap_or(reference))
    });
    active.extend(next.active_resource_packs.iter().cloned());
    let line = format!(
        "resourcePacks:{}",
        serde_json::to_string(&active).map_err(|e| e.to_string())?
    );
    let text = std::str::from_utf8(bytes.unwrap_or_default())
        .map_err(|_| "Invalid options.txt; file kept")?;
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut found = false;
    let mut output = String::new();
    for raw in text.split_inclusive('\n') {
        if raw.starts_with("resourcePacks:") {
            output.push_str(&line);
            if raw.ends_with('\n') {
                output.push_str(ending);
            }
            found = true;
        } else {
            output.push_str(raw);
        }
    }
    if !found {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push_str(ending);
        }
        output.push_str(&line);
        output.push_str(ending);
    }
    Ok(output.into_bytes())
}
/// New copy only, after personal Sync created options.txt: adds the pack's
/// active resource packs to it (or creates a file with just that order).
pub(super) fn stage_new_options(
    target: &std::path::Path,
    next: &SharedContent,
) -> Result<(), String> {
    if next.resource_packs.is_empty() {
        return Ok(());
    }
    let path = crate::storage::safe_relative(target, "options.txt")?;
    let current = crate::instance_files::read(&path, 2 * 1024 * 1024)?;
    let options = merge_options(current.as_deref(), &SharedContent::default(), next)?;
    std::fs::write(path, options).map_err(|e| e.to_string())
}
pub(super) fn revision(root: &std::path::Path) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (name, limit) in [
        ("servers.dat", 4 * 1024 * 1024),
        ("options.txt", 2 * 1024 * 1024),
    ] {
        let bytes =
            crate::instance_files::read(&crate::storage::safe_relative(root, name)?, limit)?;
        hash.update([u8::from(bytes.is_some())]);
        if let Some(bytes) = bytes {
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
    Ok(hash.finalize().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pack_order_changes_only_its_option_preserving_personal_entries_and_line_endings() {
        let file = |name: &str| ModFile {
            name: name.into(),
            size: 1,
            sha1: "a".repeat(40),
            sha256: "b".repeat(64),
            chunks: vec![Chunk {
                sha256: "b".repeat(64),
                size: 1,
            }],
        };
        let old = SharedContent {
            resource_packs: vec![file("old.zip"), file("keep.zip")],
            servers: vec![],
            active_resource_packs: vec!["file/old.zip".into(), "file/keep.zip".into()],
            ..Default::default()
        };
        let next = SharedContent {
            resource_packs: vec![file("keep.zip"), file("new.zip")],
            servers: vec![],
            active_resource_packs: vec!["file/new.zip".into(), "file/keep.zip".into()],
            ..Default::default()
        };
        let original=b"key_key.forward:key.keyboard.r\r\nresourcePacks:[\"vanilla\",\"file/personal.zip\",\"file/old.zip\",\"file/keep.zip\"]\r\nincompatibleResourcePacks:[]\r\ncustom:keep";
        let result =
            String::from_utf8(merge_options(Some(original), &old, &next).unwrap()).unwrap();
        assert_eq!(
            result,
            "key_key.forward:key.keyboard.r\r\nresourcePacks:[\"vanilla\",\"file/personal.zip\",\"file/new.zip\",\"file/keep.zip\"]\r\nincompatibleResourcePacks:[]\r\ncustom:keep"
        );
        assert!(merge_options(Some(b"resourcePacks:broken\n"), &old, &next).is_err());
        assert!(merge_options(Some(b"resourcePacks:[]\nresourcePacks:[]\n"), &old, &next).is_err());
    }
}
