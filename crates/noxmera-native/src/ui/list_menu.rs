//! The right-click menu every list shares. Like Prism, each page lists its
//! own actions (the same ones as its side panel, in the same order), disabled
//! when they do not apply to the selection; this module only draws them, compact
//! and with the keyboard shortcut on the right. Ctrl+C, Ctrl+V and F2 run the
//! same actions from the keyboard (`list_search::{CopySelection, PasteFiles,
//! RenameSelection}`).
use crate::{
    theme,
    ui::{button::control, motion},
};
use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Deferred, Element, ElementId, FocusHandle, Global,
    GlobalElementId, InspectorElementId, InteractiveElement, LayoutId, MouseButton, MouseDownEvent,
    ParentElement, Pixels, PlatformInput, Point, Role, SharedString, Style, Styled, Window,
    WindowId, anchored, deferred, div, prelude::*, px, rgb,
};
use std::{
    collections::HashMap,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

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
    /// Tells one menu from the next, even on the same spot, and how much of it shows.
    turn: u64,
    shown: motion::Shown,
}
impl ListMenu {
    fn new(position: Point<Pixels>, follow: Follow, opened: Point<Pixels>) -> Self {
        static TURNS: AtomicU64 = AtomicU64::new(0);
        Self {
            position,
            follow,
            opened,
            turn: TURNS.fetch_add(1, Ordering::Relaxed),
            shown: Default::default(),
        }
    }
    /// A menu that does not follow any list.
    pub(crate) fn at(position: Point<Pixels>) -> Self {
        Self::new(position, Follow::Fixed, Point::default())
    }
    /// Attached to a `uniform_list` row.
    pub(crate) fn on_list(position: Point<Pixels>, list: &gpui::UniformListScrollHandle) -> Self {
        let handle = list.0.borrow().base_handle.clone();
        let opened = handle.offset();
        Self::new(position, Follow::Scroll(handle), opened)
    }
    /// Attached to a row of a `list` (the instance library).
    pub(crate) fn on_cards(position: Point<Pixels>, list: &gpui::ListState) -> Self {
        let opened = list.scroll_px_offset_for_scrollbar();
        Self::new(position, Follow::Cards(list.clone()), opened)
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
    let mut lines = Vec::with_capacity(entries.len());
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
        .map(|panel| surface(panel, cx))
        .on_mouse_down_out(cx.listener({
            let close = close.clone();
            move |this, _, window, cx| close(this, window, cx)
        }))
        // A right click over the open menu is for what it covers: it opens the next one there.
        .on_mouse_down(
            MouseButton::Right,
            cx.listener({
                let close = close.clone();
                move |this, event: &MouseDownEvent, window, cx| {
                    close(this, window, cx);
                    cx.stop_propagation();
                    let event = event.clone();
                    // Once a frame without the menu is on screen.
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            // The real release already went by: without one, what is
                            // under the pointer would stay pressed.
                            let release = gpui::MouseUpEvent {
                                button: event.button,
                                position: event.position,
                                modifiers: event.modifiers,
                                click_count: event.click_count,
                            };
                            window.dispatch_event(PlatformInput::MouseDown(event), cx);
                            window.dispatch_event(PlatformInput::MouseUp(release), cx);
                        });
                    });
                }
            }),
        )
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
                panel = panel.child(separator(cx));
                lines.push(None);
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
                let line = Line { label, keys, color };
                panel = panel.child(
                    line.draw(
                        control(
                            id,
                            line.label.clone(),
                            !enabled,
                            move |this: &mut V, window, cx| run(this, action, window, cx),
                            cx,
                        )
                        .debug_selector(move || id.to_owned())
                        .role(Role::MenuItem),
                        cx,
                    ),
                );
                lines.push(Some(line));
            }
        }
    }
    if motion::on(cx) {
        let (shown, lines) = (menu.shown.clone(), Rc::from(lines));
        panel = panel.child(
            gpui::canvas(
                move |_, window, cx| Closing::note(position, lines, shown, window, cx),
                |_, _, _, _| (),
            )
            .absolute(),
        );
    }
    let panel = motion::appear_noting(("menu-opening", menu.turn), panel, menu.shown.clone(), cx);
    Some(deferred(placed(position, panel)).priority(2))
}

