//! Downloads that wrap what the game reads, opened as they are added: a pack
//! inside a folder, a ZIP with several packs, or a ZIP with mods. Everything is
//! written to a scratch folder and then added like any other file.
use super::{JAR_LIMIT, JarArchive, archive};
use crate::{content::ContentKind, storage::validate_portable_name};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

/// Folders between the ZIP and the pack.
const MAX_DEPTH: usize = 3;
/// ZIPs inside ZIPs below the one that was added (`a.zip` › `b.zip` › `c.zip` › pack).
const MAX_NESTING: usize = 3;
/// Inner ZIPs opened in all, so that many tiny ones cannot keep it busy.
const MAX_OPENED: usize = 1024;
const MAX_FILES: usize = 256;
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const TOO_MANY: &str = "El ZIP contiene demasiados archivos";
const TOO_LARGE: &str = "El ZIP ocupa demasiado al extraerlo";

/// What to add instead of `source`, or `None` to add it as it is.
pub(super) fn expand(
    kind: ContentKind,
    source: &Path,
    scratch: &Path,
) -> Result<Option<Vec<PathBuf>>, String> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    // Links and folders are left for the normal checks to refuse.
    if !has_suffix(name, ".zip") || !fs::symlink_metadata(source).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    let mut output = Output {
        scratch,
        files: Vec::new(),
        bytes: 0,
        opened: 0,
    };
    match output.unpack(kind, source, name, 0)? {
        Content::Wrapped => Ok(Some(output.files)),
        // Only ZIPs inside: added as it is, the game would never read it.
        Content::Nothing if output.opened > 0 => {
            Err("Ningún ZIP de dentro es un pack para esta lista".into())
        }
        Content::Ready | Content::Nothing => Ok(None),
    }
}

