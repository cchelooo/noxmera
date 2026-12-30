//! Server list editor. All mutations are explicit, reserved and checked against the loaded snapshot.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, control},
    ui::input::TextInput,
    ui::list_menu::{Available, Entry, ListAction, ListMenu},
    ui::list_search::{DeleteSelection, FocusSearch, Search, SelectAll},
};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Render, Task, UniformListScrollHandle,
    Window, div, prelude::*, px, rgb,
};
use noxmera_core::{
    InstanceStore,
    game::GameLauncher,
    servers::{Change, ServerDocument, ServerEntry, ServerStore},
};
pub enum ServerEvent {
    Join(String),
}
#[derive(Clone)]
enum Dialog {
    Edit {
        index: Option<usize>,
        name: Entity<TextInput>,
        address: Entity<TextInput>,
    },
}
pub struct Servers {
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    store: ServerStore,
    game: GameLauncher,
    instance: String,
    document: Option<ServerDocument>,
    rows: Vec<ServerEntry>,
    search: Search,
    /// Rows leaving and coming back after a search.
    sift: crate::ui::sift::Sift<(ServerEntry, usize)>,
    shared_search: bool,
    _search_subscription: gpui::Subscription,
    filtered: Vec<usize>,
    selection: std::collections::BTreeSet<usize>,
    anchor: Option<usize>,
    selected: Option<usize>,
    select_after: Option<usize>,
    dialog: Option<Dialog>,
    leaving: crate::ui::closing::Closing<Dialog>,
    restore_focus: bool,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// The rows are one tab stop; arrows move `cursor` (`list_keys`).
    rows_focus: FocusHandle,
    /// Keyboard zones: the buttons below the list (after the search in the Tab
    /// order) and the ones above it.
    buttons_focus: FocusHandle,
    top_focus: FocusHandle,
    cursor: Option<usize>,
    menu: Option<ListMenu>,
    menu_focus: FocusHandle,
}
impl EventEmitter<ServerEvent> for Servers {}
impl Servers {
    pub fn with_shared_search(mut self) -> Self {
        self.shared_search = true;
        self
    }
    pub fn footer_search(&self) -> Option<gpui::Entity<crate::ui::input::TextInput>> {
        (self.shared_search).then(|| self.search.input.clone())
    }

