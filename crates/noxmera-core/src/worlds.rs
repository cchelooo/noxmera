//! Java worlds: bounded level metadata and streamed, staged filesystem operations.
use crate::{
    InstanceStore,
    storage::{safe_relative, validate_name, validate_portable_name},
};
use fastnbt::Value;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const PAGE_SIZE: usize = 100;
const LEVEL_LIMIT: u64 = 8 * 1024 * 1024;
const TREE_LIMIT: u64 = 64 * 1024 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldEntry {
    pub folder: String,
    pub name: String,
    pub version: String,
    pub last_played: i64,
    pub seed: Option<i64>,
    pub warning: Option<String>,
}
pub struct WorldPage {
    pub entries: Vec<WorldEntry>,
    pub total: usize,
    pub offset: usize,
}
#[derive(Clone)]
pub struct WorldStore {
    instances: InstanceStore,
    name: String,
}
impl WorldStore {
    pub fn new(instances: InstanceStore, name: String) -> Self {
        Self { instances, name }
    }
    fn saves(&self) -> Result<PathBuf, String> {
        safe_relative(
            &self
                .instances
                .directory(&self.name)
                .map_err(|e| e.to_string())?,
            "saves",
        )
    }
    /// The `saves` folder, which may not exist.
    pub fn location(&self) -> Option<PathBuf> {
        self.saves().ok()
    }
    /// The `saves` folder, created if missing, to open it in the file manager.
    pub fn folder(&self) -> Result<PathBuf, String> {
        let saves = self.saves()?;
        fs::create_dir_all(&saves).map_err(err)?;
        Ok(saves)
    }
    /// One world's folder, to copy it to the clipboard.
    pub fn world_path(&self, name: &str) -> Result<PathBuf, String> {
        self.world(name)
    }
    fn world(&self, name: &str) -> Result<PathBuf, String> {
        validate_name(name)?;
        let path = safe_relative(&self.saves()?, name)?;
        directory(&path)?;
        Ok(path)
    }
    pub fn list_page(&self, offset: usize) -> Result<WorldPage, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        Ok(self.page_from_names(&self.names()?, offset))
    }
    fn names(&self) -> Result<Vec<String>, String> {
        let saves = self.saves()?;
        let mut names = vec![];
        if saves.exists() {
            for item in fs::read_dir(saves).map_err(err)? {
                let item = item.map_err(err)?;
                let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !name.starts_with('.') && item.file_type().map_err(err)?.is_dir() {
                    names.push(name);
                    if names.len() > 10_000 {
                        return Err("Demasiados mundos".into());
                    }
                }
            }
        }
        // Most recently played first (level.dat LastPlayed, as Minecraft shows
        // them), then by name; unreadable worlds go last.
        names.sort_by_cached_key(|n| {
            (
                std::cmp::Reverse(self.entry(n).last_played),
                n.to_lowercase(),
            )
        });
        Ok(names)
    }
    pub fn search_names(
        &self,
        text: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<String>, String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        if text.len() > 256 {
            return Err("Search is too long".into());
        }
        let query = crate::search::Query::new(text);
        let mut matches = Vec::new();
        for name in self.names()? {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Search cancelled".into());
            }
            if query.matches(&[&name]) {
                matches.push(name);
                continue;
            }
            let entry = self.entry(&name);
            if query.matches(&[&name, &entry.name, &entry.version]) {
                matches.push(name);
            }
        }
        Ok(matches)
    }
    pub fn list_named_page(&self, names: &[String], offset: usize) -> Result<WorldPage, String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        if names.len() > 10_000 {
            return Err("Too many worlds".into());
        }
        Ok(self.page_from_names(names, offset))
    }
    fn page_from_names(&self, names: &[String], offset: usize) -> WorldPage {
        let total = names.len();
        let offset = if total == 0 {
            0
        } else {
            offset.min((total - 1) / PAGE_SIZE * PAGE_SIZE)
        };
        let entries = names
            .iter()
            .skip(offset)
            .take(PAGE_SIZE)
            .map(|folder| self.entry(folder))
            .collect();
        WorldPage {
            entries,
            total,
            offset,
        }
    }
    fn entry(&self, folder: &str) -> WorldEntry {
        let mut entry = WorldEntry {
            name: folder.to_owned(),
            folder: folder.to_owned(),
            version: String::new(),
            last_played: 0,
            seed: None,
            warning: None,
        };
        match self.world(folder).and_then(|path| read_level(&path)) {
            Ok(root) => {
                if let Some(data) = data(&root) {
                    if let Some(Value::String(name)) = data.get("LevelName") {
                        entry.name = name.chars().take(128).collect();
                    }
                    if let Some(Value::Compound(version)) = data.get("Version")
                        && let Some(Value::String(name)) = version.get("Name")
                    {
                        entry.version = name.chars().take(64).collect();
                    }
                    if let Some(Value::Long(last)) = data.get("LastPlayed") {
                        entry.last_played = *last;
                    }
                    entry.seed = match data.get("WorldGenSettings") {
                        Some(Value::Compound(settings)) => settings.get("seed"),
                        _ => data.get("RandomSeed"),
                    }
                    .and_then(|value| {
                        if let Value::Long(seed) = value {
                            Some(*seed)
                        } else {
                            None
                        }
                    });
                } else {
                    entry.warning = Some("level.dat no contiene Data".into());
                }
            }
            Err(error) => entry.warning = Some(error),
        }
        entry
    }
    pub fn icon(&self, world: &str) -> Result<Option<Vec<u8>>, String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let path = safe_relative(&self.world(world)?, "icon.png")?;
        if !path.exists() {
            return Ok(None);
        }
        regular(&path)?;
        read_bounded(&path, 128 * 1024).map(Some)
    }
    pub fn seed(&self, world: &str) -> Result<i64, String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let root = read_level(&self.world(world)?)?;
        let data = data(&root).ok_or("Data no encontrado")?;
        let value = match data.get("WorldGenSettings") {
            Some(Value::Compound(v)) => v.get("seed"),
            _ => data.get("RandomSeed"),
        };
        match value {
            Some(Value::Long(seed)) => Ok(*seed),
            _ => Err("No se encontró la semilla en level.dat".into()),
        }
    }
    pub fn rename(&self, world: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
            return Err("El nombre debe tener entre 1 y 128 caracteres".into());
        }
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let directory = self.world(world)?;
        let mut root = read_level(&directory)?;
        let Value::Compound(top) = &mut root else {
            return Err("NBT inválido".into());
        };
        let Some(Value::Compound(data)) = top.get_mut("Data") else {
            return Err("Data no encontrado".into());
        };
        data.insert("LevelName".into(), Value::String(name.into()));
        let level = safe_relative(&directory, "level.dat")?;
        let backup = safe_relative(&directory, "level.dat.noxmera-backup")?;
        if !backup.exists() {
            let mut file = tempfile::NamedTempFile::new_in(&directory).map_err(err)?;
            std::io::copy(&mut File::open(&level).map_err(err)?, &mut file).map_err(err)?;
            file.persist_noclobber(backup).map_err(err)?;
        }
        write_level(&directory, &root)
    }
    /// Copies do not reuse session.lock. A staged directory is published only after validation.
    pub fn copy(&self, world: &str) -> Result<String, String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        self.import_directory(&self.world(world)?, world)
    }
    pub fn add(&self, source: &Path) -> Result<String, String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let meta = fs::symlink_metadata(source).map_err(err)?;
        if meta.file_type().is_symlink() {
            return Err("No se pueden importar enlaces simbólicos".into());
        }
        let base = source
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or("World");
        if meta.is_dir() {
            return self.import_directory(
                source,
                source
                    .file_name()
                    .and_then(|v| v.to_str())
                    .unwrap_or("World"),
            );
        }
        if !meta.is_file()
            || source
                .extension()
                .is_none_or(|v| !v.eq_ignore_ascii_case("zip"))
        {
            return Err("Selecciona una carpeta de mundo o un ZIP".into());
        }
        let mut zip = crate::mods::archive(source)?;
        let extracted = tempfile::tempdir().map_err(err)?;
        let mut total = 0_u64;
        for index in 0..zip.len() {
            let item = zip.by_index(index).map_err(err)?;
            if item
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
            {
                return Err("El ZIP contiene un enlace simbólico".into());
            }
            let relative = item
                .enclosed_name()
                .ok_or("Ruta insegura dentro del ZIP")?
                .to_string_lossy()
                .replace('\\', "/");
            let target = safe_relative(extracted.path(), relative.trim_end_matches('/'))?;
            if item.is_dir() {
                fs::create_dir_all(target).map_err(err)?;
                continue;
            }
            total = total.checked_add(item.size()).ok_or("Tamaño inválido")?;
            if total > TREE_LIMIT {
                return Err("El mundo supera 64 GiB".into());
            }
            fs::create_dir_all(target.parent().ok_or("Ruta inválida")?).map_err(err)?;
            let mut out = File::options()
                .write(true)
                .create_new(true)
                .open(target)
                .map_err(err)?;
            let size = item.size();
            let copied = std::io::copy(&mut item.take(size + 1), &mut out).map_err(err)?;
            if copied != size {
                return Err("ZIP con tamaño incorrecto".into());
            }
        }
        let root = if extracted.path().join("level.dat").is_file() {
            extracted.path().to_owned()
        } else {
            let candidates: Vec<_> = fs::read_dir(extracted.path())
                .map_err(err)?
                .filter_map(Result::ok)
                .filter(|v| v.path().join("level.dat").is_file())
                .map(|v| v.path())
                .collect();
            if candidates.len() != 1 {
                return Err("El ZIP debe contener un solo mundo con level.dat".into());
            }
            candidates[0].clone()
        };
        self.import_directory(&root, base)
    }
    fn import_directory(&self, source: &Path, base: &str) -> Result<String, String> {
        directory(source)?;
        read_level(source)?;
        let saves = self.saves()?;
        fs::create_dir_all(&saves).map_err(err)?;
        let base = if validate_portable_name(base).is_ok() {
            base
        } else {
            "World"
        };
        let mut name = base.to_owned();
        for n in 2..=10001 {
            if !safe_relative(&saves, &name)?.exists() {
                break;
            }
            name = format!("{}({n})", base.chars().take(100).collect::<String>());
        }
        let target = safe_relative(&saves, &name)?;
        if target.exists() {
            return Err("No se encontró un nombre libre".into());
        }
        let staged = tempfile::tempdir_in(&saves).map_err(err)?;
        let mut budget = Budget::default();
        copy_tree(source, staged.path(), 0, &mut budget)?;
        read_level(staged.path())?;
        fs::rename(staged.path(), &target).map_err(err)?;
        Ok(name)
    }
    /// Recoverable deletion: to the system Recycle Bin.
    pub fn remove(&self, worlds: &[String]) -> Result<(), String> {
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let sources = worlds
            .iter()
            .map(|w| self.world(w))
            .collect::<Result<Vec<_>, _>>()?;
        crate::trash::move_to_trash(&sources)
    }
}
fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn regular(path: &Path) -> Result<(), String> {
    let m = fs::symlink_metadata(path).map_err(err)?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("Se requiere un archivo local regular".into());
    }
    Ok(())
}
fn directory(path: &Path) -> Result<(), String> {
    let m = fs::symlink_metadata(path).map_err(err)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("Se requiere una carpeta local sin enlaces simbólicos".into());
    }
    Ok(())
}
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    regular(path)?;
    let mut bytes = vec![];
    File::open(path)
        .map_err(err)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > limit {
        return Err("El archivo supera el límite de lectura".into());
    }
    Ok(bytes)
}
fn read_level(folder: &Path) -> Result<Value, String> {
    let compressed = read_bounded(&safe_relative(folder, "level.dat")?, LEVEL_LIMIT)?;
    let mut decoded = vec![];
    GzDecoder::new(&compressed[..])
        .take(LEVEL_LIMIT + 1)
        .read_to_end(&mut decoded)
        .map_err(|_| "level.dat no es GZIP válido")?;
    if decoded.len() as u64 > LEVEL_LIMIT {
        return Err("level.dat supera 8 MiB descomprimidos".into());
    }
    fastnbt::from_bytes_with_opts(&decoded, fastnbt::DeOpts::new().max_seq_len(100_000))
        .map_err(|_| "level.dat contiene NBT inválido".into())
}
fn data(value: &Value) -> Option<&std::collections::HashMap<String, Value>> {
    if let Value::Compound(root) = value
        && let Some(Value::Compound(data)) = root.get("Data")
    {
        Some(data)
    } else {
        None
    }
}
/// A minimal valid world folder, for the launcher's own tests.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn create_test_world(folder: &Path, name: &str) {
    fs::create_dir_all(folder).unwrap();
    let data =
        std::collections::HashMap::from([("LevelName".to_owned(), Value::String(name.to_owned()))]);
    let root = Value::Compound(std::collections::HashMap::from([(
        "Data".to_owned(),
        Value::Compound(data),
    )]));
    write_level(folder, &root).unwrap();
}
fn write_level(folder: &Path, root: &Value) -> Result<(), String> {
    let bytes = fastnbt::to_bytes(root).map_err(err)?;
    if bytes.len() as u64 > LEVEL_LIMIT {
        return Err("level.dat supera el límite".into());
    }
    let mut temporary = tempfile::NamedTempFile::new_in(folder).map_err(err)?;
    {
        let mut writer = GzEncoder::new(&mut temporary, Compression::default());
        writer.write_all(&bytes).map_err(err)?;
        writer.finish().map_err(err)?;
    }
    temporary.as_file().sync_all().map_err(err)?;
    temporary
        .persist(safe_relative(folder, "level.dat")?)
        .map_err(err)?;
    Ok(())
}
#[derive(Default)]
struct Budget {
    files: usize,
    bytes: u64,
}
fn copy_tree(
    source: &Path,
    target: &Path,
    depth: usize,
    budget: &mut Budget,
) -> Result<(), String> {
    if depth > 64 {
        return Err("Demasiados niveles de carpetas".into());
    }
    directory(source)?;
    for item in fs::read_dir(source).map_err(err)? {
        let item = item.map_err(err)?;
        let name = item.file_name();
        if name == "session.lock" && depth == 0 {
            continue;
        }
        budget.files += 1;
        if budget.files > 100_000 {
            return Err("Demasiados archivos en el mundo".into());
        }
        let metadata = fs::symlink_metadata(item.path()).map_err(err)?;
        if metadata.file_type().is_symlink() {
            return Err("El mundo contiene enlaces simbólicos".into());
        }
        let dest = target.join(&name);
        if metadata.is_dir() {
            fs::create_dir(&dest).map_err(err)?;
            copy_tree(&item.path(), &dest, depth + 1, budget)?;
        } else if metadata.is_file() {
            budget.bytes = budget
                .bytes
                .checked_add(metadata.len())
                .ok_or("Tamaño inválido")?;
            if budget.bytes > TREE_LIMIT {
                return Err("El mundo supera 64 GiB".into());
            }
            let copied = fs::copy(item.path(), dest).map_err(err)?;
            if copied != metadata.len() {
                return Err("El mundo cambió durante la copia".into());
            }
        } else {
            return Err("El mundo contiene un archivo especial".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, LauncherPaths};
    fn setup() -> (tempfile::TempDir, WorldStore) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        instances
            .create(&Instance::new("test".into(), "1.21.1".into()))
            .unwrap();
        (root, WorldStore::new(instances, "test".into()))
    }
    fn fixture(path: &Path, modern: bool) {
        fs::create_dir_all(path.join("region")).unwrap();
        let mut data = std::collections::HashMap::from([
            ("LevelName".into(), Value::String("Mundo ñ".into())),
            ("LastPlayed".into(), Value::Long(1700000000000)),
            ("Version".into(), fastnbt::nbt!({"Name":"1.21.1"})),
            (
                "Unknown".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![1, 2, 3])),
            ),
        ]);
        if modern {
            data.insert(
                "WorldGenSettings".into(),
                fastnbt::nbt!({"seed":-9223372036854775807_i64}),
            );
        } else {
            data.insert("RandomSeed".into(), Value::Long(42));
        }
        write_level(
            path,
            &Value::Compound(std::collections::HashMap::from([(
                "Data".into(),
                Value::Compound(data),
            )])),
        )
        .unwrap();
        fs::write(path.join("region/r.0.0.mca"), b"region bytes").unwrap();
        fs::write(path.join("session.lock"), b"lock").unwrap();
    }
    #[test]
    fn search_finds_level_names_outside_the_loaded_page_and_cancels() {
        let (_root, store) = setup();
        let saves = store.saves().unwrap();
        for i in 0..105 {
            fs::create_dir_all(saves.join(format!("world-{i:03}"))).unwrap();
        }
        fixture(&saves.join("z-last"), true);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let all = store.search_names("", &cancel).unwrap();
        assert_eq!(all.len(), 106);
        assert_eq!(
            store.list_named_page(&all, 0).unwrap().entries.len(),
            PAGE_SIZE
        );
        let matches = store.search_names("MUNDO Ñ 1.21", &cancel).unwrap();
        assert_eq!(matches, ["z-last"]);
        assert_eq!(
            store.list_named_page(&matches, 0).unwrap().entries[0].name,
            "Mundo ñ"
        );
        assert!(store.search_names("nomatch", &cancel).unwrap().is_empty());
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(store.search_names("world", &cancel).is_err());
    }
    #[test]
    fn worlds_list_most_recently_played_first() {
        let (_root, store) = setup();
        let saves = store.saves().unwrap();
        for (folder, last) in [("alpha", 100_i64), ("beta", 300), ("gamma", 200)] {
            fixture(&saves.join(folder), true);
            let path = saves.join(folder);
            let mut root = read_level(&path).unwrap();
            if let Value::Compound(top) = &mut root
                && let Some(Value::Compound(data)) = top.get_mut("Data")
            {
                data.insert("LastPlayed".into(), Value::Long(last));
            }
            write_level(&path, &root).unwrap();
        }
        // A folder without level.dat is listed last.
        fs::create_dir_all(saves.join("aaa-empty")).unwrap();
        let order: Vec<_> = store
            .list_page(0)
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.folder)
            .collect();
        assert_eq!(order, ["beta", "gamma", "alpha", "aaa-empty"]);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(store.search_names("", &cancel).unwrap(), order);
    }
    #[test]
    fn metadata_and_rename_preserve_seed_arrays_and_unknown_fields() {
        let (_root, store) = setup();
        let dir = store.saves().unwrap().join("one");
        fixture(&dir, true);
        let before = read_level(&dir).unwrap();
        let page = store.list_page(0).unwrap();
        assert_eq!(page.entries[0].name, "Mundo ñ");
        assert_eq!(page.entries[0].version, "1.21.1");
        assert_eq!(store.seed("one").unwrap(), -9223372036854775807);
        store.rename("one", "Otro ñ").unwrap();
        let after = read_level(&dir).unwrap();
        let old = data(&before).unwrap();
        let new = data(&after).unwrap();
        for (key, value) in old {
            if key != "LevelName" {
                assert_eq!(new.get(key), Some(value));
            }
        }
        assert_eq!(new.get("LevelName"), Some(&Value::String("Otro ñ".into())));
        assert!(dir.join("level.dat.noxmera-backup").is_file());
        assert!(store.rename("one", "\n").is_err());
    }
    #[test]
    fn imports_and_copies_number_names_skip_session_lock_and_keep_sources() {
        let (_root, store) = setup();
        let input = tempfile::tempdir().unwrap();
        let source = input.path().join("World");
        fixture(&source, false);
        assert_eq!(store.add(&source).unwrap(), "World");
        assert_eq!(store.copy("World").unwrap(), "World(2)");
        let copy = store.world("World(2)").unwrap();
        assert_eq!(
            fs::read(copy.join("region/r.0.0.mca")).unwrap(),
            b"region bytes"
        );
        assert!(!copy.join("session.lock").exists());
        assert!(source.join("session.lock").exists());
        assert_eq!(store.seed("World(2)").unwrap(), 42);
        store.remove(&["World(2)".into()]).unwrap();
        assert!(store.world("World(2)").is_err());
        assert!(store.world("World").is_ok());
        // Deleted worlds go to the system Recycle Bin, never a folder in the instance.
        assert!(
            !store
                .instances
                .directory("test")
                .unwrap()
                .join(".noxmera-trash")
                .exists()
        );
    }
    #[test]
    fn zip_import_validates_root_and_rejects_traversal_without_publication() {
        let (_root, store) = setup();
        let input = tempfile::tempdir().unwrap();
        let source = input.path().join("World");
        fixture(&source, false);
        let path = input.path().join("archive.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            zip.start_file("World/level.dat", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&fs::read(source.join("level.dat")).unwrap())
                .unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(store.add(&path).unwrap(), "archive");
        assert_eq!(store.seed("archive").unwrap(), 42);
        {
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            zip.start_file("../outside", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"bad").unwrap();
            zip.finish().unwrap();
        }
        assert!(store.add(&path).is_err());
        assert_eq!(store.list_page(0).unwrap().total, 1);
        assert!(!input.path().join("outside").exists());
    }
    #[test]
    fn corrupt_level_stays_visible_and_cannot_be_renamed() {
        let (_root, store) = setup();
        let dir = store.saves().unwrap().join("broken");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("level.dat"), b"broken").unwrap();
        let page = store.list_page(0).unwrap();
        assert_eq!(page.total, 1);
        assert!(page.entries[0].warning.is_some());
        assert!(store.seed("broken").is_err());
        assert!(store.rename("broken", "new").is_err());
        assert_eq!(fs::read(dir.join("level.dat")).unwrap(), b"broken");
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_fail_copy_before_publishing_and_never_redirect_datapacks() {
        let (_root, store) = setup();
        let dir = store.saves().unwrap().join("one");
        fixture(&dir, false);
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("private"), b"private").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.join("link")).unwrap();
        assert!(store.copy("one").is_err());
        assert_eq!(store.list_page(0).unwrap().total, 1);
        std::os::unix::fs::symlink(outside.path(), dir.join("datapacks")).unwrap();
        let packs =
            crate::mods::ModStore::for_world(store.instances.clone(), "test".into(), "one".into());
        assert!(packs.folder(false).is_err());
        assert_eq!(
            fs::read(outside.path().join("private")).unwrap(),
            b"private"
        );
    }
}
