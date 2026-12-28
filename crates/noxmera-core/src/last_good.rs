//! «Ayer funcionaba»: what an instance had the last time it closed well, what is
//! different now, and the way back.
//!
//! At every launch the mods that load are written down, and each JAR gets a second name
//! (a hard link) in a private folder: it takes no space and no reading, and the JAR is
//! still there after an update or a deletion. When the session ends well, that becomes the
//! good one, with a copy of the settings files as they were left. Nothing runs meanwhile.
use crate::{
    Instance, InstanceStore,
    mod_catalog::modpack::merge::INVENTORY,
    mods::{self, ModStore},
    storage::safe_relative,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

mod compare;
mod restore;
#[cfg(test)]
mod tests;
pub use compare::{
    Comparison, Kind, ModDifference, PackDifference, SettingDifference, Side, compare,
};
pub use restore::{Choice, Restored, restore, undo};

/// Beside the undoable changes: left out of copies, imports, exports and Global.
const FOLDER: &str = ".noxmera-optimization/sessions";
const STARTED: &str = "started.json";
const GOOD: &str = "good.json";
const GOOD_FILES: &str = "good-files.zip";
const SCHEMA: u32 = 1;
const LIMIT: u64 = 8 * 1024 * 1024;
const MAX_MODS: usize = 10_000;
/// Folders whose small text files are kept. Images, models and databases are not what
/// stops an instance, and they are most of the weight.
const SETTINGS: &[&str] = &["config", "defaultconfigs", "kubejs"];
const FILE_LIMIT: u64 = 256 * 1024;
const FILES_LIMIT: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Jar {
    file: String,
    size: u64,
    /// Nanoseconds since 1970: with the size, it tells whether it is the same file.
    modified: u64,
}
impl Jar {
    fn of(file: &str, metadata: &fs::Metadata) -> Self {
        let modified = metadata.modified().ok();
        let since = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        Self {
            file: file.to_owned(),
            size: metadata.len(),
            modified: since.map_or(0, |since| since.as_nanos() as u64),
        }
    }
    fn key(&self) -> String {
        format!("{:x}-{:x}", self.size, self.modified)
    }
    fn is(&self, metadata: &fs::Metadata) -> bool {
        *self == Self::of(&self.file, metadata)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Session {
    schema: u32,
    /// Seconds since 1970.
    started: u64,
    #[serde(default)]
    closed: u64,
    instance: Instance,
    /// The mods that loaded, and the ones that were turned off.
    mods: Vec<Jar>,
    disabled: Vec<String>,
    /// The list of files of its modpack, which an update replaces.
    #[serde(default)]
    pack: Option<Jar>,
    /// Whether the settings files were kept too.
    #[serde(default)]
    files: bool,
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}

struct Place {
    instance: PathBuf,
    folder: PathBuf,
}
impl Place {
    fn new(store: &InstanceStore, name: &str) -> Result<Self, String> {
        let instance = store.directory(name).map_err(|e| e.to_string())?;
        Ok(Self {
            folder: safe_relative(&instance, FOLDER)?,
            instance,
        })
    }
    fn file(&self, name: &str) -> Result<PathBuf, String> {
        safe_relative(&self.folder, name)
    }
    fn mods(&self) -> Result<PathBuf, String> {
        safe_relative(&self.instance, "mods")
    }
    fn kept(&self, jar: &Jar) -> Result<PathBuf, String> {
        self.file(&format!("jars/{}/{}", jar.key(), jar.file))
    }
    /// The JAR as it was, unless something wrote over it.
    fn available(&self, jar: &Jar) -> Option<PathBuf> {
        let path = self.kept(jar).ok()?;
        let metadata = fs::symlink_metadata(&path).ok()?;
        (metadata.is_file() && jar.is(&metadata)).then_some(path)
    }
    fn read(&self, name: &str) -> Option<Session> {
        let bytes = crate::instance_files::read(&self.file(name).ok()?, LIMIT);
        let session: Session = serde_json::from_slice(&bytes.ok()??).ok()?;
        (session.schema == SCHEMA).then_some(session)
    }
    fn write(&self, name: &str, value: &impl Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        self.replace(name, &bytes)
    }
    fn replace(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let mut file = tempfile::NamedTempFile::new_in(&self.folder).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.persist(self.file(name)?).map_err(|e| e.to_string())?;
        Ok(())
    }
    fn forget(&self, name: &str) {
        if let Ok(path) = self.file(name) {
            let _ = fs::remove_file(path);
        }
    }
    /// Drops the second names that neither session needs.
    fn prune(&self) {
        let sessions = [self.read(STARTED), self.read(GOOD)];
        let used = sessions.iter().flatten();
        let used = used.flat_map(|session| session.mods.iter().chain(&session.pack));
        let used: BTreeSet<_> = used.map(Jar::key).collect();
        let jars = self.file("jars").map(fs::read_dir);
        for entry in jars.into_iter().flatten().flatten().flatten() {
            let known = entry
                .file_name()
                .to_str()
                .is_some_and(|key| used.contains(key));
            if !known && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// The mods of the folder: the ones that load, and the names of the ones turned off.
fn mods_in(folder: &Path) -> (Vec<Jar>, Vec<String>) {
    let (mut active, mut disabled) = (vec![], vec![]);
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    for entry in entries.take(MAX_MODS) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(metadata) = entry.metadata().ok().filter(fs::Metadata::is_file) else {
            continue;
        };
        if !mods::is_mod(&name) {
            continue;
        }
        if mods::is_enabled(&name) {
            active.push(Jar::of(&name, &metadata));
        } else {
            disabled.push(name);
        }
    }
    active.sort_by(|a, b| a.file.cmp(&b.file));
    disabled.sort();
    (active, disabled)
}

/// Writes down what is about to load. Call it when nothing else will change the instance
/// before Minecraft starts.
pub(crate) fn session_started(store: &InstanceStore, name: &str) -> Result<(), String> {
    let place = Place::new(store, name)?;
    fs::create_dir_all(&place.folder).map_err(|e| e.to_string())?;
    // Nobody saw how the last one ended: the launcher was closed.
    if let Some(unseen) = place.read(STARTED)
        && crate::crash_analysis::closed_by_itself(&place.instance)
    {
        // Its settings files may have changed since.
        place.write(GOOD, &unseen)?;
        place.forget(GOOD_FILES);
    }
    let folder = place.mods()?;
    let (mods, disabled) = mods_in(&folder);
    let pack = fs::metadata(place.instance.join(INVENTORY)).ok();
    let pack = pack.map(|metadata| Jar::of(INVENTORY, &metadata));
    let files = mods.iter().map(|jar| (jar, folder.join(&jar.file)));
    let files = files.chain(
        pack.iter()
            .map(|list| (list, place.instance.join(INVENTORY))),
    );
    for (jar, path) in files {
        let kept = place.kept(jar)?;
        if kept.exists() {
            continue;
        }
        // A disk without hard links (FAT32) only loses the way back.
        let linked = fs::create_dir_all(kept.parent().unwrap_or(&kept))
            .and_then(|()| fs::hard_link(path, &kept));
        if let Err(error) = linked {
            log::info!("Mods cannot be kept for going back: {error}");
            break;
        }
    }
    let instance = store.load(name).map_err(|e| e.to_string())?.instance;
    place.write(
        STARTED,
        &Session {
            schema: SCHEMA,
            started: now(),
            closed: 0,
            instance,
            mods,
            disabled,
            pack,
            files: false,
        },
    )?;
    place.prune();
    Ok(())
}

/// The session that started last has ended.
pub(crate) fn session_ended(store: &InstanceStore, name: &str, well: bool) -> Result<(), String> {
    let place = Place::new(store, name)?;
    if let Some(mut session) = place.read(STARTED).filter(|_| well) {
        session.closed = now();
        place.replace(GOOD_FILES, &zip_files(&settings_files(&place.instance))?)?;
        session.files = true;
        place.write(GOOD, &session)?;
    }
    place.forget(STARTED);
    place.prune();
    Ok(())
}

/// Bytes of the private folder that take no space: they are other names of files that the
/// instance has.
pub(crate) fn shared_bytes(instance: &Path) -> u64 {
    let Ok(jars) = safe_relative(instance, &format!("{FOLDER}/jars")).map(fs::read_dir) else {
        return 0;
    };
    let mods = instance.join("mods");
    let changes = fs::read_dir(instance.join(crate::mods::CHANGES));
    let changes = changes.into_iter().flatten().flatten();
    let mut places: Vec<_> = changes.map(|entry| entry.path().join("files")).collect();
    places.push(mods);
    places.push(instance.to_path_buf());
    let kept = jars.into_iter().flatten().flatten();
    let kept = kept.filter_map(|entry| fs::read_dir(entry.path()).ok());
    let mut total = 0;
    for file in kept.flatten().flatten() {
        let (Ok(name), Ok(metadata)) = (file.file_name().into_string(), file.metadata()) else {
            continue;
        };
        let jar = Jar::of(&name, &metadata);
        let same = |path: PathBuf| fs::metadata(path).is_ok_and(|other| jar.is(&other));
        let disabled = format!("{name}.disabled");
        if places
            .iter()
            .any(|place| same(place.join(&name)) || same(place.join(&disabled)))
        {
            total += metadata.len();
        }
    }
    total
}

/// A session that ended well with what the instance has now, for tests of other crates.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn remember(store: &InstanceStore, name: &str) -> Result<(), String> {
    session_started(store, name)?;
    session_ended(store, name, true)
}

/// The small text files of the settings folders, by path from the instance.
fn settings_files(instance: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut total = 0;
    let mut pending: Vec<_> = SETTINGS.iter().map(|name| (*name).to_owned()).collect();
    while let Some(relative) = pending.pop() {
        let Ok(entries) = safe_relative(instance, &relative).map(fs::read_dir) else {
            continue;
        };
        for entry in entries.into_iter().flatten().flatten() {
            let (Ok(name), Ok(metadata)) = (entry.file_name().into_string(), entry.metadata())
            else {
                continue;
            };
            let path = format!("{relative}/{name}");
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file()
                && metadata.len() <= FILE_LIMIT
                && let Ok(bytes) = fs::read(entry.path())
                && std::str::from_utf8(&bytes).is_ok()
            {
                total += bytes.len();
                if total > FILES_LIMIT || files.len() >= MAX_FILES {
                    log::info!("Too many settings files: only the first ones are kept");
                    return files;
                }
                files.insert(path, bytes);
            }
        }
    }
    files
}
fn zip_files(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (path, bytes) in files {
        zip.start_file(path.as_str(), zip::write::SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        zip.write_all(bytes).map_err(|e| e.to_string())?;
    }
    let packed = zip.finish().map_err(|e| e.to_string())?;
    Ok(packed.into_inner())
}
fn read_zip(path: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    for index in 0..zip.len().min(MAX_FILES) {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let mut bytes = vec![];
        entry
            .take(FILES_LIMIT as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        files.insert(name, bytes);
    }
    Ok(files)
}
