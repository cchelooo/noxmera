use std::path::{Path, PathBuf};

/// Preserve the existing data location on macOS, Windows and Linux.
#[derive(Clone, Debug)]
pub struct LauncherPaths {
    root: PathBuf,
    folders: crate::launcher_settings::Folders,
}

impl LauncherPaths {
    pub fn discover() -> Result<Self, &'static str> {
        dirs::config_dir()
            .map(|path| Self::new(path.join("Noxmera Launcher")))
            .ok_or("No se pudo localizar el directorio de configuración")
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            folders: Default::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn folders(&self) -> &crate::launcher_settings::Folders {
        &self.folders
    }

    pub fn instances(&self) -> PathBuf {
        crate::launcher_settings::Folders::resolve(&self.root, &self.folders.instances)
    }
    pub fn with_folders(mut self, folders: crate::launcher_settings::Folders) -> Self {
        self.folders = folders;
        self
    }
    pub fn java(&self) -> PathBuf {
        crate::launcher_settings::Folders::resolve(&self.root, &self.folders.java)
    }
    pub fn skins(&self) -> PathBuf {
        crate::launcher_settings::Folders::resolve(&self.root, &self.folders.skins)
    }
    pub fn icons(&self) -> PathBuf {
        crate::launcher_settings::Folders::resolve(&self.root, &self.folders.icons)
    }
    pub fn downloads(&self) -> PathBuf {
        crate::launcher_settings::Folders::resolve(&self.root, &self.folders.downloads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configured_folders_use_absolute_or_data_relative_paths_without_migration() {
        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let original = LauncherPaths::new(root.path());
        let store = crate::InstanceStore::new(original.clone());
        store
            .create(&crate::Instance::new("Existing".into(), "1.21.1".into()))
            .unwrap();
        let folders = crate::launcher_settings::Folders {
            instances: external.path().join("My instances"),
            java: "custom/java".into(),
            skins: "custom/skins".into(),
            downloads: external.path().join("Downloads"),
            ..Default::default()
        };
        let updated = original.clone().with_folders(folders);
        assert_eq!(updated.root(), original.root());
        assert_eq!(updated.instances(), external.path().join("My instances"));
        assert_eq!(updated.java(), root.path().join("custom/java"));
        assert_eq!(updated.skins(), root.path().join("custom/skins"));
        assert_eq!(updated.downloads(), external.path().join("Downloads"));
        assert_eq!(original.instances(), root.path().join("instances"));
        let new_store = crate::InstanceStore::new(updated.clone());
        assert!(new_store.load("Existing").is_err());
        assert!(store.load("Existing").is_ok());
        new_store
            .create(&crate::Instance::new("New".into(), "1.21.1".into()))
            .unwrap();
        assert!(updated.instances().join("New").is_dir());
        assert!(!original.instances().join("New").exists());
        #[cfg(feature = "network")]
        assert_eq!(
            crate::skins::SkinStore::new(&updated).folder().unwrap(),
            updated.skins()
        );
    }
}
