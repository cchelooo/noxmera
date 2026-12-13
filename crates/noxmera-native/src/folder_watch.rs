//! Lists that follow their folder: a file added, replaced or deleted outside the
//! launcher shows up by itself, as in Prism. Only the folder of the list on
//! screen is looked at (names, sizes and dates; no file is opened), so nothing
//! stays running for the hidden ones.
use gpui::{App, Context, Task};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::Duration,
};

const INTERVAL: Duration = Duration::from_millis(500);
const MAX_ENTRIES: usize = 20_000;

/// Finds the folder; runs in the background.
pub type Locate = Box<dyn FnOnce() -> Option<PathBuf> + Send>;

/// Calls `changed` when the folder that `folder` names changes, and again on
/// later checks while it returns `false` (busy, a menu open…). Ends with its task.
pub fn watch<T: 'static>(
    cx: &mut Context<T>,
    folder: impl Fn(&T, &App) -> Option<Locate> + 'static,
    changed: impl Fn(&mut T, &mut Context<T>) -> bool + 'static,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut state = Watched::default();
        loop {
            let Ok(locate) = this.read_with(cx, |this, cx| folder(this, cx)) else {
                return;
            };
            let found = match locate {
                Some(locate) => {
                    cx.background_executor()
                        .spawn(async move {
                            let path = locate()?;
                            let contents = fingerprint(&path);
                            Some((path, contents))
                        })
                        .await
                }
                None => None,
            };
            if state.check(found) {
                match this.update(cx, |this, cx| changed(this, cx)) {
                    Ok(true) => state.accept(),
                    Ok(false) => {}
                    Err(_) => return,
                }
            }
            cx.background_executor().timer(INTERVAL).await;
        }
    })
}

/// What was last seen, and what the list shows.
#[derive(Default)]
struct Watched {
    path: Option<PathBuf>,
    shown: u64,
    last: u64,
}
impl Watched {
    /// Whether the list is out of date. A change counts once it stays the same
    /// for two checks, so a file being copied is not read half written.
    fn check(&mut self, found: Option<(PathBuf, u64)>) -> bool {
        let Some((path, contents)) = found else {
            self.path = None;
            return false;
        };
        if self.path.as_ref() != Some(&path) {
            // Another list: it reads its folder when it opens.
            *self = Self {
                path: Some(path),
                shown: contents,
                last: contents,
            };
            return false;
        }
        let settled = self.last == contents;
        self.last = contents;
        settled && self.shown != contents
    }
    fn accept(&mut self) {
        self.shown = self.last;
    }
}

/// Changes with any file added, removed, renamed or written. The order of the
/// entries does not matter. Subfolders count only by name: Minecraft keeps
/// writing inside the open world.
fn fingerprint(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .take(MAX_ENTRIES)
        .fold(0, |sum: u64, entry| {
            let mut hash = DefaultHasher::new();
            entry.file_name().hash(&mut hash);
            if let Ok(metadata) = entry.metadata()
                && metadata.is_file()
            {
                (metadata.len(), metadata.modified().ok()).hash(&mut hash);
            }
            sum.wrapping_add(hash.finish())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_counts_once_it_settles_and_until_it_is_accepted() {
        let at = |contents| Some((PathBuf::from("mods"), contents));
        let mut state = Watched::default();
        assert!(!state.check(at(1)), "what the list read when it opened");
        assert!(!state.check(at(1)));
        // A file being copied.
        assert!(!state.check(at(2)));
        assert!(!state.check(at(3)));
        assert!(state.check(at(3)));
        assert!(state.check(at(3)), "still pending");
        state.accept();
        assert!(!state.check(at(3)));
        // Another list, or none, starts over.
        assert!(!state.check(Some(("packs".into(), 9))));
        assert!(!state.check(None));
        assert!(!state.check(at(7)));
        assert!(!state.check(at(7)));
    }

    #[test]
    fn the_fingerprint_follows_files_but_not_what_is_inside_folders() {
        let root = tempfile::tempdir().unwrap();
        let empty = fingerprint(root.path());
        std::fs::write(root.path().join("a.jar"), b"a").unwrap();
        let one = fingerprint(root.path());
        assert_ne!(one, empty);
        std::fs::write(root.path().join("a.jar"), b"longer").unwrap();
        let longer = fingerprint(root.path());
        assert_ne!(longer, one);
        std::fs::create_dir(root.path().join("World")).unwrap();
        let world = fingerprint(root.path());
        assert_ne!(world, longer);
        std::fs::write(root.path().join("World/level.dat"), b"x").unwrap();
        assert_eq!(fingerprint(root.path()), world);
        std::fs::rename(root.path().join("a.jar"), root.path().join("b.jar")).unwrap();
        assert_ne!(fingerprint(root.path()), world);
        assert_eq!(fingerprint(&root.path().join("missing")), 0);
    }
}
