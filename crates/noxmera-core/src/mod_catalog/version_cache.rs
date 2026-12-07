//! Shared release lists with a small LRU budget, including their owned strings.
use super::{Provider, Release};
use std::{collections::VecDeque, mem::size_of, sync::Arc};

const MAX_LISTS: usize = 16;
const MAX_BYTES: usize = 2 * 1024 * 1024;
pub(super) type VersionKey = (Provider, String, String, String);

#[derive(Clone)]
pub(super) struct VersionList {
    pub items: Arc<[Release]>,
    pub truncated: bool,
}

#[derive(Default)]
pub(super) struct VersionCache {
    entries: VecDeque<(VersionKey, VersionList, usize)>,
    bytes: usize,
}

impl VersionCache {
    pub fn get(&mut self, key: &VersionKey) -> Option<VersionList> {
        let index = self.entries.iter().position(|entry| &entry.0 == key)?;
        let entry = self.entries.remove(index)?;
        let list = entry.1.clone();
        self.entries.push_back(entry);
        Some(list)
    }

    pub fn insert(&mut self, key: VersionKey, list: VersionList) {
        if let Some(index) = self.entries.iter().position(|entry| entry.0 == key) {
            let (_, _, bytes) = self.entries.remove(index).unwrap();
            self.bytes -= bytes;
        }
        // This bounds estimated owned storage, not allocator or process overhead.
        let bytes = size_of::<VersionKey>()
            + key.1.capacity()
            + key.2.capacity()
            + key.3.capacity()
            + size_of::<VersionList>()
            + 2 * size_of::<usize>()
            + list.items.iter().map(release_bytes).sum::<usize>();
        if bytes > MAX_BYTES {
            return; // The active view may use it; the cache need not retain it too.
        }
        while self.entries.len() >= MAX_LISTS || self.bytes + bytes > MAX_BYTES {
            let (_, _, evicted_bytes) = self.entries.pop_front().unwrap();
            self.bytes -= evicted_bytes;
        }
        self.bytes += bytes;
        self.entries.push_back((key, list, bytes));
    }
}

fn release_bytes(release: &Release) -> usize {
    let strings = [
        &release.id,
        &release.project,
        &release.name,
        &release.channel,
        &release.published,
    ];
    size_of::<Release>()
        + strings.into_iter().map(String::capacity).sum::<usize>()
        + [&release.game_versions, &release.loaders]
            .into_iter()
            .map(|values| {
                values.capacity() * size_of::<String>()
                    + values.iter().map(String::capacity).sum::<usize>()
            })
            .sum::<usize>()
        + release.file.as_ref().map_or(0, |file| {
            file.name.capacity() + file.url.capacity() + file.sha1.capacity()
        })
        + [&release.required, &release.incompatible]
            .into_iter()
            .map(|values| {
                values.capacity() * size_of::<super::Dependency>()
                    + values
                        .iter()
                        .map(|dependency| {
                            dependency.project.as_ref().map_or(0, String::capacity)
                                + dependency.version.as_ref().map_or(0, String::capacity)
                        })
                        .sum::<usize>()
            })
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: usize) -> VersionKey {
        (
            Provider::Modrinth,
            id.to_string(),
            "1.21.1".into(),
            "Mod:fabric".into(),
        )
    }

    fn list(size: usize) -> VersionList {
        VersionList {
            items: vec![Release {
                id: "version".into(),
                project: "project".into(),
                name: "x".repeat(size),
                channel: "release".into(),
                published: "2026-10-07".into(),
                game_versions: vec!["1.21.1".into()],
                loaders: vec!["fabric".into()],
                file: None,
                required: vec![],
                incompatible: vec![],
            }]
            .into(),
            truncated: false,
        }
    }

    #[test]
    fn hits_share_storage_and_promote_recent_lists() {
        let mut cache = VersionCache::default();
        let versions = list(32);
        cache.insert(key(0), versions.clone());
        for id in 1..MAX_LISTS {
            cache.insert(key(id), list(32));
        }
        assert!(Arc::ptr_eq(
            &cache.get(&key(0)).unwrap().items,
            &versions.items
        ));
        cache.insert(key(MAX_LISTS), list(32));
        assert!(cache.get(&key(1)).is_none());
        assert!(cache.get(&key(0)).is_some());
        assert_eq!(cache.entries.len(), MAX_LISTS);
    }

    #[test]
    fn byte_budget_releases_old_lists_but_preserves_live_views() {
        let mut cache = VersionCache::default();
        let live = list(MAX_BYTES / 2);
        let old = Arc::downgrade(&live.items);
        cache.insert(key(0), live.clone());
        cache.insert(key(1), list(MAX_BYTES / 2));
        assert!(cache.get(&key(0)).is_none());
        assert!(cache.bytes <= MAX_BYTES);
        assert_eq!(live.items[0].name.len(), MAX_BYTES / 2);
        drop(live);
        assert!(old.upgrade().is_none());
        // A single huge result is usable by its caller, but does not evict others.
        cache.insert(key(2), list(MAX_BYTES));
        assert!(cache.get(&key(2)).is_none());
        assert!(cache.get(&key(1)).is_some());
        cache.insert(key(1), list(1));
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.bytes < 1024);
    }
}
