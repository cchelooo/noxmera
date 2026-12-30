//! Keyboard navigation of the main window by zones: Tab moves between the
//! sidebar, the instance cards and the bottom bar; arrows (or h/j/k/l) move
//! inside a zone and Enter or Space activates. Buttons inside a zone are not tab
//! stops, so Tab never walks through them one by one.
use super::{
    Launcher, Screen, Shortcut,
    instance_groups::{cards_width, metrics, vertical_columns},
};
use gpui::{Context, KeyDownEvent, Window, px};
use noxmera_core::launcher_settings::LibraryLayout;
use noxmera_core::mod_catalog::Provider;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NavItem {
    Instances,
    Skins,
    Catalog(Provider),
    Global,
    Import,
    Sync,
    /// Row of the Recents list (index into `library_indices`).
    Recent(usize),
    Account,
    Settings,
}

/// Arrow-like moves, with the vim keys for people who prefer them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
    Activate,
    Menu,
}
fn movement(event: &KeyDownEvent) -> Option<Move> {
    let keystroke = &event.keystroke;
    let modifiers = keystroke.modifiers;
    if modifiers.shift && keystroke.key == "f10" {
        return Some(Move::Menu);
    }
    if modifiers.modified() {
        return None;
    }
    Some(match keystroke.key.as_str() {
        "up" | "k" => Move::Up,
        "down" | "j" => Move::Down,
        "left" | "h" => Move::Left,
        "right" | "l" => Move::Right,
        "home" => Move::First,
        "end" => Move::Last,
        "enter" | "space" => Move::Activate,
        "menu" => Move::Menu,
        _ => return None,
    })
}

/// Child index of a section entry inside the navigation (headers included;
/// other platforms draw the logo first). Must follow `Launcher::render`.
fn nav_child(item: NavItem) -> Option<usize> {
    let index = match item {
        NavItem::Instances => 1,
        NavItem::Skins => 2,
        NavItem::Catalog(Provider::Modrinth) => 4,
        NavItem::Catalog(Provider::CurseForge) => 5,
        NavItem::Global => 7,
        NavItem::Import => 9,
        NavItem::Sync => 10,
        NavItem::Recent(_) | NavItem::Account | NavItem::Settings => return None,
    };
    Some(index + usize::from(!crate::platform::OWN_TITLEBAR))
}

