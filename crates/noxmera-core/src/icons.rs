//! Instance icon references and the launcher's local, normalized PNG library.
pub const BUILTINS: &[(&str, &str)] = &[
    ("minecraft", "Minecraft"),
    ("fabric", "Fabric"),
    ("forge", "Forge"),
    ("neoforge", "NeoForge"),
    ("quilt", "Quilt"),
];

pub fn valid_reference(value: &str) -> bool {
    value
        .strip_prefix("builtin:")
        .is_some_and(|id| BUILTINS.iter().any(|(key, _)| *key == id))
        || custom_id(value).is_some()
}

pub fn custom_id(reference: &str) -> Option<&str> {
    reference.strip_prefix("custom:").filter(|id| {
        id.len() == 64
            && id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

#[cfg(feature = "network")]
mod library {
    use super::*;
    use crate::InstanceStore;
    use serde::{Deserialize, Serialize};
    use sha2::{Digest, Sha256};
    use std::{
        fs::{self, File},
        io::{Read, Write},
        path::{Path, PathBuf},
    };

    pub const MAX_ICONS: usize = 512;
    const MAX_INDEX: u64 = 256 * 1024;
    const MAX_PNG: u64 = 256 * 1024;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct IconEntry {
        pub id: String,
        pub name: String,
    }

    #[derive(Clone)]
    pub struct IconStore {
        instances: InstanceStore,
    }

    impl IconStore {
        pub fn new(instances: InstanceStore) -> Self {
            Self { instances }
        }
        pub fn root(&self) -> PathBuf {
            self.instances.paths().icons()
        }

        fn checked_root(&self) -> Result<PathBuf, String> {
            let root = self.root();
            reject_link(&root)?;
            Ok(root)
        }

        pub fn image_path(&self, reference: &str) -> Result<PathBuf, String> {
            let id = custom_id(reference).ok_or("Invalid custom icon")?;
            let path = self.checked_root()?.join(format!("{id}.png"));
            reject_link(&path)?;
            Ok(path)
        }

        fn index(&self) -> Result<Vec<IconEntry>, String> {
            let path = self.checked_root()?.join("library.json");
            let bytes = match read_bounded(&path, MAX_INDEX) {
                Ok(bytes) => bytes,
                Err(_) if !path.try_exists().map_err(|e| e.to_string())? => return Ok(vec![]),
                Err(error) => return Err(error),
            };
            let entries: Vec<IconEntry> =
                serde_json::from_slice(&bytes).map_err(|_| "Invalid icon library")?;
            if entries.len() > MAX_ICONS
                || entries.iter().any(|entry| {
                    custom_id(&entry.id).is_none()
                        || entry.name.len() > 320
                        || entry.name.chars().any(char::is_control)
                })
            {
                return Err("Invalid icon library".into());
            }
            let mut unique = std::collections::HashSet::new();
            if entries.iter().any(|entry| !unique.insert(&entry.id)) {
                return Err("Duplicate icon ID".into());
            }
            Ok(entries)
        }

        pub fn list(&self) -> Result<Vec<IconEntry>, String> {
            let mut entries = self.index()?;
            entries.retain(|entry| {
                self.image_path(&entry.id)
                    .ok()
                    .and_then(|path| fs::symlink_metadata(path).ok())
                    .is_some_and(|meta| {
                        meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= MAX_PNG
                    })
            });
            Ok(entries)
        }

        fn save_index(&self, entries: &[IconEntry]) -> Result<(), String> {
            let root = self.checked_root()?;
            let bytes = serde_json::to_vec(entries).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > MAX_INDEX {
                return Err("Icon library is too large".into());
            }
            write_atomic(&root.join("library.json"), &bytes)
        }

        /// Accept only small, already normalized PNGs; the UI decodes source formats off-thread.
        pub fn import_png(&self, name: &str, png: &[u8]) -> Result<IconEntry, String> {
            if png.len() as u64 > MAX_PNG {
                return Err("Icon image is too large".into());
            }
            let mut reader =
                image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(128);
            limits.max_image_height = Some(128);
            limits.max_alloc = Some(256 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|_| "Invalid icon PNG")?;
            if image.width() != 128 || image.height() != 128 {
                return Err("Icon must be 128 × 128".into());
            }
            let entry = IconEntry {
                id: format!("custom:{:x}", Sha256::digest(png)),
                name: name
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(80)
                    .collect::<String>()
                    .trim()
                    .to_owned(),
            };
            let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
            let root = self.checked_root()?;
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            let mut entries = self.index()?;
            let existing = entries.iter().find(|old| old.id == entry.id).cloned();
            if existing.is_none() && entries.len() >= MAX_ICONS {
                return Err("Icon library is full".into());
            }
            // Reimport repairs a removed/corrupt PNG even if its metadata already exists.
            write_atomic(&self.image_path(&entry.id)?, png)?;
            if let Some(existing) = existing {
                return Ok(existing);
            }
            entries.push(entry.clone());
            self.save_index(&entries)?;
            Ok(entry)
        }

        pub fn delete(&self, reference: &str) -> Result<(), String> {
            if custom_id(reference).is_none() {
                return Err("Built-in icons cannot be deleted".into());
            }
            let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
            let mut entries = self.index()?;
            let path = self.image_path(reference)?;
            if path.exists() {
                crate::trash::move_one_to_trash(&path)?;
            }
            entries.retain(|entry| entry.id != reference);
            self.save_index(&entries)
        }
    }

    fn reject_link(path: &Path) -> Result<(), String> {
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err("Icon paths cannot be symbolic links".into());
        }
        Ok(())
    }
    fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, String> {
        reject_link(path)?;
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|e| e.to_string())?
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > max {
            return Err("Icon file is too large".into());
        }
        Ok(bytes)
    }
    fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
        reject_link(path)?;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid icon path")?)
            .map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
#[cfg(feature = "network")]
pub use library::{IconEntry, IconStore, MAX_ICONS};

#[cfg(all(test, feature = "network"))]
mod tests {
    use super::*;
    use crate::{Instance, InstanceStore, LauncherPaths};
    fn png() -> Vec<u8> {
        let mut output = std::io::Cursor::new(vec![]);
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            128,
            128,
            image::Rgba([10, 20, 30, 255]),
        ))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
        output.into_inner()
    }

    #[test]
    fn delayed_artwork_does_not_overwrite_a_newer_instance_edit() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("Pack".into(), "1.21.1".into()))
            .unwrap();
        let entry = IconStore::new(store.clone())
            .import_png("Pack", &png())
            .unwrap();
        let expected = store.load("Pack").unwrap().revision().to_vec();
        store.set_icon("Pack", Some("builtin:forge")).unwrap();
        assert!(
            !store
                .set_icon_if_revision("Pack", &entry.id, &expected)
                .unwrap()
        );
        assert_eq!(
            store.load("Pack").unwrap().instance.icon.as_deref(),
            Some("builtin:forge")
        );
        let current = store.load("Pack").unwrap().revision().to_vec();
        assert!(
            store
                .set_icon_if_revision("Pack", &entry.id, &current)
                .unwrap()
        );
        assert_eq!(
            store.load("Pack").unwrap().instance.icon.as_deref(),
            Some(entry.id.as_str())
        );
    }
    #[test]
    fn imports_deduplicate_repair_persist_and_preserve_other_instance_fields() {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("Fixture".into(), "1.21.4".into());
        instance
            .extra
            .insert("future".into(), serde_json::json!({"keep": true}));
        instance.min_memory = Some(768);
        instances.create(&instance).unwrap();
        let icons = IconStore::new(instances.clone());
        let png = png();
        let icon = icons.import_png("Picture", &png).unwrap();
        assert_eq!(icons.import_png("Duplicate", &png).unwrap(), icon);
        assert_eq!(icons.list().unwrap(), vec![icon.clone()]);
        instances.set_icon("Fixture", Some(&icon.id)).unwrap();
        assert_eq!(
            instances.list_summaries().unwrap().instances[0]
                .icon
                .as_deref(),
            Some(icon.id.as_str())
        );
        let saved = instances.load("Fixture").unwrap().instance;
        assert_eq!(saved.min_memory, Some(768));
        assert_eq!(saved.extra, instance.extra);
        std::fs::remove_file(icons.image_path(&icon.id).unwrap()).unwrap();
        assert!(icons.list().unwrap().is_empty());
        assert!(instances.set_icon("Fixture", Some(&icon.id)).is_err());
        assert_eq!(icons.import_png("Restored", &png).unwrap(), icon);
        assert_eq!(icons.list().unwrap().len(), 1);
        icons.delete(&icon.id).unwrap();
        assert!(icons.list().unwrap().is_empty());
        assert!(icons.delete("builtin:fabric").is_err());
        // A missing reference can safely fall back without rewriting other instances.
        assert_eq!(
            instances.load("Fixture").unwrap().instance.icon.as_deref(),
            Some(icon.id.as_str())
        );
        instances
            .set_icon("Fixture", Some("builtin:fabric"))
            .unwrap();
        instances.set_icon("Fixture", None).unwrap();
        assert!(instances.load("Fixture").unwrap().instance.icon.is_none());
    }

    #[test]
    fn paths_and_payloads_are_bounded_and_configured_icon_folder_is_used() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            LauncherPaths::new(root.path()).with_folders(crate::launcher_settings::Folders {
                icons: "custom-pictures".into(),
                ..Default::default()
            });
        let instances = InstanceStore::new(paths);
        instances
            .create(&Instance::new("Fixture".into(), "1.21.4".into()))
            .unwrap();
        let icons = IconStore::new(instances.clone());
        let icon = icons.import_png("Icon", &png()).unwrap();
        assert!(
            icons
                .image_path(&icon.id)
                .unwrap()
                .starts_with(root.path().join("custom-pictures"))
        );
        for id in [
            "../outside",
            "custom:../outside",
            "builtin:unknown",
            "file:///private.png",
            "data:image/png;base64,abc",
        ] {
            assert!(!valid_reference(id));
            assert!(instances.set_icon("Fixture", Some(id)).is_err());
            assert!(icons.delete(id).is_err());
        }
        assert!(icons.import_png("Invalid", b"invalid").is_err());
        assert!(icons.import_png("Large", &vec![0; 256 * 1024 + 1]).is_err());
        std::fs::write(icons.root().join("library.json"), vec![0; 256 * 1024 + 1]).unwrap();
        assert!(icons.list().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn owned_library_paths_never_follow_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        let icons = IconStore::new(instances);
        std::os::unix::fs::symlink(external.path(), icons.root()).unwrap();
        assert!(icons.import_png("Icon", &png()).is_err());
        assert!(icons.list().is_err());
        assert_eq!(std::fs::read_dir(external.path()).unwrap().count(), 0);
    }
}
