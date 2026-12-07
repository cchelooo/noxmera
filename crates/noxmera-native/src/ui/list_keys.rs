//! Keys shared by the editor lists (mods, worlds, servers, schematics…): the
//! list is one tab stop and these move inside it, like the main window zones.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    First,
    Last,
    /// Space: the row's main switch (enable a mod…).
    Toggle,
    /// Enter: select / open the row.
    Open,
}

/// The move a key asks for, and whether Shift extends the selection.
/// Ctrl/Alt combinations are left to the list's own shortcuts.
pub fn list_key(event: &gpui::KeyDownEvent) -> Option<(ListKey, bool)> {
    let modifiers = event.keystroke.modifiers;
    if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
        return None;
    }
    let key = match event.keystroke.key.as_str() {
        "up" | "k" => ListKey::Up,
        "down" | "j" => ListKey::Down,
        "home" => ListKey::First,
        "end" => ListKey::Last,
        "space" => ListKey::Toggle,
        "enter" => ListKey::Open,
        _ => return None,
    };
    Some((key, modifiers.shift))
}

/// The row a move lands on, from `cursor` in a list of `len` rows.
pub fn step(cursor: Option<usize>, len: usize, key: ListKey) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    Some(match (key, cursor) {
        (ListKey::Up, Some(at)) => at.min(last).saturating_sub(1),
        (ListKey::Down, Some(at)) => (at + 1).min(last),
        (ListKey::Up | ListKey::Down | ListKey::First, _) => 0,
        (ListKey::Last, _) => last,
        (ListKey::Toggle | ListKey::Open, at) => at.unwrap_or(0).min(last),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stay_inside_the_list() {
        assert_eq!(step(None, 0, ListKey::Down), None);
        assert_eq!(step(None, 3, ListKey::Down), Some(0));
        assert_eq!(step(Some(0), 3, ListKey::Up), Some(0));
        assert_eq!(step(Some(1), 3, ListKey::Down), Some(2));
        assert_eq!(step(Some(2), 3, ListKey::Down), Some(2));
        assert_eq!(
            step(Some(9), 3, ListKey::Up),
            Some(1),
            "clamped after a shrink"
        );
        assert_eq!(step(Some(1), 3, ListKey::Last), Some(2));
        assert_eq!(step(None, 3, ListKey::Open), Some(0));
    }
}
