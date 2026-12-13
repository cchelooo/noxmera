//! Litematica schematic library: the instance's `schematics` folder only.
//! Bounded listing, no links followed, staged copies and recoverable deletion.
use crate::{
    InstanceStore,
    storage::{safe_relative, validate_name, validate_portable_name},
};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Litematica's default library inside the game directory.
pub const FOLDER: &str = "schematics";
const MAX_ENTRIES: usize = 10_000;
const MAX_DEPTH: usize = 16;
const MAX_FOLDERS: usize = 4096;
const MAX_ADD: usize = 256;
const MAX_FILE: u64 = 512 * 1024 * 1024;
const CONFIG_LIMIT: u64 = 4 * 1024 * 1024;

/// What [`SchematicStore::add`] did with the selected files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    /// Final names.
    pub added: Vec<String>,
    /// Files left out, with the reason.
    pub refused: Vec<(String, String)>,
}

/// Formats Litematica can load; anything else is listed but never imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Litematic,
    Sponge,
    Schematica,
    Structure,
    Other,
}
impl Kind {
    pub fn of_file(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        match lower.rsplit_once('.').map(|(_, extension)| extension) {
            Some("litematic") => Self::Litematic,
            Some("schem") => Self::Sponge,
            Some("schematic") => Self::Schematica,
            Some("nbt") => Self::Structure,
            _ => Self::Other,
        }
    }
    pub fn is_schematic(self) -> bool {
        !matches!(self, Self::Folder | Self::Other)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Litematic => "Litematic",
            Self::Sponge => "Sponge schematic",
            Self::Schematica => "Schematica",
            Self::Structure => "Structure",
            Self::Other => "Other file",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    /// Seconds since the Unix epoch; 0 when unknown.
    pub modified: u64,
}

#[derive(Clone)]
pub struct SchematicStore {
    instances: InstanceStore,
    name: String,
}

impl SchematicStore {
    pub fn new(instances: InstanceStore, name: String) -> Self {
        Self { instances, name }
    }
    fn instance(&self) -> Result<PathBuf, String> {
        self.instances.directory(&self.name).map_err(err)
    }
    fn root(&self) -> Result<PathBuf, String> {
        safe_relative(&self.instance()?, FOLDER)
    }
    /// `relative` is `""` for the library root, otherwise `/`-separated names.
    fn folder(&self, relative: &str) -> Result<PathBuf, String> {
        let root = self.root()?;
        if relative.is_empty() {
            return Ok(root);
        }
        if relative.split('/').count() > MAX_DEPTH {
            return Err("Schematic folders are nested too deeply".into());
        }
        safe_relative(&root, relative)
    }
    /// An existing folder, creating only the library root on demand.
    fn existing(&self, relative: &str) -> Result<PathBuf, String> {
        let path = self.folder(relative)?;
        if relative.is_empty() {
            fs::create_dir_all(&path).map_err(err)?;
        }
        directory(&path)?;
        Ok(path)
    }
    /// Folder path, which may not exist.
    pub fn location(&self, relative: &str) -> Option<PathBuf> {
        self.folder(relative).ok()
    }
    /// Folder path for the system file manager (creates the root if missing).
    pub fn path(&self, relative: &str) -> Result<PathBuf, String> {
        self.existing(relative)
    }

