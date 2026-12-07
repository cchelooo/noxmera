//! Explicit read-only Prism source, isolated folder/ZIP round trip, no accounts or game.
use noxmera_core::{
    InstanceStore, LauncherPaths,
    instance_import::{self, ImportProgress, Source},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Instant, SystemTime},
};
struct Logger;
impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info && m.target().starts_with("noxmera_core::instance_import")
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            emit(serde_json::json!({"event":"log","message":r.args().to_string()}));
        }
    }
    fn flush(&self) {}
}
fn emit(value: serde_json::Value) {
    use std::io::Write;
    println!("{value}");
    std::io::stdout().flush().unwrap();
}
type Inventory = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;
fn inventory(root: &Path, relative: &Path, out: &mut Inventory) -> Result<(), String> {
    for entry in fs::read_dir(root.join(relative)).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = false;
        if meta.file_type().is_symlink() || reparse {
            return Err("Source contains a symbolic link".into());
        }
        let next = relative.join(entry.file_name());
        if meta.is_dir() {
            inventory(root, &next, out)?;
        } else if meta.is_file() {
            out.insert(next, (meta.len(), meta.modified().ok()));
        }
    }
    Ok(())
}
fn hash(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(digest.finalize().to_vec())
}
fn check(source: &Path, destination: &Path) -> Result<usize, String> {
    let mut entries = Inventory::new();
    inventory(destination, Path::new(""), &mut entries)?;
    let mut verified = 0;
    for relative in entries.keys() {
        if relative == Path::new("instance.json")
            || relative == Path::new("noxmera-activity.json")
            || relative == Path::new("noxmera-playtime.json")
        {
            continue;
        }
        if hash(&source.join(relative))? != hash(&destination.join(relative))? {
            return Err("Copied content differs".into());
        }
        verified += 1;
    }
    Ok(verified)
}
fn copied(
    store: &InstanceStore,
    candidate: &instance_import::DetectedInstance,
    kind: &str,
) -> Result<noxmera_core::Instance, String> {
    let started = Instant::now();
    let state = std::cell::RefCell::new(ImportProgress::default());
    let result =
        instance_import::import_instance(store, candidate, &AtomicBool::new(false), |next| {
            assert!(next.copied_bytes >= state.borrow().copied_bytes);
            *state.borrow_mut() = next;
        })?;
    let state = state.borrow();
    if state.copied_bytes != state.total_bytes || state.copied_files != state.total_files {
        return Err("Incomplete progress".into());
    }
    emit(
        serde_json::json!({"event":"result","kind":kind,"elapsed_ms":started.elapsed().as_millis(),"files":state.total_files,"bytes":state.total_bytes}),
    );
    Ok(result)
}
fn main() -> Result<(), String> {
    static LOGGER: Logger = Logger;
    log::set_logger(&LOGGER).map_err(|e| e.to_string())?;
    log::set_max_level(log::LevelFilter::Info);
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(
        args.next()
            .ok_or("Explicit Prism instance folder required")?,
    );
    let root = PathBuf::from(
        args.next()
            .ok_or("Explicit new workspace output folder required")?,
    );
    if root.exists() || !root.is_absolute() {
        return Err("Output must be a new absolute path".into());
    }
    let candidate = instance_import::scan(Source::Prism, &source)?
        .instances
        .into_iter()
        .next()
        .ok_or("No Prism instance")?;
    if root.starts_with(&candidate.directory) || candidate.directory.starts_with(&root) {
        return Err("Overlapping paths".into());
    }
    let mut before = Inventory::new();
    inventory(&candidate.game_dir, Path::new(""), &mut before)?;
    fs::create_dir(&root).map_err(|e| e.to_string())?;
    let temporary = tempfile::Builder::new()
        .prefix("owned-import-probe-")
        .tempdir_in(&root)
        .map_err(|e| e.to_string())?;
    if !temporary
        .path()
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(root.canonicalize().map_err(|e| e.to_string())?)
    {
        return Err("Unexpected cleanup root".into());
    }
    let store = InstanceStore::new(LauncherPaths::new(temporary.path().join("folder")));
    let saved = copied(&store, &candidate, "folder")?;
    // Timing runs (e.g. antivirus on/off) only need the folder import and its IO
    // summary; hashing the source would also warm caches between runs.
    if std::env::var_os("NOXMERA_PROBE_FOLDER_ONLY").is_some() {
        emit(serde_json::json!({"event":"done","mode":"folder_only"}));
        return Ok(());
    }
    let directory = store.directory(&saved.name).map_err(|e| e.to_string())?;
    let verified = check(&candidate.game_dir, &directory)?;
    let archive = temporary.path().join("profile.zip");
    let started = Instant::now();
    instance_import::export_zip(
        &store,
        &saved.name,
        &archive,
        &AtomicBool::new(false),
        |_| {},
    )?;
    emit(
        serde_json::json!({"event":"exported","elapsed_ms":started.elapsed().as_millis(),"bytes":fs::metadata(&archive).map_err(|e|e.to_string())?.len()}),
    );
    let zipped = instance_import::inspect_zip(&archive)?;
    let zip_store = InstanceStore::new(LauncherPaths::new(temporary.path().join("zip")));
    let zip_saved = copied(&zip_store, &zipped, "zip")?;
    check(
        &directory,
        &zip_store
            .directory(&zip_saved.name)
            .map_err(|e| e.to_string())?,
    )?;
    let mut after = Inventory::new();
    inventory(&candidate.game_dir, Path::new(""), &mut after)?;
    if before != after {
        return Err("Original source metadata changed during probe".into());
    }
    emit(
        serde_json::json!({"event":"complete","verified_files":verified,"original_metadata_unchanged":true,"both_progress_totals_match":true}),
    );
    drop(temporary);
    Ok(())
}
