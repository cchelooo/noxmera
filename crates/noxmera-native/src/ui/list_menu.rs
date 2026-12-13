//! The right-click menu every list shares. Like Prism, each page lists its
//! own actions (the same ones as its side panel, in the same order), disabled
//! when they do not apply to the selection; this module only draws them, compact
//! and with the keyboard shortcut on the right. Ctrl+C, Ctrl+V and F2 run the
//! same actions from the keyboard (`list_search::{CopySelection, PasteFiles,
//! RenameSelection}`).
use crate::{theme, ui::button::control};
use gpui::{
    Anchor, Context, Deferred, FocusHandle, InteractiveElement, ParentElement, Pixels, Point, Role,
    SharedString, Styled, Window, anchored, deferred, div, prelude::*, px, rgb,
};
use std::rc::Rc;

/// What the keyboard and the menus ask a list to do. Each list maps its own
/// actions beyond the shared ones to `Extra(n)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListAction {
    Open,
    OpenFolder,
    Rename,
    Copy,
    Paste,
    Delete,
    Extra(usize),
}

/// Which shared actions a list can run right now (keyboard and menu checks).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Available {
    pub open: bool,
    pub open_folder: bool,
    pub rename: bool,
    pub copy: bool,
    pub paste: bool,
    pub delete: bool,
}
impl Available {
    pub(crate) fn allows(&self, action: ListAction) -> bool {
        match action {
            ListAction::Open => self.open,
            ListAction::OpenFolder => self.open_folder,
            ListAction::Rename => self.rename,
            ListAction::Copy => self.copy,
            ListAction::Paste => self.paste,
            ListAction::Delete => self.delete,
            ListAction::Extra(_) => true,
        }
    }
}

