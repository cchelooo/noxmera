//! Live, in-process runtime references from unsaved UI fields. No disk polling.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
type References = HashMap<u64, PathBuf>;
fn references() -> &'static Mutex<References> {
    static ALL: OnceLock<Mutex<References>> = OnceLock::new();
    ALL.get_or_init(Default::default)
}
pub struct DraftProtection(u64);
impl Default for DraftProtection {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
impl DraftProtection {
    pub fn set(&self, value: &str) {
        let mut all = references().lock().unwrap_or_else(|e| e.into_inner());
        if value.trim().is_empty() {
            all.remove(&self.0);
        } else {
            all.insert(self.0, value.trim().into());
        }
    }
}
impl Drop for DraftProtection {
    fn drop(&mut self) {
        references()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}
fn normalized(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    let text = text
        .replace('\\', "/")
        .trim_start_matches("//?/")
        .to_lowercase();
    text.trim_end_matches('/').to_owned()
}
/// Cheap presentation check. The authoritative canonical check runs on the removal worker.
pub fn draft_references(directory: &Path) -> bool {
    let directory = normalized(directory);
    references()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .any(|p| contains(p, &directory))
}
fn contains(path: &Path, directory: &str) -> bool {
    let path = normalized(path);
    path == directory
        || path
            .strip_prefix(directory)
            .is_some_and(|tail| tail.starts_with('/'))
}
pub(super) fn guard_removal(
    directory: &Path,
) -> Result<std::sync::MutexGuard<'static, References>, String> {
    let spelling = normalized(directory);
    for _ in 0..3 {
        let snapshot = references()
            .lock()
            .map_err(|_| "No se pudieron comprobar los borradores Java")?
            .clone();
        // A draft may contain a network path. Resolve it without holding the
        // mutex that the UI uses to register each edit, then validate the snapshot.
        if snapshot.values().any(|path| {
            std::fs::canonicalize(path).is_ok_and(|p| p.starts_with(directory))
                || contains(path, &spelling)
        }) {
            return Err("Este Java está seleccionado en un borrador de ajustes abierto".into());
        }
        let guard = references()
            .lock()
            .map_err(|_| "No se pudieron comprobar los borradores Java")?;
        if *guard == snapshot {
            return Ok(guard);
        }
    }
    Err("Los borradores Java cambiaron durante la comprobación. Inténtalo de nuevo".into())
}