/// What an entry looks like, open or closing.
struct Line {
    label: SharedString,
    keys: Option<&'static str>,
    color: u32,
}
impl Line {
    fn draw<E: Styled + ParentElement>(&self, row: E, cx: &App) -> E {
        let muted = rgb(theme::palette(cx).muted);
        row.w_full()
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
            .text_color(rgb(self.color))
            .child(div().min_w_0().truncate().child(self.label.clone()))
            .children(
                self.keys
                    .map(|keys| div().flex_shrink_0().text_color(muted).child(keys)),
            )
    }
}
fn surface<E: Styled>(panel: E, cx: &App) -> E {
    let p = theme::palette(cx);
    panel
        .w(px(WIDTH))
        .p_1()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.elevated))
        .flex()
        .flex_col()
}
fn separator(cx: &App) -> gpui::Div {
    let border = rgb(theme::palette(cx).border);
    div().h(px(1.)).my_1().mx_1().bg(border)
}
fn placed(position: Point<Pixels>, panel: impl IntoElement) -> gpui::Anchored {
    anchored()
        .anchor(Anchor::TopLeft)
        .position(position)
        .snap_to_window_with_margin(px(8.))
        .child(panel)
}

/// The menus of each window as last drawn. Their list stops drawing them the moment they
/// close, so [`closing`] draws them again, without their actions, while they fade out.
#[derive(Default)]
struct Closing(HashMap<WindowId, Vec<Shown>>);
impl Global for Closing {}
struct Shown {
    position: Point<Pixels>,
    lines: Rc<[Option<Line>]>,
    /// Its list drew it in this frame.
    open: bool,
    shown: motion::Shown,
    leaving: Option<motion::Leaving>,
}
impl Closing {
    fn note(
        position: Point<Pixels>,
        lines: Rc<[Option<Line>]>,
        shown: motion::Shown,
        window: &Window,
        cx: &mut App,
    ) {
        let menus = cx.default_global::<Self>().0.entry(window_id(window));
        let menus = menus.or_default();
        // One menu at a time: what is left of another would hide this one's fade.
        menus.clear();
        menus.push(Shown {
            position,
            lines,
            open: true,
            shown,
            leaving: None,
        });
    }
}
fn window_id(window: &Window) -> WindowId {
    window.window_handle().window_id()
}
/// A window closed, with whatever menu it had.
pub(super) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Closing>().0.remove(&window);
}

/// The menus of this window that are fading out. Each window with lists adds it to its root.
pub(crate) fn closing(cx: &App) -> Option<Deferred> {
    // After the menus (2), so it knows which ones are still open.
    motion::on(cx).then(|| deferred(Ghosts(Vec::new())).priority(3))
}
struct Ghosts(Vec<AnyElement>);
impl Element for Ghosts {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: gpui::Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let Some(menus) = cx.default_global::<Closing>().0.get_mut(&window_id(window)) else {
            return;
        };
        let mut gone = Vec::new();
        menus.retain_mut(|menu| {
            if std::mem::take(&mut menu.open) {
                return true;
            }
            let leaving = menu
                .leaving
                .get_or_insert_with(|| motion::Leaving::from(&menu.shown));
            let left = leaving.left(now);
            gone.extend(left.map(|left| (left, menu.position, menu.lines.clone())));
            left.is_some()
        });
        for (left, position, lines) in gone {
            let rows = lines.iter().map(|line| match line {
                Some(line) => line.draw(div(), cx),
                None => separator(cx),
            });
            let panel = surface(div(), cx).opacity(left).children(rows);
            let mut ghost = placed(position, panel).into_any_element();
            ghost.prepaint_as_root(Point::default(), window.viewport_size().into(), window, cx);
            self.0.push(ghost);
            window.request_animation_frame();
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for ghost in &mut self.0 {
            ghost.paint(window, cx);
        }
    }
}