    pub fn new(
        instances: InstanceStore,
        instance: String,
        game: GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = Search::new(cx);
        let search_subscription = cx.observe(&search.input, |this: &mut Self, _, cx| {
            if this.search.changed(cx) {
                this.search_rows(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            store: ServerStore::new(instances, instance.clone()),
            game,
            instance,
            document: None,
            rows: vec![],
            search,
            sift: Default::default(),
            shared_search: false,
            _search_subscription: search_subscription,
            filtered: vec![],
            selection: Default::default(),
            anchor: None,
            selected: None,
            select_after: None,
            dialog: None,
            leaving: Default::default(),
            restore_focus: false,
            busy: false,
            message: None,
            task: None,
            scroll: UniformListScrollHandle::new(),
            rows_focus: cx.focus_handle().tab_stop(true),
            buttons_focus: cx.focus_handle(),
            top_focus: cx.focus_handle(),
            cursor: None,
            menu: None,
            menu_focus: cx.focus_handle(),
        };
        this.refresh(cx);
        this
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        self.select_after = None;
        // A re-read keeps the list and buttons as they are; an unchanged
        // servers.dat leaves everything untouched (no flicker on the tab).
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move { store.load() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.busy || this.dialog.is_some() {
                    return;
                }
                match result {
                    Ok(document) if this.document.is_some() && document.entries() == this.rows => {}
                    Ok(document) => this.loaded(document),
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }));
    }
    fn loaded(&mut self, document: ServerDocument) {
        self.rows = document.entries();
        self.document = Some(document);
        self.selected = self
            .select_after
            .take()
            .and_then(|index| self.rows.iter().position(|r| r.index == index));
        self.selection.clear();
        if let Some(row) = self.selected() {
            self.selection.insert(row.index);
        }
        self.anchor = None;
        self.filter(false);
        self.dialog = None;
        self.restore_focus = true;
    }
    fn job(
        &mut self,
        work: impl FnOnce() -> Result<ServerDocument, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        let task = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(document) => this.loaded(document),
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn selected(&self) -> Option<&ServerEntry> {
        if self.selection.len() > 1 {
            return None;
        }
        self.selected
            .and_then(|i| self.rows.get(i))
            .filter(|entry| self.selection.is_empty() || self.selection.contains(&entry.index))
    }
    /// A server of the list; `i` is its place among all of them.
    fn row_view(
        &self,
        i: usize,
        row: &ServerEntry,
        ring: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = theme::palette(cx);
        control(
            ("server-row", i),
            format!("{} | {}", row.name, row.address),
            self.busy || self.dialog.is_some(),
            move |this, window, cx| {
                this.select(i, window.modifiers(), cx);
            },
            cx,
        )
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_menu(i, event.position, window, cx);
                cx.stop_propagation();
            }),
        )
        .w_full()
        .h(px(ROW))
        .px_3()
        .py_2()
        .flex()
        .flex_col()
        .justify_center()
        .gap_1()
        .border_0()
        .border_b_1()
        .border_color(rgb(p.border))
        .tab_stop(false)
        .when(ring, |row| row.border_1().border_color(rgb(p.focus)))
        .map(|view| {
            let chosen = self.selection.contains(&row.index);
            crate::ui::motion::row(view, &row_key(row), chosen, p.background, cx)
        })
        .child(
            div()
                .w_full()
                .text_size(crate::ui::typography::sm())
                .text_ellipsis()
                .overflow_hidden()
                .child(row.name.clone()),
        )
        .child(
            div()
                .w_full()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .text_ellipsis()
                .overflow_hidden()
                .child(row.address.clone()),
        )
        .into_any_element()
    }
    fn keyed(&self) -> impl Iterator<Item = (String, (ServerEntry, usize))> + '_ {
        let rows = self.filtered.iter().map(|&i| (&self.rows[i], i));
        rows.map(|(row, i)| (row_key(row), (row.clone(), i)))
    }
    /// Answers a search: the servers it leaves out go and the ones that stay close the gap.
    fn search_rows(&mut self, cx: &gpui::App) {
        use crate::ui::sift::{Layout, View};
        let view = View::of(&self.scroll);
        let old: Vec<_> = self.keyed().collect();
        let scroll = self.scroll.clone();
        self.filter(true);
        View::rewind(&scroll);
        self.scroll = scroll;
        let new = self.keyed().map(|(key, _)| key).collect();
        self.sift
            .turn(Layout::rows(ROW), (view, old), (view.top(), new), cx);
    }
    fn filter(&mut self, clear: bool) {
        let query = noxmera_core::search::Query::new(&self.search.query);
        self.filtered = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| query.matches(&[&row.name, &row.address]))
            .map(|(i, _)| i)
            .collect();
        if clear {
            self.selected = None;
            self.selection.clear();
            self.anchor = None;
        } else if self.selected.is_some_and(|i| !self.filtered.contains(&i)) {
            self.selected = None;
            self.selection.clear();
        }
        self.scroll = UniformListScrollHandle::new();
    }
    /// Arrows move the selection over the filtered rows (Shift extends it).
    fn rows_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_keys::{list_key, step};
        if !self.rows_focus.is_focused(window) || self.busy || self.dialog.is_some() {
            return;
        }
        let Some((key, shift)) = list_key(event) else {
            return;
        };
        let Some(position) = step(self.cursor, self.filtered.len(), key) else {
            return;
        };
        let modifiers = gpui::Modifiers {
            shift,
            ..Default::default()
        };
        self.select(self.filtered[position], modifiers, cx);
        self.cursor = Some(position);
        self.scroll
            .scroll_to_item(position, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
    fn select(&mut self, i: usize, modifiers: gpui::Modifiers, cx: &mut Context<Self>) {
        self.cursor = self.filtered.iter().position(|&row| row == i);
        if self.busy || self.dialog.is_some() || !self.filtered.contains(&i) {
            return;
        }
        if modifiers.shift {
            let position = self
                .filtered
                .iter()
                .position(|index| *index == i)
                .unwrap_or(0);
            let anchor = self
                .anchor
                .and_then(|a| self.filtered.iter().position(|index| *index == a))
                .unwrap_or(position);
            if !modifiers.platform && !modifiers.control {
                self.selection.clear();
            }
            self.selection.extend(
                self.filtered[anchor.min(position)..=anchor.max(position)]
                    .iter()
                    .map(|i| self.rows[*i].index),
            );
        } else {
            let index = self.rows[i].index;
            if modifiers.platform || modifiers.control {
                if !self.selection.remove(&index) {
                    self.selection.insert(index);
                }
            } else {
                self.selection.clear();
                self.selection.insert(index);
            }
            self.anchor = Some(i);
        }
        self.selected = if self.selection.len() == 1 {
            self.rows
                .iter()
                .position(|row| self.selection.contains(&row.index))
        } else {
            None
        };
        self.message = None;
        cx.notify();
    }
    pub(crate) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        self.selection = self.filtered.iter().map(|i| self.rows[*i].index).collect();
        self.selected = if self.filtered.len() == 1 {
            self.filtered.first().copied()
        } else {
            None
        };
        self.anchor = None;
        cx.notify();
    }
    pub(crate) fn delete_selection(
        &mut self,
        _: &DeleteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove(window, cx);
    }
    pub(crate) fn focus_search(
        &mut self,
        _: &FocusSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_none() {
            self.search
                .input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
    }
    fn edit(&mut self, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.document.is_none() {
            return;
        }
        let entry = if add {
            None
        } else {
            let Some(entry) = self.selected().cloned() else {
                return;
            };
            Some(entry)
        };
        let name = cx.new(|cx| TextInput::new(crate::i18n::text(cx, "Server name"), 512, cx));
        let address = cx.new(|cx| TextInput::new("play.example.com:25565", 255, cx));
        if let Some(entry) = &entry {
            name.update(cx, |input, cx| input.set_value(&entry.name, cx));
            address.update(cx, |input, cx| input.set_value(&entry.address, cx));
        }
        self.restore_focus = false;
        self.dialog = Some(Dialog::Edit {
            index: entry.map(|r| r.index),
            name: name.clone(),
            address,
        });
        self.message = None;
        name.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.game.is_active(&self.instance) || self.dialog.is_some() {
            return;
        }
        let indices: Vec<_> = if self.selection.is_empty() {
            self.selected()
                .map(|row| vec![row.index])
                .unwrap_or_default()
        } else {
            self.selection.iter().copied().collect()
        };
        if !indices.is_empty() {
            let name = (indices.len() == 1)
                .then(|| {
                    self.rows
                        .iter()
                        .find(|row| row.index == indices[0])
                        .map(|row| row.name.clone())
                })
                .flatten();
            self.message = None;
            let prompt =
                crate::ui::delete_prompt::confirm(window, name.as_deref(), indices.len(), cx);
            self.task = Some(cx.spawn(async move |this, cx| {
                let answer = prompt.await;
                let _ = this.update(cx, |this, cx| {
                    if answer == Ok(crate::ui::delete_prompt::DELETE) && !this.busy {
                        this.apply(Change::RemoveMany(indices), cx);
                    }
                    cx.notify();
                });
            }));
            cx.notify();
        }
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.dialog = None;
        self.message = None;
        self.restore_focus = true;
        cx.notify();
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        let change = match &self.dialog {
            Some(Dialog::Edit {
                index,
                name,
                address,
            }) => {
                let name = name.read(cx).value();
                let address = address.read(cx).value();
                if let Err(e) = noxmera_core::servers::validate(&name, &address) {
                    self.message = Some(e);
                    cx.notify();
                    return;
                }
                if let Some(index) = index {
                    Change::Edit {
                        index: *index,
                        name,
                        address,
                    }
                } else {
                    Change::Add { name, address }
                }
            }
            None => return,
        };
        self.apply(change, cx);
    }
    fn apply(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else {
            return;
        };
        self.select_after = match &change {
            Change::Edit { index, .. } => Some(*index),
            Change::Move { target, .. } => Some(*target),
            _ => None,
        };
        let store = self.store.clone();
        let game = self.game.clone();
        let name = self.instance.clone();
        self.job(
            move || {
                let _guard = game.reserve_modification(&name)?;
                store.apply(&document, change)
            },
            cx,
        );
    }
    fn move_selected(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(position) = self.selected else {
            return;
        };
        let target = if down {
            position.checked_add(1)
        } else {
            position.checked_sub(1)
        };
        if let Some(target) = target.and_then(|i| self.rows.get(i)) {
            self.apply(
                Change::Move {
                    index: self.rows[position].index,
                    target: target.index,
                },
                cx,
            );
        }
    }
    fn join(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected() else {
            return;
        };
        match noxmera_core::instance_options::server_address(&entry.address) {
            Ok(_) => cx.emit(ServerEvent::Join(entry.address.clone())),
            Err(e) => {
                self.message = Some(e);
                cx.notify();
            }
        }
    }
    fn open_menu(
        &mut self,
        i: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        if let Some(row) = self.rows.get(i)
            && !self.selection.contains(&row.index)
        {
            self.select(i, gpui::Modifiers::default(), cx);
        }
        self.menu = Some(ListMenu::on_list(position, &self.scroll));
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    /// The servers the actions apply to: the selection, or the focused row.
    fn targets(&self) -> Vec<&ServerEntry> {
        if self.selection.is_empty() {
            self.selected().into_iter().collect()
        } else {
            self.rows
                .iter()
                .filter(|row| self.selection.contains(&row.index))
                .collect()
        }
    }
    /// Shared actions (`ui::list_menu`): Rename edits the server, Copy puts the
    /// addresses on the clipboard and Paste adds the copied address.
    pub(crate) fn list_available(&self) -> Available {
        let idle = !self.busy && self.dialog.is_none() && self.document.is_some();
        let free = idle && !self.game.is_active(&self.instance);
        let count = self.targets().len();
        Available {
            open: false,
            open_folder: !self.busy,
            rename: free && count == 1,
            copy: idle && count > 0,
            paste: free,
            delete: free && count > 0,
        }
    }
    /// The side panel's actions, in its order (as Prism does), plus Copy/Paste.
    fn list_entries(&self) -> Vec<Entry> {
        let available = self.list_available();
        let idle = !self.busy && self.dialog.is_none();
        let free = idle && !self.game.is_active(&self.instance);
        let single = self.targets().len() == 1;
        vec![
            Entry::item(
                "list-menu-join",
                ListAction::Extra(0),
                "Join server",
                idle && single,
            ),
            Entry::Separator,
            Entry::item("list-menu-add", ListAction::Extra(3), "Añadir", free),
            Entry::item(
                "list-menu-edit",
                ListAction::Rename,
                "Edit",
                available.rename,
            )
            .shortcut("F2"),
            Entry::copy(available.copy),
            Entry::paste(available.paste),
            Entry::delete(available.delete),
            Entry::Separator,
            Entry::item(
                "list-menu-up",
                ListAction::Extra(1),
                "Move up",
                free && single,
            ),
            Entry::item(
                "list-menu-down",
                ListAction::Extra(2),
                "Move down",
                free && single,
            ),
            Entry::Separator,
            Entry::open_folder(available.open_folder),
        ]
    }
    pub(crate) fn run_list_action(
        &mut self,
        action: ListAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.list_available().allows(action) {
            return;
        }
        match action {
            ListAction::OpenFolder => self.open_folder(cx),
            ListAction::Rename => self.edit(false, window, cx),
            ListAction::Copy => {
                let text = self
                    .targets()
                    .iter()
                    .map(|row| row.address.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                self.message = Some(crate::i18n::text(cx, "Copied").to_string());
            }
            ListAction::Paste => {
                let address = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .map(|text| text.lines().next().unwrap_or_default().trim().to_owned())
                    .filter(|text| !text.is_empty() && text.len() <= 255);
                self.edit(true, window, cx);
                // The Add dialog opens with the copied address; Save validates it.
                if let (
                    Some(address),
                    Some(Dialog::Edit {
                        name,
                        address: field,
                        ..
                    }),
                ) = (address, &self.dialog)
                {
                    name.update(cx, |input, cx| input.set_value(&address, cx));
                    field.update(cx, |input, cx| input.set_value(&address, cx));
                }
            }
            ListAction::Delete => self.remove(window, cx),
            ListAction::Extra(0) => self.join(cx),
            ListAction::Extra(1) => self.move_selected(false, cx),
            ListAction::Extra(2) => self.move_selected(true, cx),
            ListAction::Extra(3) => self.edit(true, window, cx),
            _ => {}
        }
        cx.notify();
    }
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        let menu = self.menu.clone()?;
        crate::ui::list_menu::render(
            menu,
            &self.menu_focus,
            self.list_entries(),
            crate::i18n::text(cx, "Server actions"),
            |this: &mut Self, action, window, cx| {
                this.close_menu(window, cx);
                this.run_list_action(action, window, cx)
            },
            |this: &mut Self, window, cx| this.close_menu(window, cx),
            cx,
        )
    }
    fn open_folder(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            store.folder().and_then(|p| {
                gpui::http_client::Url::from_file_path(p)
                    .map_err(|_| "Could not open instance folder".into())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(url) => cx.open_url(url.as_str()),
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
/// Height of a server in the list.
const ROW: f32 = 68.;
/// What tells a server from the others.
fn row_key(row: &ServerEntry) -> String {
    format!("{} {}", row.index, row.address)
}
impl Focusable for Servers {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Servers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| menu);
        if self.restore_focus {
            self.focus.focus(window, cx);
            self.restore_focus = false;
        }
        let p = theme::palette(cx);
        let locked = self.busy || self.game.is_active(&self.instance);
        let disabled = locked || self.document.is_none() || self.dialog.is_some();
        let selected = self.selected().is_some();
        self.sift.tick(window, cx);
        let gone = self.sift.gone(|(row, i)| self.row_view(*i, row, false, cx));
        let mut root = div()
            .track_focus(&self.focus)
            .key_context("EditorList")
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::delete_selection))
            .on_action(cx.listener(
                |this, _: &crate::ui::list_search::CopySelection, window, cx| {
                    this.run_list_action(crate::ui::list_menu::ListAction::Copy, window, cx)
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::ui::list_search::PasteFiles, window, cx| {
                    this.run_list_action(crate::ui::list_menu::ListAction::Paste, window, cx)
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::ui::list_search::RenameSelection, window, cx| {
                    this.run_list_action(crate::ui::list_menu::ListAction::Rename, window, cx)
                },
            ))
            .on_action(cx.listener(Self::focus_search))
            .tab_group()
            .tab_stop(false)
            .size_full()
            .relative()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.dialog.is_some() && event.keystroke.key == "escape" {
                    this.cancel(cx);
                    cx.stop_propagation();
                }
            }))
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::text(cx, "Servidores")),
                )
            })
            .on_action(cx.listener(|this, _: &crate::CloseWindow, _, cx| {
                if this.dialog.is_some() {
                    this.cancel(cx);
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .child(
                crate::ui::zone::zone(div(), &self.top_focus)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(p.muted))
                            .child(crate::i18n::localized_format!(
                                cx,
                                "{} / {} servers | {} selected",
                                "{} / {} servidores | {} seleccionados",
                                self.filtered.len(),
                                self.rows.len(),
                                self.selection.len()
                            )),
                    )
                    .child(button(
                        "servers-refresh",
                        crate::i18n::text(cx, "Refrescar"),
                        self.busy || self.dialog.is_some(),
                        |this, _, cx| this.refresh(cx),
                        cx,
                    ))
                    .child(button(
                        "servers-folder",
                        crate::i18n::text(cx, "Open folder"),
                        self.dialog.is_some(),
                        |this, _, cx| this.open_folder(cx),
                        cx,
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(div().absolute().inset_0().overflow_hidden().children(gone))
                    .child(
                        gpui::uniform_list(
                            "server-list",
                            self.filtered.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                                range
                                    .map(|position| {
                                        let ring =
                                            crate::ui::keyboard_focused(&this.rows_focus, window)
                                                && this.cursor.unwrap_or(0) == position;
                                        let i = this.filtered[position];
                                        let row = &this.rows[i];
                                        let view = this.row_view(i, row, ring, cx);
                                        this.sift.place(&row_key(row), view)
                                    })
                                    .collect()
                            }),
                        )
                        .flex_1()
                        .min_h_0()
                        .with_tracked_scrollbars(&self.scroll)
                        .track_focus(&self.rows_focus)
                        .on_key_down(cx.listener(
                            |this, event: &gpui::KeyDownEvent, window, cx| {
                                this.rows_key(event, window, cx)
                            },
                        )),
                    ),
            )
            .when(!self.shared_search, |view| {
                view.child(
                    div()
                        .debug_selector(|| "servers-search".into())
                        .w_full()
                        .h(px(crate::ui::button::COMPACT_HEIGHT))
                        .flex_shrink_0()
                        .child(self.search.input.clone()),
                )
            })
            .child(
                crate::ui::zone::zone(div(), &self.buttons_focus)
                    // After the search in the Tab order (group 2; Launch is 3).
                    .tab_group()
                    .tab_index(2)
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(button(
                        "server-add",
                        crate::i18n::text(cx, "Añadir"),
                        disabled,
                        |this, window, cx| this.edit(true, window, cx),
                        cx,
                    ))
                    .child(button(
                        "server-edit",
                        crate::i18n::text(cx, "Edit"),
                        disabled || !selected,
                        |this, window, cx| this.edit(false, window, cx),
                        cx,
                    ))
                    .child(button(
                        "server-remove",
                        crate::i18n::text(cx, "Eliminar"),
                        disabled || (self.selection.is_empty() && !selected),
                        |this, window, cx| this.remove(window, cx),
                        cx,
                    ))
                    .child(button(
                        "server-up",
                        crate::i18n::text(cx, "Move up"),
                        disabled
                            || !self.search.query.trim().is_empty()
                            || self.selected.is_none_or(|i| i == 0),
                        |this, _, cx| this.move_selected(false, cx),
                        cx,
                    ))
                    .child(button(
                        "server-down",
                        crate::i18n::text(cx, "Move down"),
                        disabled
                            || !self.search.query.trim().is_empty()
                            || self.selected.is_none_or(|i| i + 1 >= self.rows.len()),
                        |this, _, cx| this.move_selected(true, cx),
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(crate::ui::button::accent_button(
                        "server-join",
                        crate::i18n::text(cx, "Join server"),
                        locked || !selected || self.dialog.is_some(),
                        |this, _, cx| this.join(cx),
                        cx,
                    )),
            );
        if self.filtered.is_empty() {
            root = root.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::ui::progress::busy_or(
                        self.busy,
                        "servers-loading",
                        crate::i18n::text(
                            cx,
                            if self.busy {
                                "Cargando…"
                            } else if !self.search.query.trim().is_empty() {
                                "Sin resultados"
                            } else {
                                "No saved servers. Add one to get started."
                            },
                        ),
                        cx,
                    )),
            );
        }
        if let Some(message) = &self.message {
            root = root.child(crate::ui::motion::notice(
                message,
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::text(cx, message)),
                cx,
            ));
        }
        let fading =
            crate::ui::closing::begin(self, crate::ui::closing::slot!(dialog, leaving), cx);
        if let Some(dialog) = &self.dialog {
            let (title, body) = match dialog {
                Dialog::Edit {
                    index,
                    name,
                    address,
                } => (
                    crate::i18n::text(
                        cx,
                        if index.is_some() {
                            "Edit server"
                        } else {
                            "Add server"
                        },
                    ),
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(crate::i18n::text(cx, "Server name"))
                        .child(name.clone())
                        .child(crate::i18n::text(cx, "Server address"))
                        .child(address.clone()),
                ),
            };
            root = root.child(
                crate::ui::closing::deferred(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .child(crate::ui::panels::modal_dim(cx))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui::motion::dialog(
                            div()
                                .id("server-dialog")
                                .role(gpui::Role::Dialog)
                                .track_focus(&self.dialog_focus)
                                .tab_group()
                                .w(px(420.))
                                .max_w_full()
                                .max_h(window.viewport_size().height - px(40.))
                                .overflow_y_scroll()
                                .with_scrollbars()
                                .p_5()
                                .bg(rgb(p.panel))
                                .border_1()
                                .border_color(rgb(p.border))
                                .flex()
                                .flex_col()
                                .gap_3()
                                .on_key_down(cx.listener(
                                    |this, event: &gpui::KeyDownEvent, _, cx| {
                                        if event.keystroke.key == "enter" {
                                            this.submit(cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .child(div().text_size(crate::ui::typography::lg()).child(title))
                                .child(body)
                                .children(self.message.as_ref().map(|m| {
                                    div()
                                        .text_size(crate::ui::typography::sm())
                                        .text_color(rgb(p.warning))
                                        .child(crate::i18n::text(cx, m))
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(button(
                                            "server-cancel",
                                            crate::i18n::text(cx, "Cancelar"),
                                            self.busy,
                                            |this, _, cx| this.cancel(cx),
                                            cx,
                                        ))
                                        .child(button(
                                            "server-confirm",
                                            crate::i18n::text(cx, "Guardar"),
                                            self.busy,
                                            |this, _, cx| this.submit(cx),
                                            cx,
                                        )),
                                ),
                            cx,
                        )),
                )
                .with_priority(10),
            );
        }
        crate::ui::closing::end(self, fading);
        root.children(self.render_menu(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn server_search_uses_addresses_and_bulk_selection_keeps_filtered_out_rows(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ServerStore::new(instances.clone(), "test".into());
        let mut doc = store.load().unwrap();
        for address in ["keep.invalid", "friends.invalid", "friends.invalid:25566"] {
            doc = store
                .apply(
                    &doc,
                    Change::Add {
                        name: "Same name".into(),
                        address: address.into(),
                    },
                )
                .unwrap();
        }
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(700.), px(420.)), |_, cx| {
            Servers::new(instances, "test".into(), GameLauncher::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            this.search
                .input
                .update(cx, |input, cx| input.set_value("FRIENDS", cx));
            this.focus.focus(window, cx);
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.simulate_keystrokes(
            view.into(),
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
        );
        view.update(cx, |this, _, _| {
            assert_eq!(this.filtered, [1, 2]);
            assert_eq!(this.selection, [1, 2].into());
            assert!(this.selected().is_none());
        })
        .unwrap();
        // Delete asks with the system dialog; cancelling keeps every server.
        cx.simulate_keystrokes(view.into(), "delete");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(store.load().unwrap().entries().len(), 3);
        cx.simulate_keystrokes(view.into(), "delete");
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert_eq!(store.load().unwrap().entries()[0].address, "keep.invalid");
        assert_eq!(store.load().unwrap().entries().len(), 1);
        view.update(cx, |this, _, _| {
            assert!(this.filtered.is_empty());
            assert!(this.selection.is_empty());
        })
        .unwrap();
    }
    #[gpui::test]
    fn server_dialogs_validate_reserve_save_and_confirm_removal(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        store
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let game = GameLauncher::default();
        let view = cx.open_window(gpui::size(px(520.), px(360.)), |_, cx| {
            Servers::new(store.clone(), "test".into(), game.clone(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            this.edit(true, window, cx);
            let Some(Dialog::Edit { name, address, .. }) = &this.dialog else {
                panic!()
            };
            name.update(cx, |i, cx| i.set_value("My server", cx));
            address.update(cx, |i, cx| i.set_value("https://invalid", cx));
            this.submit(cx);
            assert!(this.message.is_some());
            assert!(!this.busy);
            let Some(Dialog::Edit { address, .. }) = &this.dialog else {
                panic!()
            };
            address.update(cx, |i, cx| i.set_value("localhost:25566", cx));
            this.submit(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            store
                .directory("test")
                .unwrap()
                .join("servers.dat")
                .exists()
        );
        // Removal asks with the system dialog; Cancel keeps the server.
        view.update(cx, |this, window, cx| {
            assert_eq!(this.rows.len(), 1);
            assert!(this.dialog.is_none());
            this.selected = Some(0);
            this.remove(window, cx);
        })
        .unwrap();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        view.update(cx, |this, _, _| assert_eq!(this.rows.len(), 1))
            .unwrap();
        // An instance that became busy while asking refuses the removal and says why.
        view.update(cx, |this, window, cx| this.remove(window, cx))
            .unwrap();
        let guard = game.reserve_modification("test").unwrap();
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(this.message.is_some());
            assert_eq!(this.rows.len(), 1);
        })
        .unwrap();
        drop(guard);
        view.update(cx, |this, window, cx| this.remove(window, cx))
            .unwrap();
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(this.rows.is_empty());
            assert!(this.dialog.is_none());
        })
        .unwrap();
    }
}
