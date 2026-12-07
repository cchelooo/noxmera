//! Growing virtual lists with a bounded cache of provider pages.
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
};

pub struct PageCache<T> {
    entries: BTreeMap<usize, T>,
    pages: VecDeque<usize>,
    size: usize,
    end: usize,
    total: usize,
    pending: Option<usize>,
    failed: Option<usize>,
}
impl<T> PageCache<T> {
    pub fn new(size: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            pages: VecDeque::new(),
            size,
            end: 0,
            total: 0,
            pending: None,
            failed: None,
        }
    }
    pub fn len(&self) -> usize {
        self.end
    }
    pub fn is_empty(&self) -> bool {
        self.end == 0
    }
    pub fn get(&self, index: usize) -> Option<&T> {
        self.entries.get(&index)
    }
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.entries.get_mut(&index)
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.values()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.entries.values_mut()
    }
    pub fn indexed(&self) -> impl Iterator<Item = (usize, &T)> {
        self.entries.iter().map(|(&index, row)| (index, row))
    }
    pub fn indexed_mut(&mut self) -> impl Iterator<Item = (usize, &mut T)> {
        self.entries.iter_mut().map(|(&index, row)| (index, row))
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.pages.clear();
        self.end = 0;
        self.total = 0;
        self.pending = None;
        self.failed = None;
    }
    pub fn begin(&mut self, offset: usize) {
        self.pending = Some(offset);
        self.failed = None;
    }
    pub fn fail(&mut self, offset: usize) {
        self.pending = None;
        self.failed = Some(offset);
    }
    pub fn retry(&self) -> Option<usize> {
        self.failed
    }
    pub fn request(&self, visible: Range<usize>) -> Option<usize> {
        if self.pending.is_some() || self.failed.is_some() {
            return None;
        }
        for index in visible.clone() {
            if index < self.end && !self.entries.contains_key(&index) {
                return Some(index / self.size * self.size);
            }
        }
        (self.end < self.total && visible.end.saturating_add(3) >= self.end).then_some(self.end)
    }
    pub fn insert(
        &mut self,
        offset: usize,
        total: usize,
        rows: impl IntoIterator<Item = T>,
    ) -> Vec<T> {
        self.pending = None;
        self.failed = None;
        let rows: Vec<_> = rows.into_iter().take(self.size).collect();
        // A short or empty response ends the stream even if the provider's total is stale.
        self.total = if rows.len() < self.size {
            total.min(offset + rows.len())
        } else {
            total
        };
        self.end = self.end.max(offset + rows.len()).min(self.total);
        self.pages.retain(|p| *p != offset);
        self.pages.push_back(offset);
        let mut evicted = vec![];
        for (index, row) in rows.into_iter().enumerate() {
            if let Some(old) = self.entries.insert(offset + index, row) {
                evicted.push(old);
            }
        }
        while self.pages.len() > 4 {
            let start = self.pages.pop_front().unwrap();
            for index in start..start + self.size {
                if let Some(row) = self.entries.remove(&index) {
                    evicted.push(row);
                }
            }
        }
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrolling_grows_without_duplicate_requests_and_recovers_evicted_pages() {
        let mut cache = PageCache::new(20);
        cache.begin(0);
        assert_eq!(cache.request(0..4), None);
        cache.insert(0, 200, 0..20);
        assert_eq!(cache.request(0..4), None);
        for start in (20..100).step_by(20) {
            assert_eq!(cache.request(start - 4..start), Some(start));
            cache.begin(start);
            assert_eq!(cache.request(start - 4..start), None);
            cache.insert(start, 200, start..start + 20);
        }
        assert_eq!(cache.len(), 100);
        assert_eq!(cache.iter().count(), 80);
        assert_eq!(cache.request(0..4), Some(0));
        cache.begin(0);
        cache.insert(0, 200, 0..20);
        assert_eq!(cache.len(), 100);
        assert_eq!(cache.get(0), Some(&0));
    }
    #[test]
    fn failures_wait_for_explicit_retry_and_short_pages_stop_loading() {
        let mut cache = PageCache::new(20);
        cache.insert(0, 100, 0..20);
        cache.begin(20);
        cache.fail(20);
        assert_eq!(cache.request(17..20), None);
        assert_eq!(cache.retry(), Some(20));
        cache.begin(20);
        cache.insert(20, 100, 20..23);
        assert_eq!(cache.len(), 23);
        assert_eq!(cache.request(20..23), None);
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.retry(), None);
    }
}