/// One line of a menu: an action or a separator.
pub(crate) enum Entry {
    Item {
        id: &'static str,
        action: ListAction,
        /// Spanish key for `i18n::text`, or text already in the right language.
        label: SharedString,
        shortcut: Option<&'static str>,
        enabled: bool,
        danger: bool,
    },
    Separator,
}
impl Entry {
    pub(crate) fn item(
        id: &'static str,
        action: ListAction,
        label: impl Into<SharedString>,
        enabled: bool,
    ) -> Self {
        Entry::Item {
            id,
            action,
            label: label.into(),
            shortcut: None,
            enabled,
            danger: false,
        }
    }
    /// The keyboard shortcut shown on the right, in grey.
    pub(crate) fn shortcut(mut self, keys: &'static str) -> Self {
        if let Entry::Item { shortcut, .. } = &mut self {
            *shortcut = Some(keys);
        }
        self
    }
    /// Drawn in the danger colour (Delete).
    pub(crate) fn danger(mut self) -> Self {
        if let Entry::Item { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
    /// Copy, Paste, Rename, Delete and Open folder with their usual label, id
    /// and shortcut, so every page writes them the same way.
    pub(crate) fn copy(enabled: bool) -> Self {
        Self::item("list-menu-copy", ListAction::Copy, "Copy", enabled).shortcut("Ctrl+C")
    }
    pub(crate) fn paste(enabled: bool) -> Self {
        Self::item("list-menu-paste", ListAction::Paste, "Paste", enabled).shortcut("Ctrl+V")
    }
    pub(crate) fn rename(enabled: bool) -> Self {
        Self::item("list-menu-rename", ListAction::Rename, "Renombrar", enabled).shortcut("F2")
    }
    pub(crate) fn delete(enabled: bool) -> Self {
        Self::item("list-menu-delete", ListAction::Delete, "Eliminar", enabled)
            .shortcut("Supr")
            .danger()
    }
    pub(crate) fn open_folder(enabled: bool) -> Self {
        Self::item(
            "list-menu-open-folder",
            ListAction::OpenFolder,
            "Open folder",
            enabled,
        )
    }
}

/// The list a menu stays attached to while it scrolls.
#[derive(Clone)]
enum Follow {
    Fixed,
    Scroll(gpui::ScrollHandle),
    Cards(gpui::ListState),
}
impl Follow {
    fn offset(&self) -> Point<Pixels> {
        match self {
            Follow::Fixed => Point::default(),
            Follow::Scroll(handle) => handle.offset(),
            Follow::Cards(list) => list.scroll_px_offset_for_scrollbar(),
        }
    }
    fn viewport(&self) -> Option<gpui::Bounds<Pixels>> {
        let bounds = match self {
            Follow::Fixed => return None,
            Follow::Scroll(handle) => handle.bounds(),
            Follow::Cards(list) => list.viewport_bounds(),
        };
        (bounds.size.height > px(0.)).then_some(bounds)
    }
}

/// Where the open menu sits; `None` in the list means closed. A menu opened on
/// a row moves with the list when it scrolls and goes away once that row (the
/// point that was clicked) leaves the visible part of the list.
#[derive(Clone)]
pub(crate) struct ListMenu {
    position: Point<Pixels>,
    follow: Follow,
    opened: Point<Pixels>,
}
impl ListMenu {
    /// A menu that does not follow any list.
    pub(crate) fn at(position: Point<Pixels>) -> Self {
        Self {
            position,
            follow: Follow::Fixed,
            opened: Point::default(),
        }
    }
    /// Attached to a `uniform_list` row.
    pub(crate) fn on_list(position: Point<Pixels>, list: &gpui::UniformListScrollHandle) -> Self {
        let handle = list.0.borrow().base_handle.clone();
        let opened = handle.offset();
        Self {
            position,
            follow: Follow::Scroll(handle),
            opened,
        }
    }
    /// Attached to a row of a `list` (the instance library).
    pub(crate) fn on_cards(position: Point<Pixels>, list: &gpui::ListState) -> Self {
        let opened = list.scroll_px_offset_for_scrollbar();
        Self {
            position,
            follow: Follow::Cards(list.clone()),
            opened,
        }
    }
    /// Where the menu is drawn now, or `None` once its row scrolled out of view.
    pub(crate) fn placed(&self) -> Option<Point<Pixels>> {
        let position = self.position + (self.follow.offset() - self.opened);
        match self.follow.viewport() {
            Some(view) if position.y < view.top() || position.y > view.bottom() => None,
            _ => Some(position),
        }
    }
    /// Closes a list's open menu once its row has scrolled out of view; call
    /// it at the start of the list's `render`. `anchor` finds the `ListMenu`.
    pub(crate) fn close_if_gone<T>(menu: &mut Option<T>, anchor: impl Fn(&T) -> &Self) {
        if menu
            .as_ref()
            .is_some_and(|menu| anchor(menu).placed().is_none())
        {
            *menu = None;
        }
    }
}

const ROW_HEIGHT: f32 = 26.;
const WIDTH: f32 = 200.;

/// The menu, drawn on top of the window where its row is now (nothing once the
/// row left the view). `run` receives the chosen action and closes the menu
/// itself; Escape and a click outside call `close`.
pub(crate) fn render<V: 'static>(
    menu: ListMenu,
    focus: &FocusHandle,
    entries: Vec<Entry>,
    aria_label: SharedString,
    run: impl Fn(&mut V, ListAction, &mut Window, &mut Context<V>) + 'static,
    close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> Option<Deferred> {
    let position = menu.placed()?;
    let p = theme::palette(cx);
    let run = Rc::new(run);
    let close = Rc::new(close);
    let english = crate::i18n::is_english(cx);
    let mut panel = div()
        .id("list-context-menu")
        .debug_selector(|| "list-context-menu".into())
        .role(Role::Menu)
        .aria_label(aria_label)
        .track_focus(focus)
        .occlude()
        .w(px(WIDTH))
        .p_1()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.elevated))
        .flex()
        .flex_col()
        .on_mouse_down_out(cx.listener({
            let close = close.clone();
            move |this, _, window, cx| close(this, window, cx)
        }))
        .on_key_down(cx.listener({
            let close = close.clone();
            move |this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    close(this, window, cx);
                    cx.stop_propagation();
                }
            }
        }));
    for entry in entries {
        match entry {
            Entry::Separator => {
                panel = panel.child(div().h(px(1.)).my_1().mx_1().bg(rgb(p.border)));
            }
            Entry::Item {
                id,
                action,
                label,
                shortcut,
                enabled,
                danger,
            } => {
                let run = run.clone();
                let label = crate::i18n::text(cx, label.as_ref());
                let color = match (enabled, danger) {
                    (false, _) => p.muted,
                    (true, true) => p.danger,
                    (true, false) => p.text,
                };
                let keys = shortcut.map(|keys| match (keys, english) {
                    ("Supr", true) => "Del",
                    (keys, _) => keys,
                });
                panel = panel.child(
                    control(
                        id,
                        label.clone(),
                        !enabled,
                        move |this: &mut V, window, cx| run(this, action, window, cx),
                        cx,
                    )
                    .debug_selector(move || id.to_owned())
                    .role(Role::MenuItem)
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .border_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .text_size(crate::ui::typography::text(
                        crate::ui::typography::COMPACT_SIZE,
                    ))
                    .text_color(rgb(color))
                    .child(div().min_w_0().truncate().child(label))
                    .children(
                        keys.map(|keys| div().flex_shrink_0().text_color(rgb(p.muted)).child(keys)),
                    ),
                );
            }
        }
    }
    Some(
        deferred(
            anchored()
                .anchor(Anchor::TopLeft)
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .priority(2),
    )
}