impl Launcher {
    pub(super) fn nav_items(&self) -> Vec<NavItem> {
        let mut items = vec![
            NavItem::Instances,
            NavItem::Skins,
            NavItem::Catalog(Provider::Modrinth),
            NavItem::Catalog(Provider::CurseForge),
            NavItem::Global,
            NavItem::Import,
            NavItem::Sync,
        ];
        items.extend((0..self.library_indices.len()).map(NavItem::Recent));
        items.extend([NavItem::Account, NavItem::Settings]);
        items
    }
    /// Whether `item` shows the keyboard ring (the sidebar has focus and its
    /// cursor is there).
    pub(super) fn nav_ring(&self, item: NavItem, window: &Window) -> bool {
        crate::ui::keyboard_focused(&self.nav_focus, window)
            && self.nav_items().get(self.nav_cursor).copied() == Some(item)
    }
    pub(super) fn nav_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.nav_focus.is_focused(window) {
            return;
        }
        let Some(movement) = movement(event) else {
            return;
        };
        let items = self.nav_items();
        let last = items.len().saturating_sub(1);
        self.nav_cursor = self.nav_cursor.min(last);
        match movement {
            Move::Up | Move::Left => self.nav_cursor = self.nav_cursor.saturating_sub(1),
            Move::Down | Move::Right => self.nav_cursor = (self.nav_cursor + 1).min(last),
            Move::First => self.nav_cursor = 0,
            Move::Last => self.nav_cursor = last,
            Move::Activate => {
                if let Some(item) = items.get(self.nav_cursor).copied() {
                    self.activate_nav(item, window, cx);
                }
            }
            Move::Menu => {
                if let Some(NavItem::Recent(index)) = items.get(self.nav_cursor).copied()
                    && let Some(name) = self.recent_name(index)
                {
                    let center = window.viewport_size().center();
                    let menu = crate::ui::list_menu::ListMenu::at(center);
                    self.open_menu(name, super::MenuOn::Recent, menu, window, cx);
                }
            }
        }
        match items.get(self.nav_cursor) {
            Some(NavItem::Recent(index)) => self
                .scroll
                .scroll_to_item(*index, gpui::ScrollStrategy::Nearest),
            // Short windows scroll the navigation: keep the entry in view.
            Some(item) => {
                if let Some(child) = nav_child(*item) {
                    self.nav_scroll.scroll_to_item(child);
                }
            }
            None => {}
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn recent_name(&self, index: usize) -> Option<String> {
        self.library_indices
            .get(index)
            .and_then(|&index| self.page.instances.get(index))
            .map(|instance| instance.name.clone())
    }
    /// Same rules as clicking the sidebar entry.
    pub(super) fn activate_nav(
        &mut self,
        item: NavItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match item {
            NavItem::Instances => self.shortcut(Shortcut::Instances, window, cx),
            NavItem::Skins => self.shortcut(Shortcut::Skins, window, cx),
            NavItem::Catalog(provider) => self.shortcut(Shortcut::Catalog(provider), window, cx),
            NavItem::Global => self.shortcut(Shortcut::Global, window, cx),
            NavItem::Import => self.shortcut(Shortcut::Import, window, cx),
            NavItem::Sync => self.shortcut(Shortcut::Sync, window, cx),
            NavItem::Settings => self.shortcut(Shortcut::Settings, window, cx),
            NavItem::Account if self.creation.is_none() => self.open_account(cx),
            NavItem::Recent(index) if !self.busy && self.creation.is_none() => {
                if let Some(name) = self.recent_name(index) {
                    self.launch(name, cx);
                }
            }
            _ => {}
        }
    }

    /// Visible cards in order: (group index, column) of the keyboard cursor.
    fn card_position(&self, name: &str) -> Option<(usize, usize)> {
        self.groups.iter().enumerate().find_map(|(group, g)| {
            if self.collapsed_groups.contains(&g.name) {
                return None;
            }
            g.indices
                .iter()
                .position(|&index| self.page.instances[index].name == name)
                .map(|column| (group, column))
        })
    }
    fn first_card(&self) -> Option<String> {
        self.groups
            .iter()
            .filter(|g| !self.collapsed_groups.contains(&g.name))
            .find_map(|g| g.indices.first())
            .map(|&index| self.page.instances[index].name.clone())
    }
    /// The keyboard cursor's card, if it still exists and is visible.
    pub(super) fn card_cursor_name(&self) -> Option<String> {
        self.card_cursor
            .clone()
            .filter(|name| self.card_position(name).is_some())
    }
    pub(super) fn card_ring(&self, name: &str, window: &Window) -> bool {
        crate::ui::keyboard_focused(&self.cards_focus, window)
            && self
                .card_cursor_name()
                .as_deref()
                .or(self.first_card().as_deref())
                == Some(name)
    }
    pub(super) fn cards_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.cards_focus.is_focused(window) || !matches!(self.screen, Screen::Instances) {
            return;
        }
        let Some(movement) = movement(event) else {
            return;
        };
        let Some(current) = self.card_cursor_name().or_else(|| self.first_card()) else {
            return;
        };
        let Some((group, column)) = self.card_position(&current) else {
            return;
        };
        let visible: Vec<usize> = (0..self.groups.len())
            .filter(|&g| !self.collapsed_groups.contains(&self.groups[g].name))
            .collect();
        let row = visible.iter().position(|&g| g == group).unwrap_or(0);
        let len = self.groups[group].indices.len();
        // Vertical layout: ↑↓ move a row inside the group, then to the next group.
        if self.library.layout == LibraryLayout::Vertical
            && matches!(movement, Move::Up | Move::Down)
        {
            let columns = vertical_columns(
                cards_width(window, self.library.card_size),
                self.library.card_size,
            );
            let target = match movement {
                Move::Up if column >= columns => Some((group, column - columns)),
                Move::Up => row.checked_sub(1).and_then(|r| visible.get(r)).map(|&g| {
                    let count = self.groups[g].indices.len();
                    let last_row = (count - 1) / columns * columns;
                    (g, (last_row + column % columns).min(count - 1))
                }),
                _ if column + columns < len => Some((group, column + columns)),
                // On the last row: the next group keeps the column.
                _ if column / columns < (len - 1) / columns => Some((group, len - 1)),
                _ => visible
                    .get(row + 1)
                    .map(|&g| (g, (column % columns).min(self.groups[g].indices.len() - 1))),
            };
            if let Some((group, column)) = target {
                let index = self.groups[group].indices[column];
                self.card_cursor = Some(self.page.instances[index].name.clone());
                self.reveal_card(group, column, window);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let target = match movement {
            Move::Left => Some((group, column.saturating_sub(1))),
            Move::Right => Some((group, (column + 1).min(len.saturating_sub(1)))),
            Move::First => Some((group, 0)),
            Move::Last => Some((group, len.saturating_sub(1))),
            Move::Up => row
                .checked_sub(1)
                .and_then(|r| visible.get(r))
                .map(|&g| (g, column.min(self.groups[g].indices.len() - 1))),
            Move::Down => visible
                .get(row + 1)
                .map(|&g| (g, column.min(self.groups[g].indices.len() - 1))),
            Move::Activate => {
                if !self.busy && self.creation.is_none() {
                    self.launch(current.clone(), cx);
                }
                None
            }
            Move::Menu => {
                let center = window.viewport_size().center();
                let menu = crate::ui::list_menu::ListMenu::at(center);
                self.open_menu(current.clone(), super::MenuOn::Card, menu, window, cx);
                None
            }
        };
        if let Some((group, column)) = target {
            let index = self.groups[group].indices[column];
            self.card_cursor = Some(self.page.instances[index].name.clone());
            self.reveal_card(group, column, window);
        }
        cx.stop_propagation();
        cx.notify();
    }
    /// Scroll the group's row and the group list so the cursor's card shows.
    fn reveal_card(&mut self, group: usize, column: usize, window: &Window) {
        self.cards_scroll.scroll_to_reveal_item(group);
        let name = &self.groups[group].name;
        let Some(handle) = self.group_scroll.get(name) else {
            return;
        };
        if self.library.layout == LibraryLayout::Vertical {
            return;
        }
        // Same width as `render_instances`.
        let (card, step, _) = metrics(self.library.card_size);
        let width = cards_width(window, self.library.card_size);
        let left = px(column as f32 * step);
        let mut offset = handle.offset();
        if left + offset.x < px(0.) {
            offset.x = -left;
        } else if left + px(card) + offset.x > width {
            offset.x = width - left - px(card);
        }
        handle.set_offset(offset);
    }
}
