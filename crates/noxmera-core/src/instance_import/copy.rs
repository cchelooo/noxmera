//! Copies an instance from another launcher, or duplicates one of ours. Files go to a temporary
//! folder first, so what is published is always a complete copy.
use super::{DetectedInstance, is_link, read_instance, regular_dir};
use crate::{Instance, InstanceStore};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Default, Debug)]
pub struct ImportProgress {
    pub phase: ImportPhase,
    pub copied_bytes: u64,
    pub total_bytes: u64,
    pub copied_files: usize,
    pub total_files: usize,
    pub file: String,
}
impl ImportProgress {
    /// The bar and its primary counter both measure bytes, including large files.
    pub fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            (self.copied_bytes as f64 / self.total_bytes as f64).clamp(0., 1.) as f32
        } else if self.total_files > 0 {
            (self.copied_files as f64 / self.total_files as f64).clamp(0., 1.) as f32
        } else {
            0.
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ImportPhase {
    #[default]
    Inspecting,
    Copying,
    Publishing,
}

pub(super) struct Entry {
    pub relative: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}
#[derive(Default)]
pub(super) struct Plan {
    pub files: Vec<Entry>,
    pub directories: Vec<PathBuf>,
    locks: Vec<File>,
    pub bytes: u64,
    entries: usize,
}

/// Copies game data independently. No hard links, credentials, launch hooks or Java paths.
/// A failed/cancelled instance is discarded; prior successful imports remain available.
pub fn import_instance(
    store: &InstanceStore,
    candidate: &DetectedInstance,
    cancel: &AtomicBool,
    progress: impl Fn(ImportProgress),
) -> Result<Instance, String> {
    let trace = super::telemetry::Trace::new(store, candidate);
    let result = import_inner(store, candidate, cancel, trace.id(), |state| {
        trace.update(&state);
        progress(state);
    });
    trace.finish(&result, cancel);
    result
}

fn import_inner(
    store: &InstanceStore,
    candidate: &DetectedInstance,
    cancel: &AtomicBool,
    trace_id: u64,
    progress: impl Fn(ImportProgress),
) -> Result<Instance, String> {
    cancelled(cancel)?;
    if candidate.archive.is_some() {
        #[cfg(feature = "mods")]
        return super::archive::import_zip(store, candidate, cancel, progress);
        #[cfg(not(feature = "mods"))]
        return Err("Este build no admite archivos ZIP".into());
    }
    let started = Instant::now();
    progress(ImportProgress::default());
    log::info!("Instance import: folder inspection started");
    let current = read_instance(candidate.source, &candidate.directory)?;
    if current.instance != candidate.instance || current.game_dir != candidate.game_dir {
        return Err("La instancia de origen cambió. Vuelve a detectar las instancias".into());
    }
    let root = store.paths().instances();
    // Resolve the existing ancestor before creating anything, including for a
    // destination nested inside a source that has never been launched yet.
    let root = resolve_destination(&root)?;
    let source_exists = current.game_dir.is_dir();
    let source = if source_exists {
        fs::canonicalize(&current.game_dir).map_err(|e| e.to_string())?
    } else {
        current.game_dir.clone()
    };
    if root.starts_with(&source) || source.starts_with(&root) {
        return Err("Las carpetas de origen y destino no pueden contenerse entre sí".into());
    }
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let mut plan = Plan {
        files: Vec::new(),
        directories: Vec::new(),
        locks: Vec::new(),
        bytes: 0,
        entries: 0,
    };
    if source_exists {
        walk(&source, Path::new(""), 0, &mut plan, cancel)?;
    }
    log::info!(
        "Instance import: folder inspected in {} ms; files={}, bytes={}",
        started.elapsed().as_millis(),
        plan.files.len(),
        plan.bytes
    );
    cancelled(cancel)?;
    let parent = root
        .parent()
        .ok_or("La carpeta de instancias necesita un directorio padre")?;
    let temporary = tempfile::Builder::new()
        .prefix(".noxmera-import-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let staged = temporary.path().join("data");
    fs::create_dir(&staged).map_err(|e| e.to_string())?;
    for relative in &plan.directories {
        fs::create_dir(staged.join(relative)).map_err(|e| e.to_string())?;
    }
    let mut state = copy_files(&source, &staged, &plan, cancel, trace_id, &progress)?;
    state.phase = ImportPhase::Publishing;
    progress(state.clone());
    log::info!(
        "Instance import: folder data copied in {} ms; files={}, bytes={}",
        started.elapsed().as_millis(),
        state.copied_files,
        state.copied_bytes
    );
    // Revalidate metadata after copying too, before publishing a potentially stale profile.
    let latest = read_instance(candidate.source, &candidate.directory)?;
    if latest.instance != current.instance
        || latest.game_dir != current.game_dir
        || latest.game_dir.is_dir() != source_exists
    {
        return Err("La configuración de origen cambió durante la importación".into());
    }
    cancelled(cancel)?;
    let imported = store
        .publish_import(&staged, &super::origin::stamp(&current))
        .map_err(|e| e.to_string())?;
    log::info!(
        "Instance import: folder finished in {} ms",
        started.elapsed().as_millis()
    );
    Ok(imported)
}

/// Copies every file of `plan` into `staged`, whose folders already exist.
fn copy_files(
    source: &Path,
    staged: &Path,
    plan: &Plan,
    cancel: &AtomicBool,
    trace_id: u64,
    progress: &impl Fn(ImportProgress),
) -> Result<ImportProgress, String> {
    let mut state = ImportProgress {
        phase: ImportPhase::Copying,
        total_bytes: plan.bytes,
        total_files: plan.files.len(),
        ..Default::default()
    };
    progress(state.clone());
    let mut reported = Instant::now();
    let copying = Instant::now();
    let mut io = super::telemetry::IoTimings::new(trace_id);
    // Per-file overhead (antivirus or sync filters inspecting every open) adds
    // up file by file; several files in flight hide it, as `robocopy /MT` does.
    // Workers only copy; progress and telemetry stay on this thread.
    let (large, small): (Vec<&Entry>, Vec<&Entry>) = plan
        .files
        .iter()
        .partition(|entry| entry.size >= LARGE_FILE);
    let next_large = AtomicUsize::new(0);
    let next_small = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let workers = PARALLEL_FILES.min(plan.files.len()).max(1);
    let mut failure = None;
    std::thread::scope(|scope| {
        let (events, received) = std::sync::mpsc::channel::<Event>();
        for worker in 0..workers {
            let events = events.clone();
            let (large, small, next_large, next_small, stop) =
                (&large, &small, &next_large, &next_small, &stop);
            scope.spawn(move || {
                let mut buffer = vec![0u8; 1024 * 1024];
                loop {
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    // Only two workers take large files, so a hard disk never
                    // interleaves many big writes; small files use all of them.
                    let entry = if worker < LARGE_LANES {
                        take(large, next_large).or_else(|| take(small, next_small))
                    } else {
                        take(small, next_small)
                    };
                    let Some(entry) = entry else { break };
                    let mut timings = FileTimings::default();
                    let started = Instant::now();
                    let copied = copy_one(
                        source,
                        staged,
                        entry,
                        &mut buffer,
                        (cancel, stop),
                        &events,
                        &mut timings,
                    );
                    timings.total = started.elapsed();
                    match copied {
                        Ok(()) => {
                            let _ = events.send(Event::Done(entry, timings));
                        }
                        Err(error) => {
                            // Only the first failure is reported; the other
                            // workers stop because of it.
                            let first = !stop.swap(true, Ordering::Relaxed);
                            let _ = events.send(Event::Failed(first.then_some(error), timings));
                            break;
                        }
                    }
                }
            });
        }
        drop(events);
        for event in received {
            match event {
                Event::Bytes(count) => {
                    state.copied_bytes += count;
                    if reported.elapsed().as_millis() >= 100 {
                        progress(state.clone());
                        reported = Instant::now();
                    }
                }
                Event::Done(entry, timings) => {
                    timings.add_to(&mut io);
                    state.copied_files += 1;
                    state.file = entry.relative.to_string_lossy().into_owned();
                    io.file_done(&state, timings.total, copying.elapsed());
                    if reported.elapsed().as_millis() >= 100
                        || state.copied_files == state.total_files
                    {
                        progress(state.clone());
                        reported = Instant::now();
                    }
                }
                Event::Failed(error, timings) => {
                    timings.add_to(&mut io);
                    if let Some(error) = error {
                        failure.get_or_insert(error);
                    }
                }
            }
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    cancelled(cancel)?;
    if state.copied_files != state.total_files {
        return Err("La importación no copió todos los archivos".into());
    }
    io.report(&state, copying.elapsed());
    cancelled(cancel)?;
    Ok(state)
}

/// An independent copy of one of the launcher's own instances, named «Name(2)». Same
/// rules as an import: no Global link, played time, logs, backups or pending Sync.
pub fn duplicate_instance(
    store: &InstanceStore,
    name: &str,
    cancel: &AtomicBool,
    progress: impl Fn(ImportProgress),
) -> Result<Instance, String> {
    progress(ImportProgress::default());
    #[cfg(feature = "network")]
    crate::global::recover_instance(store, name)?;
    let document = store.load(name).map_err(|e| e.to_string())?;
    let source = fs::canonicalize(store.directory(name).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut plan = Plan::default();
    walk(&source, Path::new(""), 0, &mut plan, cancel)?;
    let root = resolve_destination(&store.paths().instances())?;
    let parent = root
        .parent()
        .ok_or("La carpeta de instancias necesita un directorio padre")?;
    let temporary = tempfile::Builder::new()
        .prefix(".noxmera-import-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let staged = temporary.path().join("data");
    fs::create_dir(&staged).map_err(|e| e.to_string())?;
    for relative in &plan.directories {
        fs::create_dir(staged.join(relative)).map_err(|e| e.to_string())?;
    }
    let mut state = copy_files(&source, &staged, &plan, cancel, 0, &progress)?;
    state.phase = ImportPhase::Publishing;
    progress(state);
    if store.load(name).map_err(|e| e.to_string())?.revision() != document.revision() {
        return Err("La instancia cambió mientras se copiaba".into());
    }
    cancelled(cancel)?;
    store
        .publish_import(&staged, &document.instance)
        .map_err(|e| e.to_string())
}

/// Next file of a shared queue; each index is handed out once.
fn take<'a>(queue: &[&'a Entry], next: &AtomicUsize) -> Option<&'a Entry> {
    queue.get(next.fetch_add(1, Ordering::Relaxed)).copied()
}

/// Files copied at once; each worker owns one 1 MiB buffer.
pub(super) const PARALLEL_FILES: usize = 8;
/// Files at least this large use at most `LARGE_LANES` workers concurrently.
const LARGE_FILE: u64 = 8 * 1024 * 1024;
const LARGE_LANES: usize = 2;

enum Event<'a> {
    Bytes(u64),
    Done(&'a Entry, FileTimings),
    /// `None` when the worker only stopped because another one failed.
    Failed(Option<String>, FileTimings),
}
/// One file's IO time, partial on failure; summed across workers.
#[derive(Default)]
struct FileTimings {
    source_open: Duration,
    destination_create: Duration,
    read: Duration,
    write: Duration,
    check: Duration,
    total: Duration,
}
impl FileTimings {
    fn add_to(&self, io: &mut super::telemetry::IoTimings) {
        io.source_open += self.source_open;
        io.destination_create += self.destination_create;
        io.read += self.read;
        io.write += self.write;
        io.check += self.check;
    }
}

/// Copies one file, checking before and after that the original is still the one that was
/// listed. The times include the operation that failed, if any.
fn copy_one<'a>(
    source: &Path,
    staged: &Path,
    entry: &'a Entry,
    buffer: &mut [u8],
    (cancel, stop): (&AtomicBool, &AtomicBool),
    events: &std::sync::mpsc::Sender<Event<'a>>,
    timings: &mut FileTimings,
) -> Result<(), String> {
    let stopped = || {
        if stop.load(Ordering::Relaxed) {
            Err("Importación detenida".to_owned())
        } else {
            cancelled(cancel)
        }
    };
    stopped()?;
    let path = source.join(&entry.relative);
    let changed = || format!("El archivo cambió durante la copia: {}", path.display());
    let checking = Instant::now();
    let checked = verify_file(&path, entry);
    timings.check += checking.elapsed();
    checked?;
    let opening = Instant::now();
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x08000000); // FILE_FLAG_SEQUENTIAL_SCAN
    }
    let input = options.open(&path);
    timings.source_open += opening.elapsed();
    let mut input = input.map_err(|e| format!("{}: {e}", path.display()))?;
    let creating = Instant::now();
    let output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staged.join(&entry.relative));
    timings.destination_create += creating.elapsed();
    let mut output = output.map_err(|e| e.to_string())?;
    let mut copied = 0;
    loop {
        stopped()?;
        let reading = Instant::now();
        let count = input.read(buffer);
        timings.read += reading.elapsed();
        let count = count.map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        copied += count as u64;
        if copied > entry.size {
            return Err(changed());
        }
        let writing = Instant::now();
        let written = output.write_all(&buffer[..count]);
        timings.write += writing.elapsed();
        written.map_err(|e| e.to_string())?;
        let _ = events.send(Event::Bytes(count as u64));
    }
    if copied != entry.size {
        return Err(changed());
    }
    output.flush().map_err(|e| e.to_string())?;
    let checking = Instant::now();
    let checked = verify_file(&path, entry);
    timings.check += checking.elapsed();
    checked
}

