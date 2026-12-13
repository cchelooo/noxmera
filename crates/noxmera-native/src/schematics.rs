//! Litematica schematic explorer: folders and files under the instance's
//! `schematics` directory. All filesystem work runs in the background.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    editor_columns::EditorColumns,
    theme,
    ui::button::{button, control},
    ui::input::TextInput,
    ui::list_menu::{Available, Entry as MenuEntry, ListAction, ListMenu},
    ui::list_search::{DeleteSelection, FocusSearch, Search, SelectAll},
};
use gpui::{
    ClipboardEntry, Context, Entity, ExternalPaths, FocusHandle, Focusable, IntoElement, Pixels,
    Point, Render, Role, Task, UniformListScrollHandle, Window, div, prelude::*, px, rgb,
    uniform_list,
};
use noxmera_core::{
    InstanceStore,
    schematics::{Entry, FOLDER, Kind, SchematicStore},
};
use std::{collections::BTreeSet, path::PathBuf};

/// Rows being dragged: their names inside `from` (the folder shown when the
/// drag started). Dropping on a folder, Up or a path segment moves them there.
#[derive(Clone)]
struct DraggedSchematics {
    from: String,
    names: Vec<String>,
}
impl Render for DraggedSchematics {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let label = match self.names.as_slice() {
            [one] => one.clone(),
            many => crate::i18n::localized_format!(cx, "{} items", "{} elementos", many.len()),
        };
        div()
            .px_3()
            .py_2()
            .border_1()
            .border_color(rgb(p.action))
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .text_size(crate::ui::typography::sm())
            .child(label)
    }
}

/// What a right click landed on; each target offers its own actions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Empty,
    Folder,
    File,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    NewFolder,
    Paste,
    Open,
    Rename,
    Copy,
    MoveTo,
    Export,
    Delete,
}
struct Menu {
    position: ListMenu,
    target: Target,
    /// Entry under the cursor (folder paste destination / opened folder).
    name: Option<String>,
    /// Pasteable clipboard paths captured when the menu opened.
    paste: Vec<PathBuf>,
}

enum Dialog {
    NewFolder(Entity<TextInput>),
    Rename {
        from: String,
        input: Entity<TextInput>,
    },
    Move {
        names: Vec<String>,
        folders: Vec<String>,
        chosen: Option<usize>,
        scroll: UniformListScrollHandle,
    },
}

pub struct SchematicManager {
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    store: SchematicStore,
    /// Current folder relative to `schematics`; `""` is the library root.
    folder: String,
    entries: Vec<Entry>,
    /// Indices into `entries` that match the search, in display order.
    visible: Vec<usize>,
    search: Search,
    shared_search: bool,
    columns: EditorColumns,
    _search_subscription: gpui::Subscription,
    selected: BTreeSet<String>,
    anchor: Option<usize>,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
    custom: Option<String>,
    dialog: Option<Dialog>,
    restore_focus: bool,
    focus_dialog: bool,
    menu: Option<Menu>,
    menu_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The rows are one tab stop; arrows move `cursor` (`list_keys`).
    rows_focus: FocusHandle,
    /// The column of buttons: one zone, after the search in the Tab order.
    buttons_focus: FocusHandle,
    cursor: Option<usize>,
    view_width: f32,
}

