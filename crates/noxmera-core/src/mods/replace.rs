//! Swapping a resource or data pack for another version of itself (the version
//! for the instance's Minecraft, found on Modrinth): same enabled state, same place
//! in the game's resource pack order, and the old file in the trash.
use super::{ModStore, is_enabled};
use crate::{content::ContentKind, storage::safe_relative};
use std::{fs, path::Path};

const OPTIONS_LIMIT: u64 = 2 * 1024 * 1024;

impl ModStore {
    /// Puts `new_file` (a verified download outside the list's folder) in place of
    /// the pack `old`, named `new_name`. Returns the file name it ended with.
    pub fn replace_pack(
        &self,
        old: &str,
        new_file: &Path,
        new_name: &str,
    ) -> Result<String, String> {
        if !matches!(self.kind, ContentKind::ResourcePack | ContentKind::DataPack) {
            return Err("Solo se pueden reemplazar resource packs y data packs".into());
        }
        crate::storage::validate_name(new_name)?;
        let enabled = is_enabled(old);
        let final_name = if enabled {
            new_name.to_owned()
        } else {
            format!("{new_name}.disabled")
        };
        if !self.kind.accepts(&final_name) || !is_enabled(new_name) {
            return Err("El archivo descargado no es un pack .zip".into());
        }
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let old_path = self.file(old)?;
        let folder = self.directory()?;
        let target = safe_relative(&folder, &final_name)?;
        let same_name = final_name.eq_ignore_ascii_case(old);
        if !same_name && target.try_exists().map_err(|e| e.to_string())? {
            return Err(format!("Ya existe {final_name}; no se sobrescribirá"));
        }
        // A copy next to the pack first, so the swap itself is two renames.
        let mut staged = tempfile::NamedTempFile::new_in(&folder).map_err(|e| e.to_string())?;
        std::io::copy(
            &mut fs::File::open(new_file).map_err(|e| e.to_string())?,
            &mut staged,
        )
        .map_err(|e| e.to_string())?;
        staged.as_file().sync_all().map_err(|e| e.to_string())?;
        crate::trash::move_to_trash(std::slice::from_ref(&old_path))?;
        if let Err(error) = staged.persist_noclobber(&target) {
            return Err(format!(
                "No se pudo guardar {final_name}: {}. El pack anterior está en la Papelera.",
                error.error
            ));
        }
        if enabled && self.kind == ContentKind::ResourcePack && self.world.is_none() {
            let instance = self
                .instances
                .directory(&self.name)
                .map_err(|e| e.to_string())?;
            let options = safe_relative(&instance, "options.txt")?;
            if let Some(bytes) = crate::instance_files::read(&options, OPTIONS_LIMIT)?
                && let Some(next) = renamed_in_options(&bytes, old, &final_name)
            {
                crate::instance_files::replace(&options, &next, Some(&bytes), OPTIONS_LIMIT)?;
            }
        }
        Ok(final_name)
    }
}

/// `options.txt` with `file/<old>` renamed to `file/<new>` in the active resource
/// packs, so the pack keeps its place, and taken out of the ones accepted as
/// incompatible: the new file is the version for this Minecraft. `None` when the
/// file does not name it or cannot be read as the game writes it.
pub(crate) fn renamed_in_options(bytes: &[u8], old: &str, new: &str) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (old, new) = (format!("file/{old}"), format!("file/{new}"));
    let mut changed = false;
    let mut output = String::with_capacity(text.len() + new.len());
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let ending = &raw[line.len()..];
        let renamed = ["resourcePacks:", "incompatibleResourcePacks:"]
            .into_iter()
            .find_map(|key| {
                let mut values: Vec<String> = serde_json::from_str(line.strip_prefix(key)?).ok()?;
                let index = values.iter().position(|value| *value == old)?;
                if key == "resourcePacks:" {
                    values[index] = new.clone();
                } else {
                    values.remove(index);
                }
                Some(format!("{key}{}", serde_json::to_string(&values).ok()?))
            });
        match renamed {
            Some(line) => {
                changed = true;
                output.push_str(&line);
            }
            None => output.push_str(line),
        }
        output.push_str(ending);
    }
    changed.then(|| output.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, InstanceStore, LauncherPaths};

    #[test]
    fn options_keep_the_pack_in_its_place_under_its_new_name() {
        let options = b"lang:es_es\r\nresourcePacks:[\"vanilla\",\"file/Old 1.20.zip\",\"file/Other.zip\"]\r\nincompatibleResourcePacks:[\"file/Old 1.20.zip\"]\r\nfov:0.5";
        let next = renamed_in_options(options, "Old 1.20.zip", "New 1.21.zip").unwrap();
        assert_eq!(
            String::from_utf8(next).unwrap(),
            "lang:es_es\r\nresourcePacks:[\"vanilla\",\"file/New 1.21.zip\",\"file/Other.zip\"]\r\nincompatibleResourcePacks:[]\r\nfov:0.5"
        );
        assert!(renamed_in_options(options, "Missing.zip", "New.zip").is_none());
        assert!(renamed_in_options(b"resourcePacks:broken\n", "a.zip", "b.zip").is_none());
    }

    #[test]
    fn a_pack_is_replaced_keeping_its_state_and_order() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("Packs".into(), "1.21.1".into()))
            .unwrap();
        let instance = store.directory("Packs").unwrap();
        let packs = instance.join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Old.zip"), b"old").unwrap();
        fs::write(packs.join("Off.zip.disabled"), b"off").unwrap();
        fs::write(packs.join("Taken.zip"), b"taken").unwrap();
        fs::write(
            instance.join("options.txt"),
            "resourcePacks:[\"vanilla\",\"file/Old.zip\",\"file/Taken.zip\"]\n",
        )
        .unwrap();
        let download = tempfile::tempdir().unwrap();
        let new_file = download.path().join("download");
        fs::write(&new_file, b"new").unwrap();
        let store = ModStore::for_content(store, "Packs".into(), ContentKind::ResourcePack);

        assert_eq!(
            store.replace_pack("Old.zip", &new_file, "New.zip").unwrap(),
            "New.zip"
        );
        assert!(!packs.join("Old.zip").exists());
        assert_eq!(fs::read(packs.join("New.zip")).unwrap(), b"new");
        assert_eq!(
            fs::read_to_string(instance.join("options.txt")).unwrap(),
            "resourcePacks:[\"vanilla\",\"file/New.zip\",\"file/Taken.zip\"]\n"
        );
        // A disabled pack stays disabled.
        assert_eq!(
            store
                .replace_pack("Off.zip.disabled", &new_file, "On.zip")
                .unwrap(),
            "On.zip.disabled"
        );
        assert!(!packs.join("Off.zip.disabled").exists());
        // Nothing is overwritten, and only packs are accepted.
        assert!(
            store
                .replace_pack("New.zip", &new_file, "Taken.zip")
                .is_err()
        );
        assert_eq!(fs::read(packs.join("Taken.zip")).unwrap(), b"taken");
        assert!(packs.join("New.zip").exists());
        assert!(store.replace_pack("New.zip", &new_file, "mod.jar").is_err());
    }
}
