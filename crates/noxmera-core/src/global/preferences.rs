//! Device-local catalog visibility, scoped to service and authenticated account.
use super::{uuid, validate_hex};
use crate::InstanceStore;
use std::collections::{BTreeMap, BTreeSet};
const LIMIT: u64 = 128 * 1024;
type Hidden = BTreeMap<String, BTreeSet<String>>;

fn scope(endpoint: &str, viewer: &str) -> Result<String, String> {
    Ok(format!(
        "{}|{}",
        endpoint.trim_end_matches('/'),
        uuid(viewer)?
    ))
}
fn read(store: &InstanceStore) -> Result<(Option<Vec<u8>>, Hidden), String> {
    let bytes =
        crate::instance_files::read(&store.paths().root().join("global-hidden.json"), LIMIT)?;
    let hidden = bytes
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|_| "Invalid local Global visibility settings")?
        .unwrap_or_default();
    Ok((bytes, hidden))
}
pub fn hidden_instances(
    store: &InstanceStore,
    endpoint: &str,
    viewer: &str,
) -> Result<BTreeSet<String>, String> {
    Ok(read(store)?
        .1
        .remove(&scope(endpoint, viewer)?)
        .unwrap_or_default())
}
pub fn set_instance_hidden(
    store: &InstanceStore,
    endpoint: &str,
    viewer: &str,
    id: &str,
    hide: bool,
) -> Result<(), String> {
    validate_hex(id, 32)?;
    let key = scope(endpoint, viewer)?;
    let _lock = store.lock_mutations().map_err(|e| e.to_string())?;
    let (before, mut hidden) = read(store)?;
    let ids = hidden.entry(key.clone()).or_default();
    if hide {
        ids.insert(id.into());
    } else {
        ids.remove(id);
    }
    if ids.is_empty() {
        hidden.remove(&key);
    }
    let bytes =
        serde_json::to_vec(&hidden).map_err(|_| "Invalid local Global visibility settings")?;
    crate::instance_files::replace(
        &store.paths().root().join("global-hidden.json"),
        &bytes,
        before.as_deref(),
        LIMIT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_catalog_cards_persist_locally_and_are_scoped_by_account_and_service() {
        let temp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(temp.path()));
        let viewer = "1".repeat(32);
        let friend = "2".repeat(32);
        let id = "a".repeat(32);
        set_instance_hidden(&store, "https://global.test/", &viewer, &id, true).unwrap();
        let reopened = InstanceStore::new(store.paths().clone());
        assert!(
            hidden_instances(&reopened, "https://global.test", &viewer)
                .unwrap()
                .contains(&id)
        );
        assert!(
            hidden_instances(&reopened, "https://global.test", &friend)
                .unwrap()
                .is_empty()
        );
        assert!(
            hidden_instances(&reopened, "https://other.test", &viewer)
                .unwrap()
                .is_empty()
        );
        set_instance_hidden(&store, "https://global.test/", &friend, &id, true).unwrap();
        set_instance_hidden(&store, "https://global.test/", &viewer, &id, false).unwrap();
        assert!(
            hidden_instances(&store, "https://global.test", &viewer)
                .unwrap()
                .is_empty()
        );
        assert!(
            hidden_instances(&store, "https://global.test", &friend)
                .unwrap()
                .contains(&id)
        );
        assert!(
            set_instance_hidden(&store, "https://global.test", &viewer, "../instance", true)
                .is_err()
        );
        assert!(set_instance_hidden(&store, "https://global.test", "invalid", &id, true).is_err());
        assert!(!store.paths().instances().exists());
    }
}
