//! The loader version the pack had at this copy's last revision, so an update can
//! tell the pack's change from the player's own. It lives beside the receipt, not
//! in it: receipts reject unknown fields, and launchers up to 1.3.0 read them.
use crate::{instance_files, storage::safe_relative};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, path::Path};

const FILE: &str = ".noxmera-global-loader.json";
const LIMIT: u64 = 4 * 1024;

#[derive(Serialize, Deserialize, PartialEq)]
struct Published {
    instance_id: String,
    loader_version: String,
}

fn read(root: &Path) -> Option<Published> {
    let bytes = instance_files::read(&safe_relative(root, FILE).ok()?, LIMIT).ok()??;
    serde_json::from_slice(&bytes).ok()
}

/// Best effort: without it, `next` only follows the pack to a newer version.
pub(in crate::global) fn record(root: &Path, instance_id: &str, loader_version: Option<&str>) {
    let Some(loader_version) = loader_version else {
        return;
    };
    let value = Published {
        instance_id: instance_id.into(),
        loader_version: loader_version.into(),
    };
    if read(root).as_ref() == Some(&value) {
        return;
    }
    let write = || -> Result<(), String> {
        let path = safe_relative(root, FILE)?;
        let before = instance_files::read(&path, LIMIT)?;
        let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        instance_files::replace(&path, &bytes, before.as_deref(), LIMIT)
    };
    if let Err(error) = write() {
        log::warn!("Global: could not remember the pack's loader version: {error}");
    }
}

/// The version an update must set, or `None` to leave the copy's own.
pub(in crate::global) fn next(
    root: &Path,
    instance_id: &str,
    local: Option<&str>,
    published: Option<&str>,
) -> Option<String> {
    let base = read(root)
        .filter(|value| value.instance_id == instance_id)
        .map(|value| value.loader_version);
    follow(local?, base.as_deref(), published?).then(|| published.unwrap_or_default().to_owned())
}

/// Follow the pack when only the pack changed. A version the player chose stays,
/// unless the pack moved to a newer one.
fn follow(local: &str, base: Option<&str>, published: &str) -> bool {
    if local == published || base == Some(published) {
        return false;
    }
    base == Some(local) || compare(published, local) == Ordering::Greater
}

fn compare(a: &str, b: &str) -> Ordering {
    let numbers = |text: &str| -> Vec<u64> {
        text.split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    numbers(a).cmp(&numbers(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_follows_the_pack_but_keeps_the_players_own_newer_loader() {
        // Only the pack moved: up or down.
        assert!(follow("0.19.5", Some("0.19.5"), "0.20.1"));
        assert!(follow("0.20.1", Some("0.20.1"), "0.19.5"));
        // Only the player moved.
        assert!(!follow("0.20.1", Some("0.19.5"), "0.19.5"));
        // Both moved, or the base is unknown: the newer one.
        assert!(!follow("0.20.1", Some("0.19.5"), "0.20.0"));
        assert!(follow("0.20.0", Some("0.19.5"), "0.20.1"));
        assert!(follow("0.9.9", None, "0.10.0"));
        assert!(!follow("0.20.1", None, "0.19.5"));
        assert!(!follow("0.20.1", None, "0.20.1"));
    }

    #[test]
    fn the_remembered_version_belongs_to_one_publication() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        record(root.path(), &a, Some("0.20.1"));
        let down = |id: &str| next(root.path(), id, Some("0.20.1"), Some("0.19.5"));
        assert_eq!(down(&a).as_deref(), Some("0.19.5"));
        assert_eq!(down(&b), None);
        assert_eq!(next(root.path(), &a, None, None), None);
    }
}
