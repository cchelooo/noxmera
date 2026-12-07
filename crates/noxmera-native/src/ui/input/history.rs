//! Per-field undo, bounded in both entries and retained UTF-8 bytes. No timers or IO.
use gpui::SharedString;
use std::{
    collections::VecDeque,
    ops::Range,
    time::{Duration, Instant},
};

const MAX_STEPS: usize = 64;
const MAX_BYTES: usize = 128 * 1024;
#[derive(Clone)]
pub(super) struct Snapshot {
    pub content: SharedString,
    pub selection: Range<usize>,
    pub reversed: bool,
    pub truncated: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EditKind {
    Typing,
    Backspace,
    Delete,
    Atomic,
}
struct Group {
    kind: EditKind,
    caret: usize,
    at: Instant,
}
#[derive(Default)]
pub(super) struct History {
    past: VecDeque<Snapshot>,
    future: VecDeque<Snapshot>,
    group: Option<Group>,
}
impl History {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn break_group(&mut self) {
        self.group = None;
    }
    pub fn record(&mut self, before: Snapshot, kind: EditKind, caret: usize) {
        let now = Instant::now();
        let coalesce = before.selection.is_empty()
            && kind != EditKind::Atomic
            && self.group.as_ref().is_some_and(|group| {
                group.kind == kind
                    && group.caret == before.selection.start
                    && now.duration_since(group.at) < Duration::from_secs(1)
            });
        self.future.clear();
        let groupable =
            kind == EditKind::Typing || (before.selection.is_empty() && kind != EditKind::Atomic);
        if !coalesce {
            self.past.push_back(before);
        }
        self.group = groupable.then_some(Group {
            kind,
            caret,
            at: now,
        });
        self.trim();
    }
    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        self.break_group();
        let previous = self.past.pop_back()?;
        self.future.push_back(current);
        self.trim();
        Some(previous)
    }
    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        self.break_group();
        let next = self.future.pop_back()?;
        self.past.push_back(current);
        self.trim();
        Some(next)
    }
    fn trim(&mut self) {
        let mut bytes: usize = self
            .past
            .iter()
            .chain(&self.future)
            .map(|s| s.content.len())
            .sum();
        while self.past.len() + self.future.len() > MAX_STEPS || bytes > MAX_BYTES {
            let Some(old) = self.past.pop_front().or_else(|| self.future.pop_front()) else {
                break;
            };
            bytes -= old.content.len();
        }
        if self.past.is_empty() {
            self.break_group();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(value: &str) -> Snapshot {
        Snapshot {
            content: value.to_owned().into(),
            selection: value.len()..value.len(),
            reversed: false,
            truncated: false,
        }
    }
    #[test]
    fn groups_contiguous_typing_but_breaks_on_navigation_time_and_new_edits_after_undo() {
        let mut history = History::default();
        history.record(state(""), EditKind::Typing, 1);
        history.record(state("a"), EditKind::Typing, 2);
        assert_eq!(history.undo(state("ab")).unwrap().content.as_str(), "");
        assert_eq!(history.redo(state("")).unwrap().content.as_str(), "ab");
        history.record(state("ab"), EditKind::Typing, 3);
        history.group.as_mut().unwrap().at -= Duration::from_secs(2);
        history.record(state("abc"), EditKind::Typing, 4);
        assert_eq!(history.undo(state("abcd")).unwrap().content.as_str(), "abc");
        history.record(state("abc"), EditKind::Atomic, 4);
        assert!(history.redo(state("abc!")).is_none());
        history.break_group();
        history.record(state("abc!"), EditKind::Typing, 5);
        assert_eq!(
            history.undo(state("abc!x")).unwrap().content.as_str(),
            "abc!"
        );
    }
    #[test]
    fn history_and_redo_have_a_shared_entry_and_byte_budget() {
        let mut history = History::default();
        for index in 0..200 {
            history.record(
                state(&format!("{index}{}", "a".repeat(4096))),
                EditKind::Atomic,
                0,
            );
        }
        for _ in 0..200 {
            let _ = history.undo(state(&"b".repeat(8192)));
        }
        assert!(history.past.len() + history.future.len() <= MAX_STEPS);
        assert!(
            history
                .past
                .iter()
                .chain(&history.future)
                .map(|s| s.content.len())
                .sum::<usize>()
                <= MAX_BYTES
        );
        history.clear();
        assert!(history.undo(state("base")).is_none());
    }
}