impl SchematicManager {
    pub fn new(instances: InstanceStore, name: String, cx: &mut Context<Self>) -> Self {
        let search = Search::new(cx);
        let search_subscription = cx.observe(&search.input, |this: &mut Self, _, cx| {
            if this.search.changed(cx) {
                this.search.begin();
                this.filter();
                cx.notify();
            }
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            store: SchematicStore::new(instances, name),
            folder: String::new(),
            entries: vec![],
            visible: vec![],
            search,
            shared_search: false,
            columns: EditorColumns::default(),
            _search_subscription: search_subscription,
            selected: BTreeSet::new(),
            anchor: None,
            busy: false,
            message: None,
            task: None,
            custom: None,
            dialog: None,
            restore_focus: false,
            focus_dialog: false,
            menu: None,
            menu_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            rows_focus: cx.focus_handle().tab_stop(true),
            buttons_focus: cx.focus_handle(),
            cursor: None,
            view_width: 0.,
        };
        this.refresh(cx);
        this
    }
    pub fn with_shared_search(mut self) -> Self {
        self.shared_search = true;
        self
    }
    pub fn footer_search(&self) -> Option<Entity<TextInput>> {
        self.shared_search.then(|| self.search.input.clone())
    }
    pub fn set_columns(&mut self, columns: EditorColumns, cx: &mut Context<Self>) {
        if self.columns != columns {
            self.columns = columns;
            cx.notify();
        }
    }

    fn job<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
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
                    Ok(value) => apply(this, value, cx),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Where the list reads from (`folder_watch`).
    pub(crate) fn watched_folder(&self) -> crate::folder_watch::Locate {
        let store = self.store.clone();
        let folder = self.folder.clone();
        Box::new(move || store.location(&folder))
    }
    /// The folder changed outside the launcher; `false` to be told again later.
    pub(crate) fn folder_changed(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy || self.menu.is_some() || self.dialog.is_some() {
            return false;
        }
        self.refresh(cx);
        true
    }
    /// Re-reads the folder without marking the pane busy, so the buttons do
    /// not flash; an unchanged folder leaves the list untouched.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let store = self.store.clone();
        let folder = self.folder.clone();
        let task = cx.background_executor().spawn(async move {
            // A folder removed outside the launcher falls back to the root.
            let (folder, entries) = match store.list(&folder) {
                Ok(entries) => (folder, entries),
                Err(_) if !folder.is_empty() => (String::new(), store.list("")?),
                Err(error) => return Err(error),
            };
            Ok::<_, String>((folder, entries, store.custom_directory()?))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.busy {
                    return;
                }
                match result {
                    Ok((folder, entries, _))
                        if folder == this.folder && entries == this.entries => {}
                    Ok(listing) => this.show_listing(listing),
                    Err(error) => this.message = Some(error),
                }
                cx.notify();
            });
        }));
    }
    fn show_listing(
        &mut self,
        (folder, entries, custom): (String, Vec<noxmera_core::schematics::Entry>, Option<String>),
    ) {
        let this = self;
        {
            if this.folder != folder {
                this.folder = folder;
                this.scroll = UniformListScrollHandle::new();
            }
            this.entries = entries;
            this.custom = custom;
            this.selected
                .retain(|name| this.entries.iter().any(|entry| &entry.name == name));
            this.anchor = None;
            this.filter();
        }
    }
    fn filter(&mut self) {
        let query = noxmera_core::search::Query::new(&self.search.query);
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| query.matches(&[&entry.name]))
            .map(|(index, _)| index)
            .collect();
    }
    fn navigate(&mut self, folder: String, cx: &mut Context<Self>) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        self.folder = folder;
        self.selected.clear();
        self.anchor = None;
        self.scroll = UniformListScrollHandle::new();
        self.refresh(cx);
    }
    fn child(&self, name: &str) -> String {
        if self.folder.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.folder)
        }
    }
    fn up(&mut self, cx: &mut Context<Self>) {
        let parent = self
            .folder
            .rsplit_once('/')
            .map_or(String::new(), |(parent, _)| parent.to_owned());
        self.navigate(parent, cx);
    }
    fn selected_folder(&self) -> Option<String> {
        let [name] = self.selected.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        self.entries
            .iter()
            .any(|entry| &entry.name == name && entry.kind == Kind::Folder)
            .then(|| self.child(name))
    }
    /// Move dragged rows into `target` (same checks as the Move dialog).
    fn drop_into(&mut self, target: String, drag: &DraggedSchematics, cx: &mut Context<Self>) {
        if self.busy || self.dialog.is_some() || drag.from == target {
            return;
        }
        let (from, names) = (drag.from.clone(), drag.names.clone());
        let label = crate::i18n::text(cx, "Moved").to_string();
        self.selected.clear();
        self.anchor = None;
        self.mutate(
            move |store| {
                store.move_entries(&from, &names, &target)?;
                Ok(format!("{label}: {}", names.len()))
            },
            cx,
        );
    }
    fn mutate(
        &mut self,
        work: impl FnOnce(&SchematicStore) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        self.job(
            move || work(&store),
            |this, message, cx| {
                this.busy = false;
                this.refresh(cx);
                this.message = Some(message);
            },
            cx,
        );
    }

    pub(crate) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        self.selected = self
            .visible
            .iter()
            .map(|&index| self.entries[index].name.clone())
            .collect();
        self.anchor = None;
        cx.notify();
    }
    pub(crate) fn delete_selection(
        &mut self,
        _: &DeleteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.busy && self.dialog.is_none() && !self.selected.is_empty() {
            self.delete(window, cx);
        }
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
    /// Arrows move the selection (Shift extends it); Enter opens a folder like
    /// a double click, Space selects.
    fn rows_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_keys::{ListKey, list_key, step};
        if !self.rows_focus.is_focused(window) || self.busy || self.dialog.is_some() {
            return;
        }
        let Some((key, shift)) = list_key(event) else {
            return;
        };
        let Some(row) = step(self.cursor.or(self.anchor), self.visible.len(), key) else {
            return;
        };
        if key == ListKey::Open {
            self.open(row, cx);
        } else {
            let modifiers = gpui::Modifiers {
                shift,
                ..Default::default()
            };
            self.select(row, modifiers, cx);
            self.cursor = Some(row);
            self.scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn select(&mut self, row: usize, modifiers: gpui::Modifiers, cx: &mut Context<Self>) {
        self.cursor = Some(row);
        if self.busy || self.dialog.is_some() || row >= self.visible.len() {
            return;
        }
        if modifiers.shift {
            let anchor = self.anchor.unwrap_or(row).min(self.visible.len() - 1);
            if !modifiers.platform && !modifiers.control {
                self.selected.clear();
            }
            for index in anchor.min(row)..=anchor.max(row) {
                let name = self.entries[self.visible[index]].name.clone();
                self.selected.insert(name);
            }
        } else {
            let name = self.entries[self.visible[row]].name.clone();
            if modifiers.platform || modifiers.control {
                if !self.selected.remove(&name) {
                    self.selected.insert(name);
                }
            } else {
                self.selected.clear();
                self.selected.insert(name);
            }
            self.anchor = Some(row);
        }
        cx.notify();
    }
    fn open(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.visible.get(row).map(|&index| &self.entries[index])
            && entry.kind == Kind::Folder
        {
            let folder = self.child(&entry.name);
            self.navigate(folder, cx);
        }
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(crate::i18n::text(
                cx,
                "Add schematics (.litematic, .schem, .schematic, .nbt)",
            )),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => this.import(paths, cx),
                    Ok(Ok(None)) => {}
                    _ => this.message = Some("No se pudo abrir el selector de archivos".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() || self.dialog.is_some() {
            return;
        }
        let folder = self.folder.clone();
        let store = self.store.clone();
        self.job(
            move || {
                let mut result = store.add(&folder, &paths)?;
                // One file alone: just its error.
                if result.added.is_empty() && result.refused.len() == 1 {
                    return Err(result.refused.remove(0).1);
                }
                Ok(result)
            },
            |this, result, cx| {
                this.busy = false;
                this.refresh(cx);
                this.message = Some(crate::worlds::added_message(
                    &crate::i18n::localized_format!(cx, "Added", "Añadidos"),
                    &result.added,
                    &result.refused,
                    cx,
                ));
            },
            cx,
        );
    }
    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new(crate::i18n::text(cx, "Folder name"), 255, cx));
        input.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::NewFolder(input));
        cx.notify();
    }
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self
            .selected
            .first()
            .cloned()
            .filter(|_| self.selected.len() == 1)
        else {
            return;
        };
        let input = cx.new(|cx| TextInput::new(crate::i18n::text(cx, "Name"), 255, cx));
        input.update(cx, |input, cx| input.set_value(&from, cx));
        input.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::Rename { from, input });
        cx.notify();
    }
    fn move_dialog(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = self.selected.iter().cloned().collect();
        if names.is_empty() {
            return;
        }
        let store = self.store.clone();
        self.job(
            move || store.folders(),
            move |this, folders, cx| {
                this.dialog = Some(Dialog::Move {
                    names,
                    folders,
                    chosen: None,
                    scroll: UniformListScrollHandle::new(),
                });
                this.focus_dialog = true;
                cx.notify();
            },
            cx,
        );
    }
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.restore_focus = true;
        let folder = self.folder.clone();
        match dialog {
            Dialog::NewFolder(input) => {
                let name = input.read(cx).value();
                let label = crate::i18n::text(cx, "Folder created").to_string();
                self.mutate(
                    move |store| {
                        store
                            .create_folder(&folder, &name)
                            .map(|name| format!("{label}: {name}"))
                    },
                    cx,
                );
            }
            Dialog::Rename { from, input } => {
                let to = input.read(cx).value();
                let label = crate::i18n::text(cx, "Renamed").to_string();
                self.mutate(
                    move |store| {
                        store
                            .rename(&folder, &from, &to)
                            .map(|name| format!("{label}: {name}"))
                    },
                    cx,
                );
            }
            Dialog::Move {
                names,
                folders,
                chosen,
                ..
            } => {
                let Some(target) = chosen.and_then(|index| folders.get(index).cloned()) else {
                    return;
                };
                let label = crate::i18n::text(cx, "Moved").to_string();
                self.mutate(
                    move |store| {
                        store.move_entries(&folder, &names, &target)?;
                        Ok(format!("{label}: {}", names.len()))
                    },
                    cx,
                );
            }
        }
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.restore_focus = true;
        cx.notify();
    }
    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<_> = self.selected.iter().cloned().collect();
        let prompt = crate::ui::delete_prompt::confirm(
            window,
            names
                .first()
                .filter(|_| names.len() == 1)
                .map(String::as_str),
            names.len(),
            cx,
        );
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if result == Ok(crate::ui::delete_prompt::DELETE) {
                    let folder = this.folder.clone();
                    let label = crate::i18n::text(cx, "Deleted").to_string();
                    this.mutate(
                        move |store| {
                            store.remove(&folder, &names)?;
                            Ok(format!("{label}: {}", names.len()))
                        },
                        cx,
                    );
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn open_folder(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let folder = self.folder.clone();
        self.job(
            move || store.path(&folder),
            |this, path, cx| match gpui::http_client::Url::from_directory_path(path) {
                Ok(url) => cx.open_url(url.as_str()),
                Err(_) => this.message = Some("No se pudo abrir la carpeta".into()),
            },
            cx,
        );
    }

    /// `row` is `None` for empty space. Right-clicking an unselected row selects
    /// it alone; a selected row keeps the multi-selection.
    fn open_menu(
        &mut self,
        row: Option<usize>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        let (target, name) = match row.and_then(|row| self.visible.get(row).map(|&i| (row, i))) {
            Some((row, index)) => {
                let entry = &self.entries[index];
                let name = entry.name.clone();
                let target = if entry.kind == Kind::Folder {
                    Target::Folder
                } else {
                    Target::File
                };
                if !self.selected.contains(&name) {
                    self.select(row, gpui::Modifiers::default(), cx);
                }
                (target, Some(name))
            }
            None => {
                self.selected.clear();
                self.anchor = None;
                (Target::Empty, None)
            }
        };
        // Files copied here or in the system file manager; only schematics and
        // folders count, so Paste stays disabled for anything else.
        let paste = cx
            .read_from_clipboard()
            .into_iter()
            .flat_map(|item| item.into_entries())
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
                _ => None,
            })
            .flatten()
            .take(256)
            .filter(|path| SchematicStore::pasteable(path))
            .collect();
        self.menu = Some(Menu {
            // Empty space has no row to follow.
            position: if name.is_some() {
                ListMenu::on_list(position, &self.scroll)
            } else {
                ListMenu::at(position)
            },
            target,
            name,
            paste,
        });
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn run_menu(&mut self, action: MenuAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        self.focus.focus(window, cx);
        match action {
            MenuAction::NewFolder => self.new_folder(window, cx),
            MenuAction::Paste => {
                // Pasting on a folder fills that folder; empty space, the open one.
                let target = match (menu.target, &menu.name) {
                    (Target::Folder, Some(name)) => self.child(name),
                    _ => self.folder.clone(),
                };
                self.paste(target, menu.paste, cx);
            }
            MenuAction::Open => {
                if let Some(name) = &menu.name {
                    let folder = self.child(name);
                    self.navigate(folder, cx);
                }
            }
            MenuAction::Rename => self.rename(window, cx),
            MenuAction::Copy => self.copy(cx),
            MenuAction::MoveTo => self.move_dialog(cx),
            MenuAction::Export => self.export(cx),
            MenuAction::Delete => self.delete(window, cx),
        }
        cx.notify();
    }
    /// Real files on the system clipboard: paste here or in Explorer.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = self.selected.iter().cloned().collect();
        if names.is_empty() {
            return;
        }
        let store = self.store.clone();
        let folder = self.folder.clone();
        self.job(
            move || {
                names
                    .iter()
                    .map(|name| store.entry_path(&folder, name))
                    .collect::<Result<Vec<_>, _>>()
            },
            |this, paths, cx| {
                let count = paths.len();
                // GPUI's Windows clipboard drops file lists; Explorer needs CF_HDROP.
                #[cfg(all(target_os = "windows", not(test)))]
                if let Err(error) = crate::file_clipboard::copy(&paths, None) {
                    this.message = Some(crate::i18n::message(cx, &error));
                    return;
                }
                #[cfg(any(not(target_os = "windows"), test))]
                cx.write_to_clipboard(gpui::ClipboardItem {
                    entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                        paths.into_iter().collect(),
                    ))],
                });
                this.message = Some(format!("{}: {count}", crate::i18n::text(cx, "Copied")));
            },
            cx,
        );
    }
    fn paste(&mut self, target: String, sources: Vec<PathBuf>, cx: &mut Context<Self>) {
        if sources.is_empty() {
            return;
        }
        let label = crate::i18n::text(cx, "Pasted").to_string();
        self.mutate(
            move |store| {
                let pasted = store.paste(&target, &sources)?;
                Ok(format!("{label}: {}", pasted.len()))
            },
            cx,
        );
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = self.selected.iter().cloned().collect();
        if names.is_empty() {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, "Export schematics to")),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(destination) = paths.into_iter().next() {
                            let store = this.store.clone();
                            let folder = this.folder.clone();
                            let label = crate::i18n::text(cx, "Exported").to_string();
                            this.job(
                                move || store.export(&folder, &names, &destination),
                                move |this, written, _| {
                                    this.message = Some(format!("{label}: {}", written.len()));
                                },
                                cx,
                            );
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.message = Some("No se pudo abrir el selector de archivos".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Shared actions (`ui::list_menu`), then New folder, Move to and Export.
    pub(crate) fn list_available(&self) -> Available {
        let idle = !self.busy && self.dialog.is_none();
        let some = !self.selected.is_empty();
        let (target, paste) = match &self.menu {
            Some(menu) => (Some(menu.target), !menu.paste.is_empty()),
            // From the keyboard the clipboard is read when pasting.
            None => (None, true),
        };
        Available {
            open: idle
                && self.selected_folder().is_some()
                && target.is_none_or(|target| target == Target::Folder),
            open_folder: idle,
            rename: idle && self.selected.len() == 1,
            copy: idle && some,
            paste: idle && paste,
            delete: idle && some,
        }
    }
    /// The side panel's actions, in its order (as Prism does), plus Copy,
    /// Paste and Export.
    fn list_entries(&self) -> Vec<MenuEntry> {
        let available = self.list_available();
        let idle = !self.busy && self.dialog.is_none();
        let schematics = self
            .entries
            .iter()
            .any(|entry| self.selected.contains(&entry.name) && entry.kind.is_schematic());
        vec![
            MenuEntry::item("list-menu-add", ListAction::Extra(3), "Añadir", idle),
            MenuEntry::item(
                "list-menu-new-folder",
                ListAction::Extra(0),
                "New folder",
                idle,
            ),
            MenuEntry::item("list-menu-open", ListAction::Open, "Open", available.open),
            MenuEntry::rename(available.rename),
            MenuEntry::item(
                "list-menu-move",
                ListAction::Extra(1),
                "Move to",
                idle && !self.selected.is_empty(),
            ),
            MenuEntry::copy(available.copy),
            MenuEntry::paste(available.paste),
            MenuEntry::delete(available.delete),
            MenuEntry::Separator,
            MenuEntry::item(
                "list-menu-export",
                ListAction::Extra(2),
                "Export",
                idle && schematics,
            ),
            MenuEntry::open_folder(available.open_folder),
        ]
    }
    fn menu_action(action: ListAction) -> Option<MenuAction> {
        Some(match action {
            ListAction::Open => MenuAction::Open,
            ListAction::Rename => MenuAction::Rename,
            ListAction::Copy => MenuAction::Copy,
            ListAction::Paste => MenuAction::Paste,
            ListAction::Delete => MenuAction::Delete,
            ListAction::Extra(0) => MenuAction::NewFolder,
            ListAction::Extra(1) => MenuAction::MoveTo,
            ListAction::Extra(2) => MenuAction::Export,
            ListAction::OpenFolder | ListAction::Extra(_) => return None,
        })
    }
    /// Keyboard (Ctrl+C, Ctrl+V, F2) and menu entry point.
    pub(crate) fn run_list_action(
        &mut self,
        action: ListAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.list_available().allows(action) {
            return;
        }
        if action == ListAction::OpenFolder || action == ListAction::Extra(3) {
            self.menu = None;
            if action == ListAction::OpenFolder {
                self.open_folder(cx);
            } else {
                self.add(cx);
            }
            return;
        }
        let Some(action) = Self::menu_action(action) else {
            return;
        };
        if self.menu.is_none() {
            // Keyboard: the selected folder (or the open one) is the context.
            let name = self
                .selected_folder()
                .and_then(|_| self.selected.first().cloned());
            let paste = crate::file_clipboard::read_paths(cx)
                .into_iter()
                .filter(|path| SchematicStore::pasteable(path))
                .collect();
            self.menu = Some(Menu {
                position: ListMenu::at(Point::default()),
                target: if name.is_some() {
                    Target::Folder
                } else {
                    Target::Empty
                },
                name,
                paste,
            });
            if action == MenuAction::Paste {
                // Ctrl+V pastes into the open folder, like Explorer.
                if let Some(menu) = &mut self.menu {
                    menu.target = Target::Empty;
                }
            }
        }
        self.run_menu(action, window, cx);
    }
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.as_ref()?;
        Some(
            crate::ui::list_menu::render(
                menu.position.clone(),
                &self.menu_focus,
                self.list_entries(),
                crate::i18n::text(cx, "Schematic actions"),
                |this: &mut Self, action, window, cx| this.run_list_action(action, window, cx),
                |this: &mut Self, window, cx| this.close_menu(window, cx),
                cx,
            )?
            .into_any_element(),
        )
    }

    /// Highlight while rows are dragged over `element`; dropping moves them to `target`.
    fn drop_target(
        element: gpui::Stateful<gpui::Div>,
        target: String,
        p: theme::Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let accepted = target.clone();
        element
            .can_drop(move |value, _, _| {
                value
                    .downcast_ref::<DraggedSchematics>()
                    .is_some_and(|drag| drag.from != accepted)
            })
            .drag_over::<DraggedSchematics>(move |style, _, _, _| {
                style.bg(rgb(p.action_bg)).border_color(rgb(p.action))
            })
            .on_drop(cx.listener(move |this, drag: &DraggedSchematics, _, cx| {
                this.drop_into(target.clone(), drag, cx)
            }))
    }
    fn breadcrumb(&self, locked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        let mut row = div()
            .h(px(32.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .overflow_hidden()
            .child({
                let parent = self
                    .folder
                    .rsplit_once('/')
                    .map_or(String::new(), |(parent, _)| parent.to_owned());
                let up = button(
                    "schematics-up",
                    crate::i18n::text(cx, "Up"),
                    locked || self.folder.is_empty(),
                    |this, _, cx| this.up(cx),
                    cx,
                )
                .h(px(32.))
                .flex_shrink_0();
                if self.folder.is_empty() || locked {
                    up
                } else {
                    Self::drop_target(up, parent, p, cx)
                }
            });
        let mut path = String::new();
        let segments: Vec<_> = std::iter::once(FOLDER)
            .chain(self.folder.split('/').filter(|part| !part.is_empty()))
            .collect();
        let last = segments.len() - 1;
        for (index, segment) in segments.into_iter().enumerate() {
            if index > 0 {
                path = if path.is_empty() {
                    segment.to_owned()
                } else {
                    format!("{path}/{segment}")
                };
                // Same size as the path buttons beside it, not the container's text_xs.
                row = row.child(
                    div()
                        .text_size(crate::ui::typography::text(
                            crate::ui::input::FIELD_TEXT_SIZE,
                        ))
                        .text_color(rgb(p.muted))
                        .child("/"),
                );
            }
            let target = path.clone();
            let drop = path.clone();
            let segment_control = control(
                ("schematics-path", index),
                segment.to_owned(),
                locked || index == last,
                move |this, _, cx| this.navigate(target.clone(), cx),
                cx,
            );
            // Earlier folders of the path accept dropped rows (not the current one).
            let segment_control = if index == last || locked {
                segment_control
            } else {
                Self::drop_target(segment_control, drop, p, cx)
            };
            row = row.child(
                segment_control
                    .h(px(32.))
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .flex()
                    .items_center()
                    .when(index == last, |view| view.text_color(rgb(p.text)))
                    .child(segment.to_owned()),
            );
        }
        row
    }
    fn dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let p = theme::palette(cx);
        let (title, body, ready): (gpui::SharedString, gpui::AnyElement, bool) = match dialog {
            Dialog::NewFolder(input) => (
                crate::i18n::text(cx, "New folder"),
                input.clone().into_any_element(),
                true,
            ),
            Dialog::Rename { input, .. } => (
                crate::i18n::text(cx, "Renombrar"),
                input.clone().into_any_element(),
                true,
            ),
            Dialog::Move {
                folders,
                chosen,
                scroll,
                names,
            } => {
                let blocked: Vec<String> = names.iter().map(|name| self.child(name)).collect();
                let current = self.folder.clone();
                let folders = folders.clone();
                let chosen = *chosen;
                (
                    crate::i18n::text(cx, "Move to"),
                    div()
                        .h(px(260.))
                        .border_1()
                        .border_color(rgb(p.border))
                        .child(
                            uniform_list(
                                "schematics-move-folders",
                                folders.len(),
                                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                                    let p = theme::palette(cx);
                                    range
                                        .map(|index| {
                                            let folder = &folders[index];
                                            // The current folder and moved folders (or their
                                            // children) cannot be destinations.
                                            let disabled = *folder == current
                                                || blocked.iter().any(|moved| {
                                                    folder == moved
                                                        || folder.starts_with(&format!("{moved}/"))
                                                });
                                            let label = if folder.is_empty() {
                                                FOLDER.to_owned()
                                            } else {
                                                format!("{FOLDER}/{folder}")
                                            };
                                            control(
                                                ("schematics-move-folder", index),
                                                label.clone(),
                                                disabled,
                                                move |this, _, cx| {
                                                    if let Some(Dialog::Move { chosen, .. }) =
                                                        &mut this.dialog
                                                    {
                                                        *chosen = Some(index);
                                                        cx.notify();
                                                    }
                                                },
                                                cx,
                                            )
                                            .h(px(32.))
                                            .w_full()
                                            .px_2()
                                            .border_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .flex()
                                            .items_center()
                                            .child(label)
                                            .bg(rgb(
                                                if chosen == Some(index) {
                                                    p.selection
                                                } else if index % 2 == 0 {
                                                    p.panel
                                                } else {
                                                    p.background
                                                },
                                            ))
                                        })
                                        .collect()
                                }),
                            )
                            .size_full()
                            .with_tracked_scrollbars(scroll),
                        )
                        .into_any_element(),
                    chosen.is_some(),
                )
            }
        };
        let confirm = match dialog {
            Dialog::NewFolder(_) => "Create",
            Dialog::Rename { .. } => "Guardar",
            Dialog::Move { .. } => "Move here",
        };
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(crate::ui::panels::modal_scrim())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("schematics-dialog")
                            .role(Role::Dialog)
                            .aria_label(title.clone())
                            .track_focus(&self.dialog_focus)
                            .tab_group()
                            .w((window.viewport_size().width - px(32.)).min(px(460.)))
                            .max_h(window.viewport_size().height - px(32.))
                            .overflow_y_scroll()
                            .with_scrollbars()
                            .p_5()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.border))
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                match event.keystroke.key.as_str() {
                                    "escape" => this.cancel(cx),
                                    "enter"
                                        if !matches!(this.dialog, Some(Dialog::Move { .. })) =>
                                    {
                                        this.confirm(cx)
                                    }
                                    _ => return,
                                }
                                cx.stop_propagation();
                            }))
                            .child(div().text_size(crate::ui::typography::lg()).child(title))
                            .child(body)
                            .child(
                                div()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        button(
                                            "schematics-dialog-cancel",
                                            crate::i18n::text(cx, "Cancelar"),
                                            false,
                                            |this, _, cx| this.cancel(cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    )
                                    .child(
                                        button(
                                            "schematics-dialog-confirm",
                                            crate::i18n::text(cx, confirm),
                                            !ready,
                                            |this, _, cx| this.confirm(cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    ),
                            ),
                    ),
            )
            .priority(2)
            .into_any_element(),
        )
    }
}

