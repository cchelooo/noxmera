//! Local PNG gallery with bounded thumbnails and a single larger viewer image.
use crate::{
    InstanceStore,
    instance_files::read,
    storage::{safe_relative, validate_name},
};
use std::{fs, io::Cursor, path::PathBuf, time::SystemTime};
const LIMIT: u64 = 32 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotEntry {
    pub name: String,
    pub modified: SystemTime,
}
#[derive(Clone)]
pub struct ScreenshotStore {
    instances: InstanceStore,
    instance: String,
}
impl ScreenshotStore {
    pub fn new(instances: InstanceStore, instance: String) -> Self {
        Self {
            instances,
            instance,
        }
    }
    pub fn folder(&self) -> Result<PathBuf, String> {
        self.instances
            .load(&self.instance)
            .map_err(|e| e.to_string())?;
        safe_relative(
            &self
                .instances
                .directory(&self.instance)
                .map_err(|e| e.to_string())?,
            "screenshots",
        )
    }
    pub fn list(&self) -> Result<Vec<ScreenshotEntry>, String> {
        let folder = self.folder()?;
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.to_string()),
        };
        let mut output = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("png"))
            {
                continue;
            }
            let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if output.len() >= 10000 {
                return Err("Screenshot list exceeds 10,000 images".into());
            }
            output.push(ScreenshotEntry {
                name,
                modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
        output.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| b.name.cmp(&a.name))
        });
        Ok(output)
    }
    pub fn image_path(&self, name: &str) -> Result<PathBuf, String> {
        validate_name(name)?;
        if !std::path::Path::new(name)
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            return Err("Screenshot must be a PNG".into());
        }
        let path = safe_relative(&self.folder()?, name)?;
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return Err("Screenshot must be a local image".into());
        }
        Ok(path)
    }
    pub fn thumbnail(&self, name: &str) -> Result<image::RgbaImage, String> {
        self.decode(name, 320, 180)
    }
    /// Validate the entire selection before deleting any local PNGs.
    pub fn remove(&self, names: &[String]) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        if names.len() > 10_000 {
            return Err("Too many screenshots".into());
        }
        let paths = names
            .iter()
            .map(|name| self.image_path(name))
            .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
        crate::trash::move_to_trash(&paths.into_iter().collect::<Vec<_>>())
    }
    /// Renames one screenshot; ".png" is added when missing. Returns the new name.
    pub fn rename(&self, from: &str, to: &str) -> Result<String, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let source = self.image_path(from)?;
        let mut name = to.trim().to_owned();
        if !name.to_ascii_lowercase().ends_with(".png") {
            name.push_str(".png");
        }
        validate_name(&name)?;
        if name == from {
            return Ok(name);
        }
        let target = safe_relative(&self.folder()?, &name)?;
        // A case-only rename on Windows is the same file, not a collision.
        if fs::symlink_metadata(&target).is_ok() && !name.eq_ignore_ascii_case(from) {
            return Err("A screenshot with that name already exists".into());
        }
        fs::rename(source, target).map_err(|e| e.to_string())?;
        Ok(name)
    }
    /// The original PNG and its full-size RGBA pixels (to copy to the clipboard).
    pub fn original(&self, name: &str) -> Result<(PathBuf, Vec<u8>, image::RgbaImage), String> {
        let path = self.image_path(name)?;
        let bytes = read(&path, LIMIT)?.ok_or("Screenshot no longer exists")?;
        let mut reader =
            image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let image = reader
            .decode()
            .map_err(|_| "Could not read this screenshot (invalid PNG or too large)".to_owned())?
            .into_rgba8();
        Ok((path, bytes, image))
    }
    /// Fit the in-launcher viewer without retaining an unbounded original.
    pub fn preview(&self, name: &str) -> Result<image::RgbaImage, String> {
        self.decode(name, 1920, 1080)
    }
    fn decode(&self, name: &str, width: u32, height: u32) -> Result<image::RgbaImage, String> {
        let bytes = read(&self.image_path(name)?, LIMIT)?.ok_or("Screenshot no longer exists")?;
        let mut reader =
            image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let decoded = reader.decode().map_err(|_| {
            "Could not preview this screenshot (invalid PNG or decoding limit)".to_owned()
        })?;
        let mut image = decoded
            .thumbnail(width.min(decoded.width()), height.min(decoded.height()))
            .into_rgba8();
        for pixel in image.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_lists_only_local_pngs_and_keeps_original_images_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        instances
            .create(&crate::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances, "test".into());
        assert!(store.list().unwrap().is_empty());
        let folder = store.folder().unwrap();
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("capture ñ #1.png");
        image::RgbaImage::from_pixel(640, 360, image::Rgba([255, 0, 10, 255]))
            .save(&path)
            .unwrap();
        fs::write(folder.join("notes.txt"), "keep").unwrap();
        fs::create_dir(folder.join("directory.png")).unwrap();
        fs::write(folder.join("corrupt.png"), b"bad PNG").unwrap();
        let before = fs::read(&path).unwrap();
        assert_eq!(store.list().unwrap().len(), 2);
        let thumbnail = store.thumbnail("capture ñ #1.png").unwrap();
        assert_eq!(thumbnail.dimensions(), (320, 180));
        assert_eq!(thumbnail.get_pixel(0, 0).0, [10, 0, 255, 255]);
        assert!(store.thumbnail("corrupt.png").is_err());
        let preview = store.preview("capture ñ #1.png").unwrap();
        assert_eq!(preview.dimensions(), (640, 360));
        assert_eq!(preview.get_pixel(0, 0).0, [10, 0, 255, 255]);
        assert!(store.preview("corrupt.png").is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(store.image_path("../outside.png").is_err());
        assert!(store.image_path("notes.txt").is_err());
        fs::remove_file(path).unwrap();
        assert!(store.image_path("capture ñ #1.png").is_err());
    }
    #[test]
    fn bulk_remove_preflights_local_pngs_without_touching_other_files() {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        instances
            .create(&crate::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances, "test".into());
        let folder = store.folder().unwrap();
        fs::create_dir(&folder).unwrap();
        for name in ["a.png", "b.png", "keep.png", "notes.txt"] {
            fs::write(folder.join(name), b"keep").unwrap();
        }
        fs::create_dir(folder.join("directory.png")).unwrap();
        for invalid in ["../b.png", "notes.txt", "directory.png", "missing.png"] {
            assert!(store.remove(&["a.png".into(), invalid.into()]).is_err());
            assert!(folder.join("a.png").is_file());
        }
        store
            .remove(&["a.png".into(), "b.png".into(), "a.png".into()])
            .unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(folder.join("keep.png").is_file());
        assert_eq!(fs::read(folder.join("notes.txt")).unwrap(), b"keep");
    }
    #[test]
    fn oversized_screenshot_is_listed_but_not_decoded() {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        instances
            .create(&crate::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances, "test".into());
        let folder = store.folder().unwrap();
        fs::create_dir(&folder).unwrap();
        fs::File::create(folder.join("large.png"))
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(store.thumbnail("large.png").is_err());
        assert!(store.preview("large.png").is_err());
    }
    #[test]
    fn viewer_bounds_large_images_without_changing_the_original() {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        instances
            .create(&crate::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances, "test".into());
        fs::create_dir(store.folder().unwrap()).unwrap();
        let path = store.folder().unwrap().join("wide.png");
        image::RgbaImage::new(2560, 1440).save(&path).unwrap();
        let before = fs::read(&path).unwrap();
        assert_eq!(
            store.preview("wide.png").unwrap().dimensions(),
            (1920, 1080)
        );
        assert_eq!(fs::read(path).unwrap(), before);
    }
    #[test]
    #[ignore = "requires explicit NOXMERA_EDITOR_DATA_DIR and NOXMERA_EDITOR_INSTANCE; read-only"]
    fn inspect_prepared_editor_instance_without_writing() {
        let root =
            PathBuf::from(std::env::var_os("NOXMERA_EDITOR_DATA_DIR").expect("reference root"));
        let instance = std::env::var("NOXMERA_EDITOR_INSTANCE").expect("reference instance");
        let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
        let instances =
            InstanceStore::new(crate::LauncherPaths::new(root).with_folders(settings.folders));
        let servers = crate::servers::ServerStore::new(instances.clone(), instance.clone());
        let path = servers.folder().unwrap().join("servers.dat");
        let before = fs::read(&path).unwrap();
        let document = servers.load().unwrap();
        let gallery = ScreenshotStore::new(instances, instance);
        let entries = gallery.list().unwrap();
        assert!(!entries.is_empty());
        for entry in &entries {
            let path = gallery.image_path(&entry.name).unwrap();
            let original = fs::read(&path).unwrap();
            let thumb = gallery.thumbnail(&entry.name).unwrap();
            assert!(thumb.width() <= 320 && thumb.height() <= 180);
            assert_eq!(fs::read(path).unwrap(), original);
        }
        assert_eq!(fs::read(path).unwrap(), before);
        eprintln!(
            "{} visible servers and {} screenshots inspected without writes",
            document.entries().len(),
            entries.len()
        );
    }

    #[test]
    fn rename_adds_png_rejects_collisions_and_unsafe_names_and_original_reads_full_size() {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        instances
            .create(&crate::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances, "test".into());
        let folder = store.folder().unwrap();
        fs::create_dir_all(&folder).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbaImage::from_pixel(1920, 1080, image::Rgba([1, 2, 3, 255]))
                .save(folder.join(name))
                .unwrap();
        }
        assert_eq!(store.rename("a.png", " base ").unwrap(), "base.png");
        assert!(folder.join("base.png").exists() && !folder.join("a.png").exists());
        assert!(store.rename("base.png", "b").is_err(), "b.png exists");
        assert!(store.rename("base.png", "../outside").is_err());
        assert!(store.rename("missing.png", "x").is_err());
        assert_eq!(store.rename("base.png", "Base.PNG").unwrap(), "Base.PNG");
        let (path, bytes, image) = store.original("Base.PNG").unwrap();
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert_eq!(image.dimensions(), (1920, 1080));
        assert_eq!(image.get_pixel(0, 0).0, [1, 2, 3, 255], "RGBA, not swapped");
    }
}