pub(super) fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Importación cancelada".into())
    } else {
        Ok(())
    }
}

pub(super) fn resolve_destination(path: &Path) -> Result<PathBuf, String> {
    let mut ancestor = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(path)
    };
    let mut missing = Vec::new();
    loop {
        match fs::canonicalize(&ancestor) {
            Ok(mut resolved) => {
                for name in missing.into_iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(
                    ancestor
                        .file_name()
                        .ok_or("Carpeta de destino inválida")?
                        .to_owned(),
                );
                if !ancestor.pop() {
                    return Err("Carpeta de destino inválida".into());
                }
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

pub(super) fn walk(
    root: &Path,
    relative: &Path,
    depth: usize,
    plan: &mut Plan,
    cancel: &AtomicBool,
) -> Result<(), String> {
    cancelled(cancel)?;
    if depth > 64 {
        return Err("La instancia supera 64 niveles de carpetas".into());
    }
    regular_dir(&root.join(relative))?;
    for entry in fs::read_dir(root.join(relative)).map_err(|e| e.to_string())? {
        cancelled(cancel)?;
        let entry = entry.map_err(|e| e.to_string())?;
        plan.entries += 1;
        if plan.entries > 200_000 {
            return Err("La instancia supera 200000 archivos/carpetas".into());
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "Nombre de archivo no Unicode")?;
        let lower = name.to_ascii_lowercase();
        if relative.as_os_str().is_empty() && excluded_root(&lower) {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if is_link(&meta) {
            return Err(format!(
                "No se importan enlaces simbólicos/junctions: {}",
                entry.path().display()
            ));
        }
        if lower == "session.lock" && meta.is_file() {
            // Keep compatible OS locks for the whole copy. Users must still close
            // Minecraft: older games and Unix Java locks may use different protocols.
            let lock = File::open(entry.path()).map_err(|e| e.to_string())?;
            lock.try_lock().map_err(|_| {
                format!(
                    "Cierra Minecraft antes de importar: {}",
                    entry.path().display()
                )
            })?;
            plan.locks.push(lock);
            continue;
        }
        crate::storage::validate_portable_name(&name)?;
        let relative = relative.join(name);
        if meta.is_dir() {
            plan.directories.push(relative.clone());
            walk(root, &relative, depth + 1, plan, cancel)?;
        } else if meta.is_file() {
            plan.bytes = plan
                .bytes
                .checked_add(meta.len())
                .filter(|n| *n <= 512 * 1024 * 1024 * 1024)
                .ok_or("La instancia supera 512 GiB")?;
            plan.files.push(Entry {
                relative,
                size: meta.len(),
                modified: meta.modified().ok(),
            });
        } else {
            return Err(format!(
                "Archivo especial no compatible: {}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

pub(super) fn verify_file(path: &Path, entry: &Entry) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if is_link(&meta)
        || !meta.is_file()
        || meta.len() != entry.size
        || meta.modified().ok() != entry.modified
    {
        return Err(format!(
            "El archivo cambió durante la importación: {}",
            path.display()
        ));
    }
    Ok(())
}

pub(super) fn excluded_root(name: &str) -> bool {
    if name == ".noxmera-global.json" || name.starts_with(".noxmera-global-") {
        return true;
    }
    matches!(
        name,
        "assets"
            | ".noxmera-natives"
            | ".noxmera-fullscreen-settings"
            | ".noxmera-sodium-settings.json"
            | ".noxmera-sodium-extra-settings.json"
            | ".noxmera-litematica-settings.json"
            | ".noxmera-xaero-minimap-settings.json"
            | ".noxmera-xaero-worldmap-settings.json"
            | "noxmera-launch.log"
            | ".noxmera-backups"
            | ".noxmera-optimization"
            | "noxmera-playtime.json"
            | "noxmera-activity.json"
            | "libraries"
            | "versions"
            | "natives"
            | "runtime"
            | "runtimes"
            | "bin"
            | "logs"
            | "crash-reports"
            | ".cache"
            | "webcache"
            | "minecraftinstance.json"
            | "instance.cfg"
            | "mmc-pack.json"
            | "instance.json"
            | "manifest.json"
            | "accounts.json"
            | "launcher_accounts.json"
            | "launcher_profiles.json"
            | "launcher_msa_credentials.bin"
            | "usercache.json"
            | "usernamecache.json"
    )
}

#[cfg(test)]
#[test]
fn global_binding_and_journal_are_excluded_from_import_and_export() {
    for name in [
        ".noxmera-global.json",
        ".noxmera-global-transaction.json",
        ".noxmera-global-stage-temp",
        ".noxmera-global-backup-temp",
    ] {
        // Directory imports and ZIP exports use this same filter.
        assert!(excluded_root(name));
    }
}

#[cfg(test)]
#[test]
fn a_duplicate_is_independent_and_leaves_private_state_behind() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
    let mut instance = Instance::new("Pack".into(), "1.21.1".into());
    instance.loader = Some("fabric".into());
    instance.loader_version = Some("0.20.1".into());
    instance.max_memory = Some(4096);
    store.create(&instance).unwrap();
    let source = store.directory("Pack").unwrap();
    for (path, bytes) in [
        ("mods/a.jar", "mod"),
        ("saves/World/level.dat", "world"),
        ("options.txt", "fov:0.5"),
        (".noxmera-pack-files.json", "{}"),
        (".noxmera-optimization/1/change.json", "{}"),
        (".noxmera-global-loader.json", "{}"),
        ("logs/latest.log", "log"),
    ] {
        let path = source.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let copy = duplicate_instance(&store, "Pack", &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(copy.name, "Pack(2)");
    let saved = store.load("Pack(2)").unwrap().instance;
    assert_eq!(saved.loader_version, instance.loader_version);
    assert_eq!(saved.max_memory, Some(4096));
    let target = store.directory("Pack(2)").unwrap();
    for kept in [
        "mods/a.jar",
        "saves/World/level.dat",
        "options.txt",
        ".noxmera-pack-files.json",
    ] {
        assert!(target.join(kept).is_file(), "{kept}");
    }
    for left in [
        ".noxmera-optimization",
        ".noxmera-global-loader.json",
        "logs/latest.log",
    ] {
        assert!(!target.join(left).exists(), "{left}");
    }
    fs::write(target.join("mods/a.jar"), "changed").unwrap();
    assert_eq!(fs::read(source.join("mods/a.jar")).unwrap(), b"mod");
    let cancelled = AtomicBool::new(true);
    assert!(duplicate_instance(&store, "Pack", &cancelled, |_| {}).is_err());
    assert!(store.load("Pack(3)").is_err());
}
