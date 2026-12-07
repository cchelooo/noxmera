//! What active JARs declare, remembered between checks. The check before each
//! install reads every active mod (~1.7 s on 300-mod packs when cold); a JAR is
//! read again only when its path, size or modification time changes. Memory
//! only: nothing is written to the instance (Global, export and import never see
//! it) and a restart starts cold.
use super::{archive, ids_in, review};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};

/// Bound on remembered archives across all instances.
const LIMIT: usize = 20_000;

#[derive(Clone)]
struct Entry {
    len: u64,
    modified: SystemTime,
    /// `None` when the archive could not be opened.
    ids: Option<Arc<Vec<String>>>,
    declared: HashMap<review::Flavor, Arc<Vec<review::Declared>>>,
}

/// Mod IDs and, when a loader was given, what the archive declares for it.
pub(super) type Known = (Arc<Vec<String>>, Option<Arc<Vec<review::Declared>>>);

static CACHE: LazyLock<Mutex<HashMap<PathBuf, Entry>>> = LazyLock::new(Default::default);

/// Mod IDs and, for a loader `flavor`, what the archive declares. `None` when
/// it cannot be opened (callers skip it, as before the cache).
pub(super) fn read(path: &Path, flavor: Option<review::Flavor>) -> Option<Known> {
    let meta = std::fs::metadata(path).ok()?;
    let (len, modified) = (meta.len(), meta.modified().ok()?);
    let cached = CACHE
        .lock()
        .ok()
        .and_then(|cache| cache.get(path).cloned())
        .filter(|entry| entry.len == len && entry.modified == modified);
    if let Some(entry) = &cached {
        let declared = flavor.map(|flavor| entry.declared.get(&flavor).cloned());
        match (&entry.ids, declared) {
            (None, _) => return None,
            (Some(ids), None) => return Some((ids.clone(), None)),
            (Some(ids), Some(Some(declared))) => return Some((ids.clone(), Some(declared))),
            // Read before for another loader: open it once more below.
            (Some(_), Some(None)) => {}
        }
    }
    let mut entry = cached.unwrap_or(Entry {
        len,
        modified,
        ids: None,
        declared: HashMap::new(),
    });
    let result = match archive(path) {
        Ok(mut zip) => {
            let ids = Arc::new(ids_in(&mut zip).unwrap_or_default());
            let declared = flavor.map(|flavor| {
                let declared = Arc::new(review::Jar::declared(&mut zip, flavor));
                entry.declared.insert(flavor, declared.clone());
                declared
            });
            entry.ids = Some(ids.clone());
            Some((ids, declared))
        }
        Err(_) => {
            entry.ids = None;
            None
        }
    };
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() >= LIMIT && !cache.contains_key(path) {
            cache.clear();
        }
        cache.insert(path.to_owned(), entry);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_jar(path: &Path, id: &str, padding: usize) {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        writer
            .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{id}","version":"1.0","breaks":{{"other":"*"}},"x":"{}"}}"#,
            "a".repeat(padding)
        );
        writer.write_all(json.as_bytes()).unwrap();
        writer.finish().unwrap();
    }

    /// Read-only timing on a real mods folder: `NOXMERA_CHECK_MODS=<mods>` and
    /// `NOXMERA_CHECK_LOADER=neoforge|fabric|…`. For legacy Forge also set
    /// `NOXMERA_CHECK_MINECRAFT`. Cold, then warm.
    #[test]
    #[ignore = "reads a real mods folder"]
    fn live_install_check_timing() {
        let folder = PathBuf::from(std::env::var_os("NOXMERA_CHECK_MODS").unwrap());
        let loader = std::env::var("NOXMERA_CHECK_LOADER").ok();
        let minecraft = std::env::var("NOXMERA_CHECK_MINECRAFT").unwrap_or_default();
        let flavor = loader
            .as_deref()
            .and_then(|loader| review::Flavor::from_loader(loader, &minecraft));
        let tmp = tempfile::tempdir().unwrap();
        let incoming = tmp.path().join("noxmera-probe.jar");
        write_jar(&incoming, "noxmera_probe_mod", 1);
        for pass in ["cold", "warm", "warm"] {
            let started = std::time::Instant::now();
            let result = super::super::check_incoming(
                &folder,
                std::slice::from_ref(&incoming),
                true,
                flavor,
            );
            println!("{pass}: {} ms, {result:?}", started.elapsed().as_millis());
        }
    }

    #[test]
    fn rereads_only_changed_archives_and_each_loader_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.jar");
        write_jar(&path, "first", 1);
        let (ids, declared) = read(&path, Some(review::Flavor::Fabric)).unwrap();
        assert_eq!(*ids, ["first"]);
        assert_eq!(declared.unwrap().len(), 1);
        // Same file: served from memory (the same allocation).
        let (again, _) = read(&path, Some(review::Flavor::Fabric)).unwrap();
        assert!(Arc::ptr_eq(&ids, &again));
        // Another loader reads the archive again but keeps the IDs.
        assert!(
            read(&path, Some(review::Flavor::Quilt))
                .unwrap()
                .1
                .is_some()
        );
        // A replaced file (other size) is read again.
        write_jar(&path, "second", 40);
        assert_eq!(*read(&path, None).unwrap().0, ["second"]);
        // Unreadable archives stay unreadable until they change.
        let broken = tmp.path().join("broken.jar");
        std::fs::write(&broken, b"not a zip").unwrap();
        assert!(read(&broken, None).is_none());
        assert!(read(&broken, None).is_none());
        write_jar(&broken, "fixed", 1);
        assert_eq!(*read(&broken, None).unwrap().0, ["fixed"]);
    }
}