enum Content {
    /// The game reads this ZIP.
    Ready,
    /// What it holds is now in `Output::files`.
    Wrapped,
    Nothing,
}
struct Entry {
    index: usize,
    /// With `/`, without `..` or a root.
    path: String,
}
struct Output<'a> {
    scratch: &'a Path,
    files: Vec<PathBuf>,
    bytes: u64,
    opened: usize,
}
impl Output<'_> {
    fn unpack(
        &mut self,
        kind: ContentKind,
        source: &Path,
        name: &str,
        level: usize,
    ) -> Result<Content, String> {
        let mut zip = archive(source)?;
        let entries = entries(&mut zip)?;
        let before = self.files.len();
        if kind == ContentKind::Mod {
            return self.mods(&mut zip, &entries);
        }
        if is_pack(kind, &entries, "") {
            return Ok(Content::Ready);
        }
        let folders = pack_folders(kind, &entries);
        let inner: Vec<_> = entries
            .iter()
            .filter(|entry| {
                has_suffix(&entry.path, ".zip")
                    && !folders.iter().any(|folder| inside(&entry.path, folder))
            })
            .collect();
        for folder in &folders {
            // A lone pack keeps the name of its download.
            let file = if folders.len() == 1 && inner.is_empty() {
                name.to_owned()
            } else {
                format!("{}.zip", file_name(folder))
            };
            self.repack(&mut zip, &entries, folder, &file)?;
        }
        if level < MAX_NESTING {
            for entry in inner {
                self.opened += 1;
                if self.opened > MAX_OPENED {
                    return Err(TOO_MANY.into());
                }
                let path = self.extract(&mut zip, entry)?;
                // Not every ZIP inside has to be a pack of this kind. One that
                // wraps packs already gave them; the limits stop everything.
                match self.unpack(kind, &path, file_name(&entry.path), level + 1) {
                    Ok(Content::Ready) => self.push(path)?,
                    Err(error) if is_limit(&error) => return Err(error),
                    _ => fs::remove_file(path).map_err(|e| e.to_string())?,
                }
            }
        }
        Ok(if self.files.len() > before {
            Content::Wrapped
        } else {
            Content::Nothing
        })
    }
    fn mods(&mut self, zip: &mut JarArchive, entries: &[Entry]) -> Result<Content, String> {
        let modpack = |entry: &Entry| {
            matches!(
                file_name(&entry.path),
                "modrinth.index.json" | "manifest.json" | "mmc-pack.json" | "instance.cfg"
            ) && depth(&entry.path) <= 1
        };
        if entries.iter().any(modpack) {
            return Err("Es un modpack: añádelo desde Importar".into());
        }
        for entry in entries {
            // A mod renamed to .zip keeps its libraries inside META-INF.
            if has_suffix(&entry.path, ".jar")
                && depth(&entry.path) <= MAX_DEPTH
                && !entry.path.starts_with("META-INF/")
            {
                let path = self.extract(zip, entry)?;
                self.push(path)?;
            }
        }
        if self.files.is_empty() {
            return Err("El ZIP no contiene mods".into());
        }
        Ok(Content::Wrapped)
    }
    fn push(&mut self, path: PathBuf) -> Result<(), String> {
        if self.files.len() >= MAX_FILES {
            return Err(TOO_MANY.into());
        }
        self.files.push(path);
        Ok(())
    }
    /// A new path named `name`, alone in its folder so that names never clash.
    fn target(&self, name: &str) -> Result<PathBuf, String> {
        validate_portable_name(name)?;
        let folder = tempfile::tempdir_in(self.scratch).map_err(|e| e.to_string())?;
        Ok(folder.keep().join(name))
    }
    fn count(&mut self, bytes: u64) -> Result<(), String> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        Ok(())
    }
    /// The size comes from what is read, never from what the ZIP declares.
    fn extract(&mut self, zip: &mut JarArchive, entry: &Entry) -> Result<PathBuf, String> {
        let path = self.target(file_name(&entry.path))?;
        let mut input = zip
            .by_index(entry.index)
            .map_err(|e| e.to_string())?
            .take(JAR_LIMIT + 1);
        let mut output = File::create(&path).map_err(|e| e.to_string())?;
        let size = std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
        if size > JAR_LIMIT {
            return Err(format!("{} supera 512 MiB", file_name(&entry.path)));
        }
        self.count(size)?;
        Ok(path)
    }
    /// `folder` as a ZIP of its own. Its files are copied without decompressing.
    fn repack(
        &mut self,
        zip: &mut JarArchive,
        entries: &[Entry],
        folder: &str,
        name: &str,
    ) -> Result<(), String> {
        let path = self.target(name)?;
        let mut writer = zip::ZipWriter::new(File::create(&path).map_err(|e| e.to_string())?);
        for entry in entries.iter().filter(|entry| inside(&entry.path, folder)) {
            let file = zip.by_index_raw(entry.index).map_err(|e| e.to_string())?;
            self.count(file.compressed_size())?;
            writer
                .raw_copy_file_rename(file, &entry.path[folder.len() + 1..])
                .map_err(|e| e.to_string())?;
        }
        writer.finish().map_err(|e| e.to_string())?;
        self.push(path)
    }
}

