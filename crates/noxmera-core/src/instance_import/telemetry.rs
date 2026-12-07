//! Operation summaries and throttled progress; never logs options, accounts or absolute paths.
use super::{DetectedInstance, ImportProgress};
use crate::{Instance, InstanceStore};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(1);
fn drive_letter(path: &std::path::Path) -> Option<u8> {
    use std::path::{Component, Prefix};
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(c) | Prefix::VerbatimDisk(c) => Some(c.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}
pub(super) struct Trace {
    id: u64,
    started: Instant,
    last: RefCell<(Instant, ImportProgress)>,
}
impl Trace {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn new(store: &InstanceStore, candidate: &DetectedInstance) -> Self {
        let started = Instant::now();
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let source = candidate.archive.as_ref().unwrap_or(&candidate.game_dir);
        let destination = store.paths().instances();
        let same_volume = drive_letter(source)
            .zip(drive_letter(&destination))
            .map(|(a, b)| a == b);
        log::info!(
            "Instance import #{id}: started; source={}, transport={}, same_drive_letter={same_volume:?}; buffer_bytes={}; parallel_files={}; storage_medium=unknown",
            candidate.source.label(),
            if candidate.archive.is_some() {
                "zip"
            } else {
                "folder"
            },
            if candidate.archive.is_some() {
                65536
            } else {
                1048576
            },
            if candidate.archive.is_some() {
                1
            } else {
                super::copy::PARALLEL_FILES
            }
        );
        Self {
            id,
            started,
            last: RefCell::new((started, ImportProgress::default())),
        }
    }
    pub fn update(&self, state: &ImportProgress) {
        let mut last = self.last.borrow_mut();
        if last.0.elapsed() >= Duration::from_secs(5) || state.phase != last.1.phase {
            let seconds = self.started.elapsed().as_secs_f64().max(0.001);
            log::info!(
                "Instance import #{}: phase={:?}; elapsed_ms={}; files={}/{}; bytes={}/{}; percent={:.1}; average_mib_s={:.2}",
                self.id,
                state.phase,
                self.started.elapsed().as_millis(),
                state.copied_files,
                state.total_files,
                state.copied_bytes,
                state.total_bytes,
                state.fraction() * 100.,
                state.copied_bytes as f64 / 1048576. / seconds
            );
            last.0 = Instant::now();
        }
        last.1 = state.clone();
    }
    pub fn finish(&self, result: &Result<Instance, String>, cancel: &AtomicBool) {
        let last = self.last.borrow();
        let status = if result.is_ok() {
            "completed"
        } else if cancel.load(Ordering::Relaxed) {
            "cancelled"
        } else {
            "failed"
        };
        log::info!(
            "Instance import #{}: {status}; elapsed_ms={}; phase={:?}; files={}/{}; bytes={}/{}",
            self.id,
            self.started.elapsed().as_millis(),
            last.1.phase,
            last.1.copied_files,
            last.1.total_files,
            last.1.copied_bytes,
            last.1.total_bytes
        );
        if let Err(error) = result {
            log::warn!("Instance import #{}: {error}", self.id);
        }
    }
}
pub(super) struct IoTimings {
    id: u64,
    pub source_open: Duration,
    pub destination_create: Duration,
    pub read: Duration,
    pub write: Duration,
    pub check: Duration,
    last_report: Duration,
    slow_files: usize,
    slowest: Duration,
}
impl IoTimings {
    pub fn new(id: u64) -> Self {
        // A struct update from Default would drop a temporary and log a fake import #0.
        Self {
            id,
            source_open: Duration::ZERO,
            destination_create: Duration::ZERO,
            read: Duration::ZERO,
            write: Duration::ZERO,
            check: Duration::ZERO,
            last_report: Duration::ZERO,
            slow_files: 0,
            slowest: Duration::ZERO,
        }
    }
    fn open(&self) -> Duration {
        self.source_open + self.destination_create
    }
    pub fn file_done(&mut self, state: &ImportProgress, duration: Duration, elapsed: Duration) {
        self.slowest = self.slowest.max(duration);
        if duration >= Duration::from_secs(2) {
            self.slow_files += 1;
            if self.slow_files <= 5 {
                log::info!(
                    "Instance import #{}: slow file; file_ms={}; relative_file={}",
                    self.id,
                    duration.as_millis(),
                    state.file
                );
            }
        }
        if elapsed.saturating_sub(self.last_report) >= Duration::from_secs(5) {
            self.report(state, elapsed);
            self.last_report = elapsed;
        }
    }
    pub fn report(&self, state: &ImportProgress, elapsed: Duration) {
        log::info!(
            "Instance import #{}: folder IO (times summed across workers); copy_ms={}; files={}/{}; bytes={}/{}; open_ms={}; source_open_ms={}; destination_create_ms={}; read_ms={}; write_ms={}; verify_ms={}; slow_files={}; slowest_file_ms={}",
            self.id,
            elapsed.as_millis(),
            state.copied_files,
            state.total_files,
            state.copied_bytes,
            state.total_bytes,
            self.open().as_millis(),
            self.source_open.as_millis(),
            self.destination_create.as_millis(),
            self.read.as_millis(),
            self.write.as_millis(),
            self.check.as_millis(),
            self.slow_files,
            self.slowest.as_millis()
        );
    }
}
impl Drop for IoTimings {
    fn drop(&mut self) {
        log::info!(
            "Instance import #{}: IO final (including failed/cancelled copies); open_ms={}; source_open_ms={}; destination_create_ms={}; read_ms={}; write_ms={}; verify_ms={}",
            self.id,
            self.open().as_millis(),
            self.source_open.as_millis(),
            self.destination_create.as_millis(),
            self.read.as_millis(),
            self.write.as_millis(),
            self.check.as_millis()
        );
    }
}
#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
#[test]
fn drive_letters_normalize_regular_and_verbatim_prefixes_without_logging_unc_hosts() {
    use std::path::Path;
    assert_eq!(
        drive_letter(Path::new(r"C:\data")),
        drive_letter(Path::new(r"\\?\C:\data"))
    );
    assert_ne!(
        drive_letter(Path::new(r"C:\data")),
        drive_letter(Path::new(r"D:\data"))
    );
    assert_eq!(drive_letter(Path::new(r"\\host\share\data")), None);
}
