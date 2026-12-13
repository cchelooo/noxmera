//! Keyboard zones of the catalog (embedded and per-instance download): the
//! results list, the project page tabs and the Versions list are one tab stop
//! each; arrows (or h/j/k/l) move inside. Filters, search and buttons stay
//! ordinary tab stops.
use super::*;
use gpui::KeyDownEvent;

/// Moves shared by the catalog zones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Key {
    Previous,
    Next,
    First,
    Last,
    /// Enter.
    Open,
    /// Space.
    Toggle,
}
pub(super) fn key(event: &KeyDownEvent, horizontal: bool) -> Option<Key> {
    if event.keystroke.modifiers.modified() {
        return None;
    }
    Some(match (event.keystroke.key.as_str(), horizontal) {
        ("up" | "k", false) | ("left" | "h", true) => Key::Previous,
        ("down" | "j", false) | ("right" | "l", true) => Key::Next,
        ("home", _) => Key::First,
        ("end", _) => Key::Last,
        ("enter", _) => Key::Open,
        ("space", _) => Key::Toggle,
        _ => return None,
    })
}

/// Zones' focus handles: each is a single tab stop.
pub(super) struct Zones {
    pub(super) results: FocusHandle,
    pub(super) tabs: FocusHandle,
    pub(super) versions: FocusHandle,
    /// Filters on top, download buttons below: arrows inside, one Tab each.
    pub(super) filters: FocusHandle,
    pub(super) actions: FocusHandle,
    /// The provider buttons of an instance's Download window.
    pub(super) providers: FocusHandle,
    /// The project page, which Tab passes over (12/12: the mouse is for it).
    pub(super) page: FocusHandle,
    /// The project page body, scrolled to the chosen version.
    pub(super) readme: gpui::ScrollHandle,
    /// Keyboard cursor in the results (row index); clicks move it too.
    pub(super) cursor: Option<usize>,
}
impl Zones {
    pub(super) fn new(cx: &mut gpui::App) -> Self {
        Self {
            results: cx.focus_handle().tab_stop(true),
            tabs: cx.focus_handle().tab_stop(true),
            versions: cx.focus_handle().tab_stop(true),
            filters: cx.focus_handle(),
            actions: cx.focus_handle(),
            providers: cx.focus_handle(),
            page: cx.focus_handle(),
            readme: gpui::ScrollHandle::new(),
            cursor: None,
        }
    }
}

impl ModBrowser {
    /// Row indices on screen (all, or those not installed), in order.
    pub(super) fn shown_rows(&self) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&index| {
                !self.hides_installed()
                    || self
                        .rows
                        .get(index)
                        .is_none_or(|row| !self.installed_projects.contains(&row.project.id))
            })
            .collect()
    }
    /// The keyboard cursor, else the selected result, if it is on screen.
    fn cursor_row(&self) -> Option<usize> {
        let shown = self.shown_rows();
        self.zones
            .cursor
            .filter(|row| shown.contains(row))
            .or_else(|| {
                let id = &self.selected.as_ref()?.id;
                self.rows
                    .indexed()
                    .find(|(_, row)| &row.project.id == id)
                    .map(|(index, _)| index)
            })
    }
    /// Keyboard ring on a result row: the zone has focus and it is the cursor.
    pub(super) fn result_ring(&self, index: usize, window: &Window) -> bool {
        crate::ui::keyboard_focused(&self.zones.results, window)
            && self
                .cursor_row()
                .or_else(|| self.shown_rows().first().copied())
                == Some(index)
    }
    pub(super) fn results_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.zones.results.is_focused(window) || self.working {
            return;
        }
        let Some(key) = key(event, false) else {
            return;
        };
        let shown = self.shown_rows();
        if shown.is_empty() {
            return;
        }
        let position = self
            .cursor_row()
            .and_then(|row| shown.iter().position(|&index| index == row));
        let target = match (key, position) {
            (Key::Previous, Some(at)) => Some(at.saturating_sub(1)),
            (Key::Next, Some(at)) => Some((at + 1).min(shown.len() - 1)),
            (Key::Previous | Key::Next, None) | (Key::First, _) => Some(0),
            (Key::Last, _) => Some(shown.len() - 1),
            (Key::Open, _) => {
                self.select_latest(shown[position.unwrap_or(0)], cx);
                None
            }
            (Key::Toggle, _) => {
                self.toggle_result(shown[position.unwrap_or(0)], cx);
                None
            }
        };
        if let Some(at) = target {
            // Unloaded rows are fetched as the list scrolls to them.
            self.scroll
                .scroll_to_item(at, gpui::ScrollStrategy::Nearest);
            self.zones.cursor = Some(shown[at]);
            if self.rows.get(shown[at]).is_some() {
                self.select(shown[at], cx);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn tabs_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.zones.tabs.is_focused(window) {
            return;
        }
        let Some(key) = key(event, true) else {
            return;
        };
        let all = self.tabs();
        let at = all
            .iter()
            .position(|tab| *tab == self.shown_tab())
            .unwrap_or(0);
        let next = match key {
            Key::Previous => at.saturating_sub(1),
            Key::Next => (at + 1).min(all.len() - 1),
            Key::First => 0,
            Key::Last => all.len() - 1,
            Key::Open | Key::Toggle => at,
        };
        self.set_tab(all[next], cx);
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn versions_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.zones.versions.is_focused(window) || self.working {
            return;
        }
        let Some(key) = key(event, false) else {
            return;
        };
        let Some(versions) = self.description.as_ref().map(|d| d.versions.clone()) else {
            return;
        };
        let count = versions.len().min(details::LISTED_VERSIONS);
        if count == 0 {
            return;
        }
        let at = versions
            .iter()
            .take(count)
            .position(|release| Some(&release.id) == self.version.as_ref());
        let next = match (key, at) {
            (Key::Previous, Some(at)) => at.saturating_sub(1),
            (Key::Next, Some(at)) => (at + 1).min(count - 1),
            (Key::Previous | Key::Next | Key::First, _) => 0,
            (Key::Last, _) => count - 1,
            // Space/Enter select the chosen version for download, like the button.
            (Key::Open | Key::Toggle, _) => {
                self.toggle_selection(cx);
                cx.stop_propagation();
                return;
            }
        };
        self.choose_version(versions[next].id.clone(), cx);
        self.zones.readme.scroll_to_item(next);
        cx.stop_propagation();
        cx.notify();
    }
}
