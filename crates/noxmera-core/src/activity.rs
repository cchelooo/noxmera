//! Local library recency, independent of settings revisions and optional play-duration tracking.
use crate::{InstanceStore, storage::safe_relative};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
pub const FILE: &str = "noxmera-activity.json";
const LIMIT: u64 = 4096;
static LAST_EVENT: AtomicU64 = AtomicU64::new(0);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Activity {
    pub schema: u32,
    pub created_at: u64,
    pub last_started_at: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_opened_at: u64,
}
fn is_zero(value: &u64) -> bool {
    *value == 0
}
impl Activity {
    pub fn latest(self) -> u64 {
        self.created_at.max(self.last_started_at)
    }
}
fn timestamp(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|v| v.as_nanos().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}
fn now() -> u64 {
    let clock = timestamp(SystemTime::now());
    let mut previous = LAST_EVENT.load(Ordering::Relaxed);
    loop {
        let next = clock.max(previous.saturating_add(1));
        match LAST_EVENT.compare_exchange_weak(previous, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return next,
            Err(observed) => previous = observed,
        }
    }
}
fn read(directory: &Path) -> Result<Activity, String> {
    let path = safe_relative(directory, FILE)?;
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return legacy(directory),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > LIMIT {
        return Err("Invalid instance activity file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Instance activity exceeds 4 KiB".into());
    }
    let activity: Activity =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid instance activity file")?;
    if activity.schema != 1 {
        return Err("Unsupported instance activity format".into());
    }
    Ok(activity)
}
fn legacy(directory: &Path) -> Result<Activity, String> {
    // Birth time is stable across edits/renames on Windows. Never use instance.json mtime.
    let created = fs::metadata(directory)
        .and_then(|m| m.created())
        .ok()
        .map(timestamp)
        .unwrap_or(0);
    let time = safe_relative(directory, "noxmera-playtime.json")?;
    let last_started = fs::metadata(time)
        .ok()
        .filter(|m| m.is_file())
        .and_then(|m| m.modified().ok())
        .map(timestamp)
        .unwrap_or(0);
    Ok(Activity {
        schema: 1,
        created_at: created,
        last_started_at: last_started,
        last_opened_at: 0,
    })
}
fn write(directory: &Path, activity: &Activity) -> Result<(), String> {
    let path = safe_relative(directory, FILE)?;
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file() || m.file_type().is_symlink()) {
        return Err("Invalid instance activity file".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec(activity).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
/// Called under the instance-store mutation lock before publishing a new directory.
pub(crate) fn initialize(directory: &Path) -> Result<(), String> {
    write(
        directory,
        &Activity {
            schema: 1,
            created_at: now(),
            last_started_at: 0,
            last_opened_at: 0,
        },
    )
}
impl InstanceStore {
    pub fn activity(&self, name: &str) -> Result<Activity, String> {
        read(&self.directory(name).map_err(|e| e.to_string())?)
    }
    /// A successful process spawn promotes the instance even when duration tracking is disabled.
    pub fn record_started(&self, name: &str) -> Result<(), String> {
        let _lock = self.lock_mutations().map_err(|e| e.to_string())?;
        let directory = self.directory(name).map_err(|e| e.to_string())?;
        let mut activity = read(&directory)?;
        activity.last_started_at = now();
        write(&directory, &activity)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instance, LauncherPaths};
    #[test]
    fn legacy_editor_open_events_do_not_promote_instance_recency() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("A".into(), "26.2".into()))
            .unwrap();
        let before = store.load("A").unwrap().revision().to_vec();
        // New zero-valued field is omitted, as in files written by the previous build.
        let old = fs::read(store.directory("A").unwrap().join(FILE)).unwrap();
        assert!(!String::from_utf8(old).unwrap().contains("lastOpenedAt"));
        store
            .create(&Instance::new("Z".into(), "26.2".into()))
            .unwrap();
        let mut activity = store.activity("A").unwrap();
        activity.last_opened_at = now();
        write(&store.directory("A").unwrap(), &activity).unwrap();
        let reopened = InstanceStore::new(LauncherPaths::new(root.path()));
        let activity = reopened.activity("A").unwrap();
        assert!(activity.latest() < store.activity("Z").unwrap().latest());
        assert_eq!(activity.last_started_at, 0);
        assert!(activity.last_opened_at > 0);
        assert_eq!(store.load("A").unwrap().revision(), before);
        assert!(
            !store
                .directory("A")
                .unwrap()
                .join("noxmera-playtime.json")
                .exists()
        );
    }
    #[test]
    fn creation_and_launch_order_survive_rename_and_leave_settings_and_duration_untouched() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("A".into(), "26.2".into()))
            .unwrap();
        let first = store.activity("A").unwrap();
        let original = store.load("A").unwrap().revision().to_vec();
        store
            .create(&Instance::new("Z".into(), "26.2".into()))
            .unwrap();
        assert!(store.activity("Z").unwrap().latest() > first.latest());
        store.record_started("A").unwrap();
        let started = store.activity("A").unwrap();
        assert!(started.latest() > store.activity("Z").unwrap().latest());
        assert_eq!(started.created_at, first.created_at);
        assert_eq!(store.load("A").unwrap().revision(), original);
        assert!(
            !store
                .directory("A")
                .unwrap()
                .join("noxmera-playtime.json")
                .exists()
        );
        store.rename("A", "Renamed").unwrap();
        store.set_group("Renamed", "survival").unwrap();
        assert_eq!(store.activity("Renamed").unwrap(), started);
        store.record_play_time("Renamed", 10).unwrap();
        assert_eq!(store.activity("Renamed").unwrap(), started);
    }
    #[test]
    fn legacy_recency_uses_existing_session_metadata_without_writing_or_following_settings_edits() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path();
        fs::write(directory.join("instance.json"), b"{}").unwrap();
        let time = directory.join("noxmera-playtime.json");
        fs::write(&time, b"{}").unwrap();
        let recent = SystemTime::now() + std::time::Duration::from_secs(600);
        fs::File::options()
            .write(true)
            .open(&time)
            .unwrap()
            .set_modified(recent)
            .unwrap();
        let activity = read(directory).unwrap();
        assert!(activity.last_started_at > activity.created_at);
        fs::write(directory.join("instance.json"), b"edited").unwrap();
        assert_eq!(read(directory).unwrap(), activity);
        assert!(!directory.join(FILE).exists());
    }
    #[test]
    fn broken_or_future_metadata_is_kept_and_never_overwritten_on_launch() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("A".into(), "26.2".into()))
            .unwrap();
        let path = store.directory("A").unwrap().join(FILE);
        for bytes in [
            b"broken".as_slice(),
            br#"{"schema":2,"createdAt":1,"lastStartedAt":2}"#,
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(store.record_started("A").is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
}