    /// Folders first, then files; hidden names and links are skipped.
    pub fn list(&self, relative: &str) -> Result<Vec<Entry>, String> {
        let path = self.folder(relative)?;
        if !path.exists() {
            if relative.is_empty() {
                return Ok(vec![]);
            }
            return Err("This folder no longer exists".into());
        }
        directory(&path)?;
        let mut entries = Vec::new();
        for item in fs::read_dir(&path).map_err(err)? {
            let item = item.map_err(err)?;
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') || validate_name(&name).is_err() {
                continue;
            }
            let metadata = fs::symlink_metadata(item.path()).map_err(err)?;
            if metadata.file_type().is_symlink() {
                continue;
            }
            let kind = if metadata.is_dir() {
                Kind::Folder
            } else if metadata.is_file() {
                Kind::of_file(&name)
            } else {
                continue;
            };
            entries.push(Entry {
                name,
                kind,
                size: if metadata.is_file() {
                    metadata.len()
                } else {
                    0
                },
                modified: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |time| time.as_secs()),
            });
            if entries.len() > MAX_ENTRIES {
                return Err("This folder has too many files to list".into());
            }
        }
        entries.sort_by_cached_key(|entry| (entry.kind != Kind::Folder, entry.name.to_lowercase()));
        Ok(entries)
    }

    /// Every folder (root first as `""`), for choosing a move destination.
    pub fn folders(&self) -> Result<Vec<String>, String> {
        let root = self.root()?;
        let mut result = vec![String::new()];
        if !root.exists() {
            return Ok(result);
        }
        directory(&root)?;
        let mut pending = vec![(root, String::new(), 0)];
        while let Some((path, relative, depth)) = pending.pop() {
            if depth >= MAX_DEPTH {
                continue;
            }
            for item in fs::read_dir(&path).map_err(err)? {
                let item = item.map_err(err)?;
                let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let metadata = fs::symlink_metadata(item.path()).map_err(err)?;
                if name.starts_with('.')
                    || validate_name(&name).is_err()
                    || metadata.file_type().is_symlink()
                    || !metadata.is_dir()
                {
                    continue;
                }
                let child = join(&relative, &name);
                result.push(child.clone());
                if result.len() > MAX_FOLDERS {
                    return Err("Too many schematic folders".into());
                }
                pending.push((item.path(), child, depth + 1));
            }
        }
        result[1..].sort_by_cached_key(|path| path.to_lowercase());
        Ok(result)
    }

    pub fn create_folder(&self, parent: &str, name: &str) -> Result<String, String> {
        let name = name.trim();
        validate_portable_name(name)?;
        let _lock = self.instances.lock_mutations().map_err(err)?;
        if !parent.is_empty() && parent.split('/').count() >= MAX_DEPTH {
            return Err("Schematic folders are nested too deeply".into());
        }
        let target = safe_relative(&self.existing(parent)?, name)?;
        if target.exists() {
            return Err("A file or folder with that name already exists".into());
        }
        fs::create_dir(&target).map_err(err)?;
        Ok(name.to_owned())
    }

    /// Copies schematic files (never moves the originals). Name clashes get a
    /// numbered name; each copy is staged and published without overwriting.
    pub fn add(&self, folder: &str, sources: &[PathBuf]) -> Result<Added, String> {
        if sources.len() > MAX_ADD {
            return Err("Add at most 256 files at a time".into());
        }
        let mut result = Added::default();
        if sources.is_empty() {
            return Ok(result);
        }
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let target = self.existing(folder)?;
        for source in sources {
            match check_source(source).and_then(|()| copy_file(source, &target)) {
                Ok(name) => result.added.push(name),
                Err(error) => {
                    let name = source.file_name().unwrap_or_default().to_string_lossy();
                    result.refused.push((name.into_owned(), error));
                }
            }
        }
        Ok(result)
    }

    /// Absolute path of an entry, for the system clipboard.
    pub fn entry_path(&self, folder: &str, name: &str) -> Result<PathBuf, String> {
        validate_name(name)?;
        entry(&self.existing(folder)?, name)
    }

    /// Whether a clipboard path can be pasted: a schematic file or a folder.
    pub fn pasteable(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|metadata| {
            !metadata.file_type().is_symlink()
                && (metadata.is_dir()
                    || (metadata.is_file()
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| Kind::of_file(name).is_schematic())))
        })
    }

    /// Pastes clipboard items (from this library or the system file manager):
    /// schematic files are copied, folders recursively with only their
    /// schematics and subfolders; each folder is staged, then published under
    /// a free name. A folder cannot be pasted inside itself.
    pub fn paste(&self, folder: &str, sources: &[PathBuf]) -> Result<Vec<String>, String> {
        let sources: Vec<_> = sources.iter().filter(|s| Self::pasteable(s)).collect();
        if sources.is_empty() {
            return Err("Nothing to paste: copy schematic files or folders first".into());
        }
        if sources.len() > MAX_ADD {
            return Err("Paste at most 256 items at a time".into());
        }
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let target = self.existing(folder)?;
        let canonical_target = fs::canonicalize(&target).map_err(err)?;
        let mut pasted = Vec::new();
        for source in sources {
            if source.is_file() {
                pasted.push(copy_file(source, &target)?);
                continue;
            }
            let canonical = fs::canonicalize(source).map_err(err)?;
            if canonical_target.starts_with(&canonical) {
                return Err("A folder cannot be pasted inside itself".into());
            }
            let original = source
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Invalid folder name")?;
            let name = free_name(&target, original, false)?;
            let staged = tempfile::Builder::new()
                .prefix(".noxmera-schematic-")
                .tempdir_in(&target)
                .map_err(err)?;
            let mut budget = (0usize, 0u64);
            copy_tree(source, staged.path(), 0, &mut budget)?;
            let published = safe_relative(&target, &name)?;
            fs::rename(staged.keep(), &published).map_err(err)?;
            pasted.push(name);
        }
        Ok(pasted)
    }

    /// Copies selected schematic files to a folder outside the library,
    /// never overwriting files there. Returns the names written.
    pub fn export(
        &self,
        folder: &str,
        names: &[String],
        destination: &Path,
    ) -> Result<Vec<String>, String> {
        let metadata = fs::symlink_metadata(destination).map_err(err)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("Choose an existing folder to export to".into());
        }
        let parent = self.existing(folder)?;
        let mut exported = Vec::new();
        for name in names {
            validate_name(name)?;
            let source = entry(&parent, name)?;
            if !source.is_file() || !Kind::of_file(name).is_schematic() {
                continue;
            }
            exported.push(copy_file(&source, destination)?);
        }
        if exported.is_empty() {
            return Err("Select schematic files to export".into());
        }
        Ok(exported)
    }

    /// A file renamed without an extension keeps its original one.
    pub fn rename(&self, folder: &str, from: &str, to: &str) -> Result<String, String> {
        let to = to.trim();
        validate_name(from)?;
        validate_portable_name(to)?;
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let parent = self.existing(folder)?;
        let source = entry(&parent, from)?;
        let mut name = to.to_owned();
        if source.is_file()
            && Path::new(to).extension().is_none()
            && let Some(extension) = Path::new(from).extension().and_then(|e| e.to_str())
        {
            name = format!("{to}.{extension}");
            validate_portable_name(&name)?;
        }
        if name == from {
            return Ok(name);
        }
        let target = safe_relative(&parent, &name)?;
        // Case-only renames are valid on case-insensitive file systems.
        if target.exists() && name.to_lowercase() != from.to_lowercase() {
            return Err("A file or folder with that name already exists".into());
        }
        fs::rename(&source, &target).map_err(err)?;
        Ok(name)
    }

    /// All-or-nothing: every clash is checked first and moved items return
    /// to their folder if a later move fails.
    pub fn move_entries(&self, from: &str, names: &[String], to: &str) -> Result<(), String> {
        if names.is_empty() {
            return Ok(());
        }
        if from == to {
            return Err("The items are already in that folder".into());
        }
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let source_folder = self.existing(from)?;
        let target_folder = self.existing(to)?;
        let mut moves = Vec::new();
        for name in names {
            validate_name(name)?;
            let source = entry(&source_folder, name)?;
            let moved = join(from, name);
            if source.is_dir() && (to == moved || to.starts_with(&format!("{moved}/"))) {
                return Err(format!("A folder cannot be moved into itself: {name}"));
            }
            let target = safe_relative(&target_folder, name)?;
            if target.exists() {
                return Err(format!("{name} already exists in the destination"));
            }
            moves.push((source, target));
        }
        let mut done: Vec<&(PathBuf, PathBuf)> = Vec::new();
        for pair in &moves {
            if let Err(error) = fs::rename(&pair.0, &pair.1) {
                for (source, target) in done.iter().rev() {
                    if let Err(rollback) = fs::rename(target, source) {
                        return Err(format!(
                            "Could not restore {}: {rollback}",
                            target.display()
                        ));
                    }
                }
                return Err(error.to_string());
            }
            done.push(pair);
        }
        Ok(())
    }

    /// Recoverable deletion: to the system Recycle Bin, like everything else.
    pub fn remove(&self, folder: &str, names: &[String]) -> Result<(), String> {
        if names.is_empty() {
            return Ok(());
        }
        let _lock = self.instances.lock_mutations().map_err(err)?;
        let parent = self.existing(folder)?;
        let sources = names
            .iter()
            .map(|name| {
                validate_name(name)?;
                entry(&parent, name)
            })
            .collect::<Result<Vec<_>, _>>()?;
        crate::trash::move_to_trash(&sources)
    }

    /// Enabled Litematica JAR, confirmed by its metadata id (renamed JARs that
    /// drop "litematica" from the file name are not detected).
    pub fn litematica_installed(&self) -> Result<bool, String> {
        let installed = crate::mod_settings::InstalledMods::scan_where(
            &self.instance()?,
            &["litematica"],
            |name| name.to_ascii_lowercase().contains("litematica"),
        )?;
        Ok(installed
            .get("litematica")
            .is_ok_and(|found| found.is_some()))
    }

    /// Litematica's own custom folder, when enabled; the explorer then warns
    /// that the game reads schematics elsewhere.
    pub fn custom_directory(&self) -> Result<Option<String>, String> {
        let path = safe_relative(&self.instance()?, "config/litematica.json")?;
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            return Ok(None);
        };
        if !metadata.is_file() || metadata.len() > CONFIG_LIMIT {
            return Ok(None);
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&fs::read(&path).map_err(err)?)
        else {
            return Ok(None);
        };
        let generic = value.get("Generic").unwrap_or(&value);
        let enabled = generic
            .get("customSchematicBaseDirectoryEnabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        Ok(generic
            .get("customSchematicBaseDirectory")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|path| enabled && !path.is_empty())
            .map(str::to_owned))
    }
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}
fn directory(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(err)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("Not a schematic folder".into());
    }
    Ok(())
}
/// An existing regular file or folder directly inside `parent`, never a link.
fn entry(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let path = safe_relative(parent, name)?;
    let metadata = fs::symlink_metadata(&path).map_err(|_| format!("{name} no longer exists"))?;
    if metadata.file_type().is_symlink() || !(metadata.is_file() || metadata.is_dir()) {
        return Err(format!("{name} cannot be changed here"));
    }
    Ok(path)
}
fn check_source(source: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source).map_err(err)?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Invalid file name")?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!("{name} is not a regular file"));
    }
    if !Kind::of_file(name).is_schematic() {
        return Err(format!(
            "{name} is not a schematic (.litematic, .schem, .schematic or .nbt)"
        ));
    }
    if metadata.len() > MAX_FILE {
        return Err(format!("{name} is larger than 512 MiB"));
    }
    Ok(())
}
/// Staged single-file copy into `target` under a free name; never overwrites.
fn copy_file(source: &Path, target: &Path) -> Result<String, String> {
    let original = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Invalid file name")?;
    let name = free_name(target, original, true)?;
    let mut staged = tempfile::Builder::new()
        .prefix(".noxmera-schematic-")
        .tempfile_in(target)
        .map_err(err)?;
    let mut input = fs::File::open(source).map_err(err)?.take(MAX_FILE + 1);
    let copied = std::io::copy(&mut input, &mut staged).map_err(err)?;
    if copied > MAX_FILE {
        return Err(format!("{original} is larger than 512 MiB"));
    }
    staged
        .persist_noclobber(safe_relative(target, &name)?)
        .map_err(|error| error.error.to_string())?;
    Ok(name)
}
/// Folder copy keeping only schematics and subfolders; links/hidden skipped.
/// Budget: entries copied and bytes, bounded like the rest of the library.
fn copy_tree(
    source: &Path,
    target: &Path,
    depth: usize,
    budget: &mut (usize, u64),
) -> Result<(), String> {
    if depth >= MAX_DEPTH {
        return Err("Schematic folders are nested too deeply".into());
    }
    for item in fs::read_dir(source).map_err(err)? {
        let item = item.map_err(err)?;
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let metadata = fs::symlink_metadata(item.path()).map_err(err)?;
        if name.starts_with('.')
            || validate_portable_name(&name).is_err()
            || metadata.file_type().is_symlink()
        {
            continue;
        }
        if metadata.is_dir() {
            budget.0 += 1;
            let child = safe_relative(target, &name)?;
            fs::create_dir(&child).map_err(err)?;
            copy_tree(&item.path(), &child, depth + 1, budget)?;
        } else if metadata.is_file() && Kind::of_file(&name).is_schematic() {
            budget.0 += 1;
            budget.1 = budget.1.saturating_add(metadata.len());
            if metadata.len() > MAX_FILE || budget.1 > 8 * 1024 * 1024 * 1024 {
                return Err("The folder is too large to paste".into());
            }
            copy_file(&item.path(), target)?;
        }
        if budget.0 > MAX_ENTRIES {
            return Err("The folder has too many items to paste".into());
        }
    }
    Ok(())
}
/// `name.ext`, then `name (2).ext`, `name (3).ext`… in the target folder.
/// Folders keep dots in their name (`keep_extension = false`).
fn free_name(folder: &Path, original: &str, keep_extension: bool) -> Result<String, String> {
    let base = if validate_portable_name(original).is_ok() {
        original.to_owned()
    } else if keep_extension {
        format!(
            "schematic.{}",
            original.rsplit_once('.').map_or("litematic", |(_, e)| e)
        )
    } else {
        "Folder".to_owned()
    };
    let (stem, extension) = match base.rsplit_once('.') {
        Some((stem, extension)) if keep_extension && !stem.is_empty() => {
            (stem.to_owned(), format!(".{extension}"))
        }
        _ => (base.clone(), String::new()),
    };
    for n in 1..=10_000 {
        let candidate = if n == 1 {
            base.clone()
        } else {
            format!(
                "{} ({n}){extension}",
                stem.chars().take(200).collect::<String>()
            )
        };
        if !safe_relative(folder, &candidate)?.exists() {
            return Ok(candidate);
        }
    }
    Err("No free file name found".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, LauncherPaths};

    fn fixture() -> (tempfile::TempDir, SchematicStore, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(temp.path()));
        instances
            .create(&Instance::new("Build".into(), "1.21.1".into()))
            .unwrap();
        let root = instances.directory("Build").unwrap();
        (temp, SchematicStore::new(instances, "Build".into()), root)
    }

    #[test]
    fn lists_folders_first_and_skips_hidden_and_links() {
        let (_temp, store, root) = fixture();
        assert!(store.list("").unwrap().is_empty(), "Missing root is empty");
        let library = root.join(FOLDER);
        fs::create_dir_all(library.join("Bases")).unwrap();
        fs::write(library.join("portal.litematic"), b"p").unwrap();
        fs::write(library.join("Arena.schem"), b"aa").unwrap();
        fs::write(library.join("notes.txt"), b"n").unwrap();
        fs::write(library.join(".hidden.litematic"), b"h").unwrap();
        let entries = store.list("").unwrap();
        let names: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            names,
            [
                ("Bases", Kind::Folder),
                ("Arena.schem", Kind::Sponge),
                ("notes.txt", Kind::Other),
                ("portal.litematic", Kind::Litematic),
            ]
        );
        assert_eq!(entries[1].size, 2);
        assert!(store.list("Missing").is_err());
        assert!(store.list("../outside").is_err());
    }

    #[test]
    fn creates_adds_renames_moves_and_trashes_inside_the_library() {
        let (temp, store, root) = fixture();
        let outside = temp.path().join("downloads");
        fs::create_dir_all(&outside).unwrap();
        let source = outside.join("castle.litematic");
        fs::write(&source, b"castle").unwrap();
        fs::write(outside.join("readme.txt"), b"x").unwrap();

        assert_eq!(store.create_folder("", "Bases").unwrap(), "Bases");
        assert!(store.create_folder("", "Bases").is_err());
        assert!(store.create_folder("", "CON").is_err());
        assert!(store.create_folder("", "a/b").is_err());
        store.create_folder("Bases", "Old").unwrap();

        assert_eq!(
            store.add("", std::slice::from_ref(&source)).unwrap().added,
            ["castle.litematic"]
        );
        assert_eq!(
            store.add("", std::slice::from_ref(&source)).unwrap().added,
            ["castle (2).litematic"],
            "Clashes get a numbered copy"
        );
        assert!(source.exists(), "Adding copies, never moves the original");
        // What cannot be added does not keep the rest out.
        let mixed = store
            .add("", &[outside.join("readme.txt"), source.clone()])
            .unwrap();
        assert_eq!(mixed.added, ["castle (3).litematic"]);
        assert_eq!(mixed.refused[0].0, "readme.txt");
        store.remove("", &mixed.added).unwrap();

        assert_eq!(
            store.rename("", "castle (2).litematic", "keep").unwrap(),
            "keep.litematic",
            "Extension kept when omitted"
        );
        assert!(
            store
                .rename("", "keep.litematic", "castle.litematic")
                .is_err()
        );
        assert_eq!(
            store
                .rename("", "keep.litematic", "Keep.litematic")
                .unwrap(),
            "Keep.litematic"
        );

        assert!(
            store
                .move_entries("", &["Bases".into()], "Bases/Old")
                .is_err()
        );
        store
            .move_entries(
                "",
                &["castle.litematic".into(), "Keep.litematic".into()],
                "Bases",
            )
            .unwrap();
        let moved: Vec<_> = store
            .list("Bases")
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(moved, ["Old", "castle.litematic", "Keep.litematic"]);
        fs::write(root.join(FOLDER).join("castle.litematic"), b"other").unwrap();
        assert!(
            store
                .move_entries(
                    "Bases",
                    &["Keep.litematic".into(), "castle.litematic".into()],
                    ""
                )
                .is_err(),
            "One clash cancels the whole move"
        );
        assert!(root.join(FOLDER).join("Bases/Keep.litematic").exists());

        assert_eq!(store.folders().unwrap(), ["", "Bases", "Bases/Old"]);
        store
            .remove("Bases", &["Old".into(), "Keep.litematic".into()])
            .unwrap();
        assert_eq!(
            store
                .list("Bases")
                .unwrap()
                .into_iter()
                .map(|e| e.name)
                .collect::<Vec<_>>(),
            ["castle.litematic"]
        );
        // Recoverable from the system Recycle Bin, not a folder in the instance.
        assert!(!root.join(".noxmera-trash").exists());
        assert!(store.remove("", &["../Build".into()]).is_err());
    }

    #[test]
    fn pastes_files_and_folders_and_exports_without_overwriting() {
        let (temp, store, root) = fixture();
        let library = root.join(FOLDER);
        fs::create_dir_all(library.join("Bases/Old")).unwrap();
        fs::write(library.join("Bases/castle.litematic"), b"c").unwrap();
        fs::write(library.join("Bases/notes.txt"), b"n").unwrap();
        fs::write(library.join("Bases/Old/tower.schem"), b"t").unwrap();
        fs::write(library.join("portal.litematic"), b"p").unwrap();
        let outside = temp.path().join("Explorer");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("farm.schematic"), b"f").unwrap();
        fs::write(outside.join("image.png"), b"i").unwrap();

        let bases = store.entry_path("", "Bases").unwrap();
        let portal = store.entry_path("", "portal.litematic").unwrap();
        assert!(store.entry_path("", "../x").is_err());
        assert!(SchematicStore::pasteable(&bases));
        assert!(SchematicStore::pasteable(&portal));
        assert!(!SchematicStore::pasteable(&outside.join("image.png")));

        // Copy/paste inside the library: numbered copies, only schematics kept.
        let pasted = store
            .paste(
                "",
                &[bases.clone(), portal.clone(), outside.join("image.png")],
            )
            .unwrap();
        assert_eq!(pasted, ["Bases (2)", "portal (2).litematic"]);
        assert!(library.join("Bases (2)/castle.litematic").is_file());
        assert!(library.join("Bases (2)/Old/tower.schem").is_file());
        assert!(!library.join("Bases (2)/notes.txt").exists());
        assert!(bases.join("notes.txt").exists(), "Sources are untouched");
        assert_eq!(
            store
                .paste("Bases/Old", std::slice::from_ref(&bases))
                .unwrap_err(),
            "A folder cannot be pasted inside itself"
        );
        assert!(store.paste("", &[outside.join("image.png")]).is_err());
        // Files copied in the system file manager.
        assert_eq!(
            store
                .paste("Bases", &[outside.join("farm.schematic")])
                .unwrap(),
            ["farm.schematic"]
        );

        let export = temp.path().join("Export");
        fs::create_dir_all(&export).unwrap();
        fs::write(export.join("castle.litematic"), b"keep").unwrap();
        let written = store
            .export("Bases", &["castle.litematic".into(), "Old".into()], &export)
            .unwrap();
        assert_eq!(
            written,
            ["castle (2).litematic"],
            "Folders skipped, no overwrite"
        );
        assert_eq!(fs::read(export.join("castle.litematic")).unwrap(), b"keep");
        assert!(store.export("Bases", &["Old".into()], &export).is_err());
        assert!(
            store
                .export("", &["portal.litematic".into()], &export.join("missing"))
                .is_err()
        );
    }

    #[test]
    fn detects_litematica_by_metadata_and_reads_its_custom_folder() {
        let (_temp, store, root) = fixture();
        assert!(!store.litematica_installed().unwrap());
        fs::create_dir_all(root.join("mods")).unwrap();
        let write = |name: &str, id: &str| {
            let file = fs::File::create(root.join("mods").join(name)).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(
                &mut zip,
                format!(r#"{{"schemaVersion":1,"id":"{id}","version":"0.19.61"}}"#).as_bytes(),
            )
            .unwrap();
            zip.finish().unwrap();
        };
        write("litematica-fake.jar", "other");
        assert!(
            !store.litematica_installed().unwrap(),
            "Name alone is not enough"
        );
        write("litematica-fabric-1.21-0.19.61.jar.disabled", "litematica");
        assert!(
            !store.litematica_installed().unwrap(),
            "Disabled JAR ignored"
        );
        write("litematica-fabric-1.21-0.19.61.jar", "litematica");
        assert!(store.litematica_installed().unwrap());

        assert_eq!(store.custom_directory().unwrap(), None);
        fs::create_dir_all(root.join("config")).unwrap();
        let config = root.join("config/litematica.json");
        fs::write(&config, r#"{"Generic":{"customSchematicBaseDirectoryEnabled":false,"customSchematicBaseDirectory":"D:\\Builds"}}"#).unwrap();
        assert_eq!(store.custom_directory().unwrap(), None);
        fs::write(&config, r#"{"Generic":{"customSchematicBaseDirectoryEnabled":true,"customSchematicBaseDirectory":"D:\\Builds"}}"#).unwrap();
        assert_eq!(
            store.custom_directory().unwrap().as_deref(),
            Some("D:\\Builds")
        );
    }

    #[test]
    #[ignore = "Read-only: requires NOXMERA_SCHEMATICS_DATA_DIR and NOXMERA_SCHEMATICS_INSTANCE"]
    fn inspect_real_instance_without_writing() {
        let data = std::env::var_os("NOXMERA_SCHEMATICS_DATA_DIR").expect("data directory");
        let name = std::env::var("NOXMERA_SCHEMATICS_INSTANCE").expect("instance name");
        let store = SchematicStore::new(
            InstanceStore::new(LauncherPaths::new(PathBuf::from(data))),
            name,
        );
        let entries = store.list("").unwrap();
        println!(
            "litematica={} custom={:?} entries={:?}",
            store.litematica_installed().unwrap(),
            store.custom_directory().unwrap(),
            entries
                .iter()
                .map(|entry| (entry.name.as_str(), entry.kind, entry.size))
                .collect::<Vec<_>>()
        );
    }
}