fn cell(text: impl Into<gpui::SharedString>, width: f32) -> gpui::Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .overflow_hidden()
        .text_ellipsis()
        .child(text.into())
}
fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.),
    }
}
fn date(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

impl Focusable for SchematicManager {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for SchematicManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| &menu.position);
        if self.focus_dialog {
            // The move dialog opens from a background job: focus it on render.
            self.dialog_focus.focus(window, cx);
            self.focus_dialog = false;
        } else if self.dialog.is_none() && (self.restore_focus || window.focused(cx).is_none()) {
            self.focus.focus(window, cx);
            self.restore_focus = false;
        }
        let p = theme::palette(cx);
        let width = if self.view_width > 0. {
            self.view_width
        } else {
            (f32::from(window.viewport_size().width) - self.columns.navigation - 32.).max(1.)
        };
        let compact = !self.shared_search && width < 620.;
        let table_width = width
            - if compact {
                0.
            } else {
                self.columns.actions + 12.
            };
        let kind_column = table_width >= 360.;
        let size_column = table_width >= 460.;
        let date_column = table_width >= 600.;
        let action_columns = ((width + 8.) / 128.).floor().max(1.) as usize;
        let action_height = (8_usize.div_ceil(action_columns) as f32 * 48. + 48.).min(174.);
        let pane = cx.entity().downgrade();
        let locked = self.busy || self.dialog.is_some();
        let selected = self.selected.len();
        let action_width = if compact { 120. } else { self.columns.actions };
        let action = |id: &'static str,
                      label: &str,
                      disabled: bool,
                      handler: fn(&mut Self, &mut Window, &mut Context<Self>),
                      cx: &mut Context<Self>| {
            button(id, crate::i18n::text(cx, label), disabled, handler, cx)
                .w(px(action_width))
                .flex_shrink_0()
        };
        let mut actions = crate::ui::zone::zone(div(), &self.buttons_focus)
            // After the search in the Tab order (group 2; Launch is 3).
            .tab_group()
            .tab_index(2)
            .id("schematic-actions-scroll")
            .min_h_0()
            .overflow_y_scroll()
            .with_scrollbars()
            .overflow_x_hidden()
            .when(compact, |actions| {
                actions
                    .w_full()
                    .h(px(action_height))
                    .flex_wrap()
                    .content_start()
            })
            .when(!compact, |actions| {
                actions.w(px(self.columns.actions)).h_full().flex_col()
            })
            .flex_shrink_0()
            .flex()
            .gap_2()
            .child(action(
                "schematics-refresh",
                "Refrescar",
                locked,
                |this, _, cx| this.refresh(cx),
                cx,
            ))
            .child(action(
                "schematics-add",
                "Añadir",
                locked,
                |this, _, cx| this.add(cx),
                cx,
            ))
            .child(action(
                "schematics-new-folder",
                "New folder",
                locked,
                |this, window, cx| this.new_folder(window, cx),
                cx,
            ))
            .child(action(
                "schematics-open",
                "Open",
                locked || self.selected_folder().is_none(),
                |this, _, cx| {
                    if let Some(folder) = this.selected_folder() {
                        this.navigate(folder, cx);
                    }
                },
                cx,
            ))
            .child(action(
                "schematics-rename",
                "Renombrar",
                locked || selected != 1,
                |this, window, cx| this.rename(window, cx),
                cx,
            ))
            .child(action(
                "schematics-move",
                "Move",
                locked || selected == 0,
                |this, _, cx| this.move_dialog(cx),
                cx,
            ))
            .child(action(
                "schematics-delete",
                "Eliminar",
                locked || selected == 0,
                |this, window, cx| this.delete(window, cx),
                cx,
            ))
            .child(action(
                "schematics-open-folder",
                "Open folder",
                locked,
                |this, _, cx| this.open_folder(cx),
                cx,
            ))
            .child(
                div()
                    .w_full()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::localized_format!(
                        cx,
                        "{} items | {} selected",
                        "{} elementos | {} seleccionados",
                        self.entries.len(),
                        selected
                    )),
            );
        if let Some(message) = &self.message {
            actions = actions.child(
                div()
                    .id("schematics-status")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, message.as_str()))
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, message.as_str())),
            );
        }
        let header = div()
            .h(px(32.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .bg(rgb(p.panel))
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(crate::i18n::text(cx, "NOMBRE")),
            )
            .when(kind_column, |header| {
                header.child(cell(crate::i18n::text(cx, "TYPE"), 130.))
            })
            .when(size_column, |header| {
                header.child(cell(crate::i18n::text(cx, "SIZE"), 80.))
            })
            .when(date_column, |header| {
                header.child(cell(crate::i18n::text(cx, "MODIFIED"), 130.))
            });
        let empty = self.visible.is_empty();
        let focus_color = p.focus;
        let table = div()
            .id("schematics-table")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(rgb(focus_color)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if !this.busy {
                    this.import(paths.paths().to_vec(), cx);
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.open_menu(None, event.position, window, cx)
                }),
            )
            .child(header)
            .when(empty, |table| {
                table.child(div().flex_1().p_4().text_color(rgb(p.muted)).child(
                    crate::ui::progress::busy_or(
                        self.busy,
                        "schematics-loading",
                        crate::i18n::text(
                            cx,
                            if self.busy {
                                "Cargando…"
                            } else if !self.search.query.trim().is_empty() {
                                "Sin resultados"
                            } else {
                                "Empty folder. Add schematic files or drop them here."
                            },
                        ),
                        cx,
                    ),
                ))
            })
            .when(!empty, |table| {
                table.child(
                    uniform_list(
                        "schematics-list",
                        self.visible.len(),
                        cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                            let p = theme::palette(cx);
                            range
                                .map(|row| {
                                    let entry = &this.entries[this.visible[row]];
                                    let selected = this.selected.contains(&entry.name);
                                    let folder = entry.kind == Kind::Folder;
                                    // A selected row drags the whole selection.
                                    let dragged = DraggedSchematics {
                                        from: this.folder.clone(),
                                        names: if selected {
                                            this.selected.iter().cloned().collect()
                                        } else {
                                            vec![entry.name.clone()]
                                        },
                                    };
                                    let drop_folder = folder
                                        .then(|| (this.child(&entry.name), entry.name.clone()));
                                    let can_move = !this.busy && this.dialog.is_none();
                                    control(
                                        ("schematic", row),
                                        entry.name.clone(),
                                        this.busy || this.dialog.is_some(),
                                        move |this, window, cx| {
                                            this.select(row, window.modifiers(), cx)
                                        },
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |this, event: &gpui::ClickEvent, _, cx| {
                                            if event.click_count() >= 2 {
                                                this.open(row, cx);
                                            }
                                        },
                                    ))
                                    .on_mouse_down(
                                        gpui::MouseButton::Right,
                                        cx.listener(
                                            move |this,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                // The row menu replaces the empty-space one.
                                                cx.stop_propagation();
                                                this.open_menu(
                                                    Some(row),
                                                    event.position,
                                                    window,
                                                    cx,
                                                );
                                            },
                                        ),
                                    )
                                    .when(can_move, |item| {
                                        item.on_drag(dragged, |drag, _, _, cx| {
                                            cx.new(|_| drag.clone())
                                        })
                                        // Out of the window, the files are copied there.
                                        .external_drag_payload({
                                            let store = this.store.clone();
                                            move |drag: &DraggedSchematics, _, _| {
                                                let folder = store.path(&drag.from).ok()?;
                                                let entries: Vec<_> = drag
                                                    .names
                                                    .iter()
                                                    .map(|name| folder.join(name))
                                                    .filter_map(|path| {
                                                        let directory =
                                                            std::fs::metadata(&path).ok()?.is_dir();
                                                        Some((path, directory))
                                                    })
                                                    .collect();
                                                (!entries.is_empty()).then(|| {
                                                    gpui::ExternalDragPayload::Files(
                                                        gpui::FileDragPaths::new(entries),
                                                    )
                                                })
                                            }
                                        })
                                    })
                                    // Folder rows accept dropped rows, except themselves.
                                    .map(|item| match drop_folder.clone() {
                                        Some((target, own)) if can_move => {
                                            let current = this.folder.clone();
                                            let destination = target.clone();
                                            item.can_drop(move |value, _, _| {
                                                value
                                                    .downcast_ref::<DraggedSchematics>()
                                                    .is_some_and(|drag| {
                                                        drag.from != destination
                                                            && !(drag.from == current
                                                                && drag.names.contains(&own))
                                                    })
                                            })
                                            .drag_over::<DraggedSchematics>(
                                                move |style, _, _, _| {
                                                    style
                                                        .bg(rgb(p.action_bg))
                                                        .border_color(rgb(p.action))
                                                },
                                            )
                                            .on_drop(
                                                cx.listener(
                                                    move |this, drag: &DraggedSchematics, _, cx| {
                                                        this.drop_into(target.clone(), drag, cx)
                                                    },
                                                ),
                                            )
                                        }
                                        _ => item,
                                    })
                                    .h(px(36.))
                                    .w_full()
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .border_0()
                                    .border_b_1()
                                    .border_color(rgb(p.border))
                                    .tab_stop(false)
                                    .when(
                                        crate::ui::keyboard_focused(&this.rows_focus, window)
                                            && this.cursor.or(this.anchor).unwrap_or(0) == row,
                                        |item| item.border_1().border_color(rgb(p.focus)),
                                    )
                                    // Folders keep their own surface; files alternate.
                                    .bg(rgb(if selected {
                                        p.selection
                                    } else if folder {
                                        p.elevated
                                    } else if row % 2 == 0 {
                                        p.panel
                                    } else {
                                        p.background
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .when(folder, |name| {
                                                name.font_weight(gpui::FontWeight::BOLD)
                                            })
                                            .when(entry.kind == Kind::Other, |name| {
                                                name.text_color(rgb(p.muted))
                                            })
                                            .child(if folder {
                                                format!("{}/", entry.name)
                                            } else {
                                                entry.name.clone()
                                            }),
                                    )
                                    .when(kind_column, |view| {
                                        view.child(
                                            cell(crate::i18n::text(cx, entry.kind.label()), 130.)
                                                .text_size(crate::ui::typography::xs())
                                                .text_color(rgb(p.muted)),
                                        )
                                    })
                                    .when(size_column, |view| {
                                        view.child(
                                            cell(
                                                if folder {
                                                    "—".into()
                                                } else {
                                                    size(entry.size)
                                                },
                                                80.,
                                            )
                                            .text_size(crate::ui::typography::xs()),
                                        )
                                    })
                                    .when(
                                        date_column,
                                        |view| {
                                            view.child(
                                                cell(date(entry.modified), 130.)
                                                    .text_size(crate::ui::typography::xs())
                                                    .text_color(rgb(p.muted)),
                                            )
                                        },
                                    )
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
                )
            });
        let dialog = self.dialog(window, cx);
        let menu = self.render_menu(cx);
        div()
            .track_focus(&self.focus)
            .key_context("EditorList")
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::delete_selection))
            .on_action(cx.listener(|this, _: &crate::ui::list_search::CopySelection, window, cx| {
                this.run_list_action(crate::ui::list_menu::ListAction::Copy, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ui::list_search::PasteFiles, window, cx| {
                this.run_list_action(crate::ui::list_menu::ListAction::Paste, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ui::list_search::RenameSelection, window, cx| {
                this.run_list_action(crate::ui::list_menu::ListAction::Rename, window, cx)
            }))
            .on_action(cx.listener(Self::focus_search))
            .tab_group()
            .tab_stop(false)
            .size_full()
            .relative()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        let width = f32::from(bounds.size.width);
                        let _ = pane.update(cx, |this, cx| {
                            if (this.view_width - width).abs() > 1. {
                                this.view_width = width;
                                cx.defer_in(window, |_, _, cx| cx.notify());
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when_some(self.custom.as_ref(), |view, custom| {
                view.child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.warning))
                        .child(crate::i18n::localized_format!(
                            cx,
                            "Litematica is set to a custom schematics folder ({}); the game will not read this one.",
                            "Litematica usa una carpeta de schematics personalizada ({}); el juego no leerá esta.",
                            crate::ui::path_display::display(std::path::Path::new(custom))
                        )),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .when(compact, |body| body.flex_col())
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(self.breadcrumb(locked, cx))
                            .child(table)
                            .when(!self.shared_search, |column| {
                                column.child(
                                    div()
                                        .debug_selector(|| "schematics-search".into())
                                        .w_full()
                                        .h(px(crate::ui::button::COMPACT_HEIGHT))
                                        .flex_shrink_0()
                                        .child(self.search.input.clone()),
                                )
                            }),
                    )
                    .child(actions),
            )
            .children(dialog)
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(this: &SchematicManager) -> Vec<String> {
        this.visible
            .iter()
            .map(|&index| this.entries[index].name.clone())
            .collect()
    }
    #[gpui::test]
    fn explorer_navigates_creates_renames_moves_imports_and_trashes(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new(
                "build".into(),
                "1.21.1".into(),
            ))
            .unwrap();
        let library = instances.directory("build").unwrap().join(FOLDER);
        std::fs::create_dir_all(library.join("Bases")).unwrap();
        std::fs::write(library.join("portal.litematic"), b"p").unwrap();
        std::fs::write(library.join("arena.schem"), b"a").unwrap();
        let download = root.path().join("castle.litematic");
        std::fs::write(&download, b"castle").unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(900.), px(560.)), |_, cx| {
            SchematicManager::new(instances.clone(), "build".into(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(names(this), ["Bases", "arena.schem", "portal.litematic"]);
            this.search
                .input
                .update(cx, |input, cx| input.set_value("portal", cx));
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(names(this), ["portal.litematic"], "Search filters in place");
            this.search
                .input
                .update(cx, |input, cx| input.set_value("", cx));
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(names(this).len(), 3);
            // New folder through the dialog, then rename a file keeping its extension.
            this.new_folder(window, cx);
            if let Some(Dialog::NewFolder(input)) = &this.dialog {
                input.update(cx, |input, cx| input.set_value("Farms", cx));
            }
            this.confirm(cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(
                names(this),
                ["Bases", "Farms", "arena.schem", "portal.litematic"]
            );
            this.selected = ["portal.litematic".to_owned()].into();
            this.rename(window, cx);
            if let Some(Dialog::Rename { input, .. }) = &this.dialog {
                input.update(cx, |input, cx| input.set_value("gate", cx));
            }
            this.confirm(cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(names(this).contains(&"gate.litematic".to_owned()));
            this.selected = ["Bases".to_owned(), "gate.litematic".to_owned()].into();
            this.move_dialog(cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            let Some(Dialog::Move {
                folders, chosen, ..
            }) = &mut this.dialog
            else {
                panic!("Move dialog missing");
            };
            assert_eq!(folders, &["", "Bases", "Farms"]);
            *chosen = folders.iter().position(|folder| folder == "Farms");
            this.confirm(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(library.join("Farms/Bases").is_dir());
        assert!(library.join("Farms/gate.litematic").is_file());
        view.update(cx, |this, _, cx| {
            assert_eq!(names(this), ["Farms", "arena.schem"]);
            this.selected = ["Farms".to_owned()].into();
            let folder = this.selected_folder().unwrap();
            this.navigate(folder, cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.folder, "Farms");
            assert_eq!(names(this), ["Bases", "gate.litematic"]);
            // Drop from the system file manager copies into the open folder.
            this.import(vec![download.clone()], cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(download.is_file(), "Imports copy, never move");
        view.update(cx, |this, window, cx| {
            assert_eq!(names(this), ["Bases", "castle.litematic", "gate.litematic"]);
            this.focus.focus(window, cx);
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let key = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        cx.simulate_keystrokes(view.into(), key);
        cx.simulate_keystrokes(view.into(), "delete");
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert_eq!(std::fs::read_dir(library.join("Farms")).unwrap().count(), 0);
        // Deleted items go to the system Recycle Bin, not a folder in the instance.
        assert!(
            !instances
                .directory("build")
                .unwrap()
                .join(".noxmera-trash")
                .exists()
        );
        view.update(cx, |this, _, cx| {
            assert!(names(this).is_empty());
            this.up(cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert_eq!(this.folder, "");
            assert_eq!(names(this), ["Farms", "arena.schem"]);
        })
        .unwrap();
    }

    #[gpui::test]
    fn dropped_rows_move_into_a_folder_and_back_up_the_path(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new(
                "build".into(),
                "1.21.1".into(),
            ))
            .unwrap();
        let library = instances.directory("build").unwrap().join(FOLDER);
        std::fs::create_dir_all(library.join("farms")).unwrap();
        std::fs::write(library.join("iron.litematic"), b"i").unwrap();
        std::fs::write(library.join("gold.litematic"), b"g").unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(900.), px(560.)), |_, cx| {
            SchematicManager::new(instances.clone(), "build".into(), cx)
        });
        cx.run_until_parked();
        // Two selected files dropped on the folder row.
        view.update(cx, |this, _, cx| {
            let drag = DraggedSchematics {
                from: String::new(),
                names: vec!["iron.litematic".into(), "gold.litematic".into()],
            };
            this.drop_into("farms".into(), &drag, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(library.join("farms/iron.litematic").is_file());
        assert!(library.join("farms/gold.litematic").is_file());
        // Inside farms, one file dropped on the "schematics" path segment goes back up.
        view.update(cx, |this, _, cx| this.navigate("farms".into(), cx))
            .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            let drag = DraggedSchematics {
                from: "farms".into(),
                names: vec!["iron.litematic".into()],
            };
            this.drop_into(String::new(), &drag, cx);
            // Dropping where the rows already are does nothing.
            let same = DraggedSchematics {
                from: "farms".into(),
                names: vec!["gold.litematic".into()],
            };
            this.drop_into("farms".into(), &same, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(library.join("iron.litematic").is_file());
        assert!(library.join("farms/gold.litematic").is_file());
    }
    #[gpui::test]
    fn context_menu_targets_copy_and_paste_real_files(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new(
                "build".into(),
                "1.21.1".into(),
            ))
            .unwrap();
        let library = instances.directory("build").unwrap().join(FOLDER);
        std::fs::create_dir_all(library.join("Bases")).unwrap();
        std::fs::write(library.join("portal.litematic"), b"p").unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(900.), px(560.)), |_, cx| {
            SchematicManager::new(instances.clone(), "build".into(), cx)
        });
        cx.run_until_parked();
        let at = gpui::point(px(40.), px(80.));
        view.update(cx, |this, window, cx| {
            assert_eq!(names(this), ["Bases", "portal.litematic"]);
            this.selected = ["Bases".to_owned()].into();
            this.open_menu(None, at, window, cx);
            let menu = this.menu.as_ref().unwrap();
            assert!(menu.target == Target::Empty && menu.paste.is_empty());
            assert!(this.selected.is_empty(), "Empty space clears the selection");
            this.close_menu(window, cx);
            this.open_menu(Some(1), at, window, cx);
            assert!(this.menu.as_ref().unwrap().target == Target::File);
            assert_eq!(this.selected, ["portal.litematic".to_owned()].into());
            this.run_menu(MenuAction::Copy, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| {
                item.into_entries().find_map(|entry| match entry {
                    ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
                    _ => None,
                })
            })
            .unwrap();
        assert_eq!(copied, [library.join("portal.litematic")]);
        view.update(cx, |this, window, cx| {
            this.open_menu(Some(0), at, window, cx);
            let menu = this.menu.as_ref().unwrap();
            assert!(menu.target == Target::Folder);
            assert_eq!(menu.paste, copied, "Paste enabled by copied schematics");
            this.run_menu(MenuAction::Paste, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(library.join("Bases/portal.litematic").is_file());
        assert!(
            library.join("portal.litematic").is_file(),
            "Copy keeps the source"
        );
    }
}