/// Files only, without the ones macOS adds.
fn entries(zip: &mut JarArchive) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for index in 0..zip.len() {
        let file = zip.by_index_raw(index).map_err(|e| e.to_string())?;
        if file.is_dir() {
            continue;
        }
        let Some(path) = file.enclosed_name() else {
            continue;
        };
        let path = path.to_string_lossy().replace('\\', "/");
        if !path.starts_with("__MACOSX/") && !file_name(&path).starts_with("._") {
            entries.push(Entry { index, path });
        }
    }
    Ok(entries)
}
/// Whether `folder` (empty: the root) is a pack of this kind.
fn is_pack(kind: ContentKind, entries: &[Entry], folder: &str) -> bool {
    let has = |name: &str| {
        let path = if folder.is_empty() {
            name.to_owned()
        } else {
            format!("{folder}/{name}")
        };
        entries
            .iter()
            .any(|entry| entry.path == path || inside(&entry.path, &path))
    };
    match kind {
        ContentKind::Mod => false,
        ContentKind::Shader => has("shaders"),
        // Downloads may bring both kinds: each list takes its own.
        ContentKind::ResourcePack => has("pack.mcmeta") && (has("assets") || !has("data")),
        ContentKind::DataPack => has("pack.mcmeta") && (has("data") || !has("assets")),
    }
}
/// Outermost folders that are packs.
fn pack_folders(kind: ContentKind, entries: &[Entry]) -> Vec<String> {
    let mut folders = BTreeSet::new();
    for entry in entries {
        let parts: Vec<_> = entry.path.split('/').collect();
        let end = match kind {
            ContentKind::Shader => parts[..parts.len() - 1]
                .iter()
                .position(|p| *p == "shaders"),
            _ => (parts.last() == Some(&"pack.mcmeta")).then_some(parts.len() - 1),
        };
        if let Some(end) = end.filter(|end| (1..=MAX_DEPTH).contains(end)) {
            folders.insert(parts[..end].join("/"));
        }
    }
    let all: Vec<_> = folders
        .into_iter()
        .filter(|folder| is_pack(kind, entries, folder))
        .collect();
    all.iter()
        .filter(|folder| !all.iter().any(|other| inside(folder, other)))
        .cloned()
        .collect()
}
/// Errors that stop the whole ZIP, not just the inner one that hit them.
fn is_limit(error: &str) -> bool {
    error == TOO_MANY || error == TOO_LARGE || error.ends_with("supera 512 MiB")
}
fn inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}
fn depth(path: &str) -> usize {
    path.matches('/').count()
}
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
fn has_suffix(name: &str, suffix: &str) -> bool {
    name.to_ascii_lowercase().ends_with(suffix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    const META: &[u8] = br#"{"pack":{"pack_format":34,"description":""}}"#;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }
    /// Name and sorted entries of each file that would be added.
    type Found = Vec<(String, Vec<String>)>;
    fn run(kind: ContentKind, name: &str, bytes: &[u8]) -> Result<Option<Found>, String> {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join(name);
        fs::write(&source, bytes).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let files = expand(kind, &source, scratch.path())?;
        Ok(files.map(|files| {
            let mut found: Vec<_> = files
                .iter()
                .map(|path| {
                    let mut zip = archive(path).unwrap();
                    let mut names: Vec<_> = entries(&mut zip)
                        .unwrap()
                        .into_iter()
                        .map(|entry| entry.path)
                        .collect();
                    names.sort();
                    (path.file_name().unwrap().to_str().unwrap().into(), names)
                })
                .collect();
            found.sort();
            found
        }))
    }
    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_pack_inside_a_folder_keeps_the_name_of_its_download() {
        let bytes = zip_of(&[
            ("Faithful/pack.mcmeta", META),
            ("Faithful/assets/a/pack.mcmeta", b"not another pack"),
            ("Faithful/assets/minecraft/x.png", b"image"),
            ("__MACOSX/Faithful/._pack.mcmeta", b""),
            ("readme.txt", b"hello"),
        ]);
        let found = run(ContentKind::ResourcePack, "Faithful 1.21.zip", &bytes)
            .unwrap()
            .unwrap();
        let files = strings(&[
            "assets/a/pack.mcmeta",
            "assets/minecraft/x.png",
            "pack.mcmeta",
        ]);
        assert_eq!(found, [("Faithful 1.21.zip".to_owned(), files)]);
        let shader = zip_of(&[("BSL_v8/shaders/a.fsh", b""), ("BSL_v8/license.txt", b"")]);
        let found = run(ContentKind::Shader, "BSL.zip", &shader)
            .unwrap()
            .unwrap();
        assert_eq!(found[0].1, ["license.txt", "shaders/a.fsh"]);
    }

    #[test]
    fn repacked_files_keep_their_contents() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("p.zip");
        fs::write(&source, zip_of(&[("P/pack.mcmeta", META)])).unwrap();
        let files = expand(ContentKind::ResourcePack, &source, root.path())
            .unwrap()
            .unwrap();
        let mut text = Vec::new();
        archive(&files[0])
            .unwrap()
            .by_name("pack.mcmeta")
            .unwrap()
            .read_to_end(&mut text)
            .unwrap();
        assert_eq!(text, META);
    }

    /// Vanilla Tweaks downloads: "UNZIP_ME" with one ZIP per pack.
    #[test]
    fn a_zip_of_packs_gives_each_pack_of_its_kind() {
        let data = zip_of(&[("pack.mcmeta", META), ("data/a.json", b"{}")]);
        let assets = zip_of(&[("pack.mcmeta", META), ("assets/a.png", b"")]);
        let wrapped = zip_of(&[("W/pack.mcmeta", META), ("W/data/a.json", b"{}")]);
        let bytes = zip_of(&[
            ("graves.zip", &data),
            ("extra/look.zip", &assets),
            ("wrapped.zip", &wrapped),
            ("other.zip", &zip_of(&[("a.txt", b"")])),
            ("broken.zip", b"not a zip"),
        ]);
        let names = |kind| -> Vec<String> {
            let found = run(kind, "UNZIP_ME.zip", &bytes).unwrap().unwrap();
            found.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(ContentKind::DataPack), ["graves.zip", "wrapped.zip"]);
        assert_eq!(names(ContentKind::ResourcePack), ["look.zip"]);
        // Several folders: each one is a pack.
        let folders = zip_of(&[("A/pack.mcmeta", META), ("packs/B/pack.mcmeta", META)]);
        let found = run(ContentKind::ResourcePack, "both.zip", &folders)
            .unwrap()
            .unwrap();
        assert_eq!((&*found[0].0, &*found[1].0), ("A.zip", "B.zip"));
        // Shaders: none of the ZIPs inside is one.
        let error = run(ContentKind::Shader, "UNZIP_ME.zip", &bytes).unwrap_err();
        assert!(error.contains("Ningún ZIP"), "{error}");
    }

    /// `a.zip` › `b.zip` › `c.zip`, the last one a pack (or a folder with one).
    #[test]
    fn zips_inside_zips_give_the_pack_at_the_bottom() {
        let pack = zip_of(&[("pack.mcmeta", META), ("assets/a.png", b"")]);
        let in_folder = zip_of(&[("F/pack.mcmeta", META), ("F/assets/a.png", b"")]);
        for (inner, name) in [(&pack, "c.zip"), (&in_folder, "folder.zip")] {
            let b = zip_of(&[(name, inner)]);
            let a = zip_of(&[("b.zip", &b)]);
            let found = run(ContentKind::ResourcePack, "a.zip", &a)
                .unwrap()
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].0, name);
            assert_eq!(found[0].1, ["assets/a.png", "pack.mcmeta"]);
        }
        // One level more than MAX_NESTING: refused, never added as it is.
        let mut deep = pack.clone();
        for level in 0..=MAX_NESTING {
            deep = zip_of(&[(&*format!("{level}.zip"), &deep)]);
        }
        let error = run(ContentKind::ResourcePack, "deep.zip", &deep).unwrap_err();
        assert!(error.contains("Ningún ZIP"), "{error}");
        // Only ZIPs that are not packs.
        let none = zip_of(&[("x.zip", &zip_of(&[("a.txt", b"")]))]);
        assert!(run(ContentKind::ResourcePack, "none.zip", &none).is_err());
    }

    #[test]
    fn what_the_game_already_reads_or_is_not_a_pack_stays_as_it_is() {
        for (kind, name, bytes) in [
            (
                ContentKind::ResourcePack,
                "ok.zip",
                zip_of(&[("pack.mcmeta", META), ("more/pack.mcmeta", META)]),
            ),
            (
                ContentKind::ResourcePack,
                "no.zip",
                zip_of(&[("a.txt", b"")]),
            ),
            (ContentKind::Shader, "ok.zip", zip_of(&[("shaders/a", b"")])),
            (ContentKind::ResourcePack, "a.zip.disabled", b"x".to_vec()),
            (ContentKind::Mod, "mod.jar", b"x".to_vec()),
        ] {
            assert_eq!(run(kind, name, &bytes).unwrap(), None, "{name}");
        }
    }

    #[test]
    fn a_zip_of_mods_gives_its_jars_but_never_opens_a_modpack() {
        let jar = zip_of(&[("fabric.mod.json", b"{}")]);
        let mods = zip_of(&[("mods/a.jar", &jar), ("b.jar", &jar), ("notes.txt", b"")]);
        let found = run(ContentKind::Mod, "mods.zip", &mods).unwrap().unwrap();
        assert_eq!((&*found[0].0, &*found[1].0), ("a.jar", "b.jar"));
        let pack = zip_of(&[
            ("modrinth.index.json", b"{}"),
            ("overrides/mods/a.jar", &jar),
        ]);
        assert!(
            run(ContentKind::Mod, "pack.zip", &pack)
                .unwrap_err()
                .contains("modpack")
        );
        let renamed = zip_of(&[("fabric.mod.json", b"{}"), ("META-INF/jars/lib.jar", &jar)]);
        assert!(run(ContentKind::Mod, "mod.zip", &renamed).is_err());
    }
}
