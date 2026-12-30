//! World table and local datapack window; all filesystem work runs in the background.
mod backups_view;
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    editor_columns::EditorColumns,
    mod_manager::ModManager,
    runtime::NetworkRuntime,
    theme,
    ui::button::{button, control},
    ui::input::TextInput,
    ui::list_menu::{Available, Entry, ListAction, ListMenu},
    ui::list_search::{DeleteSelection, FocusSearch, Search, SelectAll},
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, IntoElement, Render, RenderImage, Role, Task,
    UniformListScrollHandle, Window, WindowHandle, div, img, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::{
    InstanceStore,
    game::GameLauncher,
    worlds::{PAGE_SIZE, WorldEntry, WorldStore},
};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};
/// "World added: A, B" and, on their own lines, the ones left out with the reason.
pub(crate) fn added_message(
    label: &str,
    added: &[String],
    refused: &[(String, String)],
    cx: &gpui::App,
) -> String {
    const MAX_REFUSED: usize = 4;
    let mut lines = Vec::new();
    if !added.is_empty() {
        lines.push(format!("{label}: {}", added.join(", ")));
    }
    for (name, reason) in refused.iter().take(MAX_REFUSED) {
        lines.push(crate::i18n::localized_format!(
            cx,
            "Not added: {} ({})",
            "No se añadió: {} ({})",
            name,
            crate::i18n::message(cx, reason)
        ));
    }
    if let Some(more) = refused
        .len()
        .checked_sub(MAX_REFUSED)
        .filter(|more| *more > 0)
    {
        lines.push(crate::i18n::localized_format!(
            cx,
            "And {} more",
            "Y {} más",
            more
        ));
    }
    lines.join("\n")
}
/// Height of a world in the list.
const ROW: f32 = 46.;

#[derive(Clone)]
struct Row {
    entry: WorldEntry,
    icon: Option<Arc<RenderImage>>,
}
#[derive(Clone)]
struct Rename {
    folder: String,
    input: Entity<TextInput>,
}
pub struct WorldManager {
    focus: FocusHandle,
    rename_focus: FocusHandle,
    instances: InstanceStore,
    name: String,
    store: WorldStore,
    game: GameLauncher,
    runtime: NetworkRuntime,
    rows: Vec<Row>,
    search: Search,
    /// Rows leaving and coming back after a search (`sifting`: the next read answers one).
    sift: crate::ui::sift::Sift<(Row, usize)>,
    sifting: bool,
    shared_search: bool,
    columns: EditorColumns,
    _search_subscription: gpui::Subscription,
    selected: BTreeSet<String>,
    anchor: Option<usize>,
    offset: usize,
    total: usize,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
    icon_task: Option<Task<()>>,
    icon_range: std::ops::Range<usize>,
    more_failed: bool,
    rename: Option<Rename>,
    rename_leaving: crate::ui::closing::Closing<Rename>,
    restore_focus: bool,
    scroll: UniformListScrollHandle,
    /// The rows are one tab stop; arrows move `cursor` (`list_keys`).
    rows_focus: FocusHandle,
    /// The column of buttons: one zone, after the search in the Tab order.
    buttons_focus: FocusHandle,
    cursor: Option<usize>,
    visible_range: std::ops::Range<usize>,
    view_width: f32,
    packs: HashMap<String, WindowHandle<PackWindow>>,
    backups: Option<backups_view::BackupsDialog>,
    backups_leaving: crate::ui::closing::Closing<backups_view::BackupsDialog>,
    menu: Option<ListMenu>,
    menu_focus: FocusHandle,
    /// Background re-read (`refresh`): rows and buttons stay as they are.
    reload: Option<Task<()>>,
    reload_generation: u64,
    loading: bool,
}
impl WorldManager {
    pub fn set_columns(&mut self, columns: EditorColumns, cx: &mut Context<Self>) {
        if self.columns != columns {
            self.columns = columns;
            cx.notify();
        }
    }
    pub fn with_shared_search(mut self) -> Self {
        self.shared_search = true;
        self
    }
    pub fn footer_search(&self) -> Option<gpui::Entity<crate::ui::input::TextInput>> {
        (self.shared_search).then(|| self.search.input.clone())
    }

    pub fn new(
        instances: InstanceStore,
        name: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| this.clear_images(cx)).detach();
        let search = Search::new(cx);
        let search_subscription = cx.observe(&search.input, |this: &mut Self, _, cx| {
            if this.search.changed(cx) {
                this.selected.clear();
                this.anchor = None;
                this.sifting = true;
                this.refresh(0, cx);
            }
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            rename_focus: cx.focus_handle(),
            store: WorldStore::new(instances.clone(), name.clone()),
            instances,
            name,
            game,
            runtime,
            rows: vec![],
            search,
            sift: Default::default(),
            sifting: false,
            shared_search: false,
            columns: EditorColumns::default(),
            _search_subscription: search_subscription,
            selected: BTreeSet::new(),
            anchor: None,
            offset: 0,
            total: 0,
            busy: false,
            message: None,
            task: None,
            icon_task: None,
            icon_range: 0..0,
            more_failed: false,
            rename: None,
            rename_leaving: Default::default(),
            restore_focus: false,
            scroll: UniformListScrollHandle::new(),
            rows_focus: cx.focus_handle().tab_stop(true),
            buttons_focus: cx.focus_handle(),
            cursor: None,
            visible_range: 0..0,
            view_width: 0.,
            packs: HashMap::new(),
            backups: None,
            backups_leaving: Default::default(),
            menu: None,
            menu_focus: cx.focus_handle(),
            reload: None,
            reload_generation: 0,
            loading: false,
        };
        this.refresh(0, cx);
        this
    }
    fn clear_images(&mut self, cx: &mut gpui::App) {
        for row in &mut self.rows {
            if let Some(icon) = row.icon.take() {
                crate::images::release(icon, cx);
            }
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
        if self.loading {
            // A re-read from before this job would undo it: read again after.
            self.stop_reload();
            self.search.pending = true;
        }
        let task = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(error) => {
                        this.more_failed = true;
                        this.message = Some(crate::i18n::message(cx, &error));
                    }
                };
                if this.search.pending && !this.busy {
                    this.refresh(0, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn stop_reload(&mut self) {
        self.reload_generation = self.reload_generation.wrapping_add(1);
        self.reload = None;
        self.loading = false;
    }
    /// Where the list reads from (`folder_watch`).
    pub(crate) fn watched_folder(&self) -> crate::folder_watch::Locate {
        let store = self.store.clone();
        Box::new(move || store.location())
    }
    /// The folder changed outside the launcher; `false` to be told again later.
    pub(crate) fn folder_changed(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy || self.loading || self.menu.is_some() || self.rename.is_some() {
            return false;
        }
        self.refresh(self.offset, cx);
        true
    }
    /// Re-reads the saves in the background while the rows stay on screen.
    /// When nothing changed (the usual case when coming back to the tab) the
    /// list is left untouched, so it does not flicker.
    pub fn refresh(&mut self, _: usize, cx: &mut Context<Self>) {
        if self.busy {
            self.search.pending = true;
            return;
        }
        self.more_failed = false;
        self.stop_reload();
        let store = self.store.clone();
        let query = self.search.query.clone();
        let cancel = self.search.begin();
        let generation = self.reload_generation;
        self.loading = true;
        let task = cx.background_executor().spawn(async move {
            let names = Arc::new(store.search_names(&query, &cancel)?);
            let page = store.list_named_page(&names, 0)?;
            Ok::<_, String>((names, page))
        });
        self.reload = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.reload_generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((names, page)) => {
                        let unchanged = names == this.search.names
                            && this.rows.len() >= page.entries.len()
                            && this
                                .rows
                                .iter()
                                .zip(&page.entries)
                                .all(|(row, entry)| &row.entry == entry);
                        if !unchanged {
                            this.search.names = names;
                            this.load_page(page, cx);
                        }
                        this.sifting = false;
                    }
                    Err(error) => {
                        this.more_failed = true;
                        this.message = Some(crate::i18n::message(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(crate) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.rename.is_some() {
            return;
        }
        self.selected = self.search.names.iter().cloned().collect();
        self.anchor = None;
        cx.notify();
    }
    pub(crate) fn delete_selection(
        &mut self,
        _: &DeleteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.busy
            && !self.game.is_active(&self.name)
            && !self.selected.is_empty()
            && self.rename.is_none()
        {
            self.delete(window, cx);
        }
    }
    pub(crate) fn focus_search(
        &mut self,
        _: &FocusSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rename.is_some() {
            return;
        }
        self.search
            .input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }
    /// A world of the list. `columns` are the version and the last time it was played.
    fn row_view(
        &self,
        index: usize,
        row: &Row,
        (version, played_column): (bool, bool),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = theme::palette(cx);
        let selected = self.selected.contains(&row.entry.folder);
        let played = chrono::DateTime::from_timestamp_millis(row.entry.last_played)
            .filter(|_| row.entry.last_played > 0)
            .map(|v| {
                v.with_timezone(&chrono::Local)
                    .format("%d/%m/%Y\n%H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "—".into());
        let mut icon = div()
            .size(px(32.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.selection));
        icon = if let Some(image) = &row.icon {
            icon.child(img(image.clone()).size_full())
        } else {
            icon.child(crate::assets::icon("icons/package.svg", 20., p.muted, cx))
        };
        control(
            ("world", index),
            format!("{} | {}", row.entry.name, row.entry.folder),
            self.busy || self.rename.is_some(),
            move |this, window, cx| this.select(index, window.modifiers(), cx),
            cx,
        )
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_menu(index, event.position, window, cx);
                cx.stop_propagation();
            }),
        )
        .h(px(ROW))
        .w_full()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .border_0()
        .border_b_1()
        .border_color(rgb(p.border))
        .tab_stop(false)
        .when(
            crate::ui::keyboard_focused(&self.rows_focus, window)
                && self.cursor.or(self.anchor).unwrap_or(0) == index,
            |row| row.border_1().border_color(rgb(p.focus)),
        )
        .map(|view| {
            let rest = if index.is_multiple_of(2) {
                p.panel
            } else {
                p.background
            };
            crate::ui::motion::row(view, &row.entry.folder, selected, rest, cx)
        })
        .child(div().w(px(40.)).child(icon))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(row.entry.name.clone()),
        )
        .when(version, |view| {
            view.child(cell(row.entry.version.clone(), 110.).text_size(crate::ui::typography::xs()))
        })
        .when(played_column, |view| {
            view.child(
                cell(played, 130.)
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted)),
            )
        })
        .aria_description(
            row.entry
                .warning
                .clone()
                .unwrap_or_else(|| row.entry.folder.clone()),
        )
        .into_any_element()
    }
    fn load_page(&mut self, page: noxmera_core::worlds::WorldPage, cx: &mut Context<Self>) {
        if page.offset > 0 && page.offset != self.rows.len() {
            self.more_failed = true;
            self.message = Some("La lista cambió. Pulsa Refrescar.".into());
            return;
        }
        let mut kept = std::collections::HashMap::new();
        if page.offset == 0 {
            self.icon_task = None;
            let sifting = std::mem::take(&mut self.sifting) && crate::ui::motion::on(cx);
            if sifting {
                self.turn(&page, cx);
            }
            // The worlds that stay keep their picture.
            for row in self.rows.drain(..) {
                if let Some(icon) = row.icon {
                    match page.entries.contains(&row.entry) {
                        true => drop(kept.insert(row.entry.folder, icon)),
                        false => crate::images::release(icon, cx),
                    }
                }
            }
            self.selected.clear();
            self.anchor = None;
            self.offset = 0;
            self.scroll = UniformListScrollHandle::new();
            self.icon_range = 0..0;
        }
        self.total = page.total;
        if page.entries.is_empty() && self.rows.len() < self.total {
            self.more_failed = true;
        }
        self.rows.extend(page.entries.into_iter().map(|entry| Row {
            icon: kept.remove(&entry.folder),
            entry,
        }));
    }
    /// The worlds a search leaves out go and the ones that stay close the gap.
    fn turn(&mut self, page: &noxmera_core::worlds::WorldPage, cx: &gpui::App) {
        use crate::ui::sift::{Layout, View};
        let view = View::of(&self.scroll);
        let old = self.rows.iter().enumerate();
        let old = old.map(|(index, row)| (row.entry.folder.clone(), (row.clone(), index)));
        let new = page.entries.iter().map(|entry| entry.folder.clone());
        let (old, new) = (old.collect(), new.collect());
        self.sift
            .turn(Layout::rows(ROW), (view, old), (view.top(), new), cx);
    }
    fn ensure_range(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let icons = range.start / PAGE_SIZE * PAGE_SIZE..range.end.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        if self.icon_range != icons {
            self.load_icons(icons, cx);
        }
        if !self.busy
            && !self.loading
            && !self.more_failed
            && self.rows.len() < self.total
            && range.end.saturating_add(10) >= self.rows.len()
        {
            let offset = self.rows.len();
            let store = self.store.clone();
            let names = self.search.names.clone();
            self.job(
                move || store.list_named_page(&names, offset),
                |this, page, cx| this.load_page(page, cx),
                cx,
            );
        }
    }
    fn load_icons(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.icon_task = None;
        self.icon_range = range.clone();
        for (index, row) in self.rows.iter_mut().enumerate() {
            if !range.contains(&index)
                && let Some(icon) = row.icon.take()
            {
                crate::images::release(icon, cx);
            }
        }
        let worlds: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(index, row)| range.contains(index) && row.icon.is_none())
            .map(|(index, row)| (index, row.entry.folder.clone()))
            .collect();
        if worlds.is_empty() {
            return;
        }
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            worlds
                .into_iter()
                .filter_map(|(index, folder)| {
                    let bytes = store.icon(&folder).ok()??;
                    crate::images::decode_icon(bytes, 32)
                        .ok()
                        .map(|image| (index, image))
                })
                .collect::<Vec<_>>()
        });
        self.icon_task = Some(cx.spawn(async move |this, cx| {
            let images = task.await;
            let _ = this.update(cx, |this, cx| {
                for (index, image) in images {
                    if let Some(row) = this.rows.get_mut(index) {
                        row.icon = Some(Arc::new(RenderImage::new([image::Frame::new(image)])));
                    }
                }
                cx.notify();
            });
        }));
    }
    fn mutate(
        &mut self,
        work: impl FnOnce(&WorldStore) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let game = self.game.clone();
        let name = self.name.clone();
        self.job(
            move || {
                let _reservation = game.reserve_modification(&name)?;
                work(&store)
            },
            |this, message, cx| {
                this.refresh(this.offset, cx);
                this.message = Some(message);
            },
            cx,
        );
    }
    /// Arrows move the selection (Shift extends it); Space and Enter select.
    fn rows_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_keys::{list_key, step};
        if !self.rows_focus.is_focused(window) {
            return;
        }
        let Some((key, shift)) = list_key(event) else {
            return;
        };
        let Some(index) = step(self.cursor.or(self.anchor), self.rows.len(), key) else {
            return;
        };
        let modifiers = gpui::Modifiers {
            shift,
            ..Default::default()
        };
        self.select(index, modifiers, cx);
        self.cursor = Some(index);
        self.scroll
            .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
    fn select(&mut self, index: usize, modifiers: gpui::Modifiers, cx: &mut Context<Self>) {
        self.cursor = Some(index);
        if self.busy || self.rename.is_some() || index >= self.rows.len() {
            return;
        }
        if modifiers.shift {
            let anchor = self.anchor.unwrap_or(index);
            if !modifiers.platform && !modifiers.control {
                self.selected.clear();
            }
            for row in &self.rows[anchor.min(index)..=anchor.max(index)] {
                self.selected.insert(row.entry.folder.clone());
            }
        } else {
            let folder = self.rows[index].entry.folder.clone();
            if modifiers.platform || modifiers.control {
                if !self.selected.remove(&folder) {
                    self.selected.insert(folder);
                }
            } else {
                self.selected.clear();
                self.selected.insert(folder);
            }
            self.anchor = Some(index);
        }
        cx.notify();
    }
    fn add(&mut self, cx: &mut Context<Self>) {
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, "Añadir mundo (carpeta o ZIP)")),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if !paths.is_empty() {
                            this.add_worlds(paths, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.message = Some("No se pudo abrir el selector de archivos".into()),
                }
                if this.search.pending && !this.busy {
                    this.refresh(0, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// The selected world folders on the system clipboard. Pasting them here
    /// adds a copy with a free name ("World(2)"), as Explorer would.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = self.selected.iter().cloned().collect();
        if names.is_empty() {
            return;
        }
        let store = self.store.clone();
        self.job(
            move || {
                names
                    .iter()
                    .map(|name| store.world_path(name))
                    .collect::<Result<Vec<_>, _>>()
            },
            |this, paths, cx| {
                let count = paths.len();
                this.message = Some(match crate::file_clipboard::write_paths(paths, cx) {
                    Ok(()) => crate::i18n::localized_format!(
                        cx,
                        "Copied: {count}",
                        "Copiado: {count}",
                        count = count
                    )
                    .to_string(),
                    Err(error) => crate::i18n::message(cx, &error).to_string(),
                });
            },
            cx,
        );
    }
    /// World folders or ZIPs from the clipboard (or dropped), added like "Add".
    pub(crate) fn add_paths(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() || !self.list_available().paste {
            return;
        }
        self.add_worlds(paths, cx);
    }
    /// Adds the worlds that can be added and says why the others were not.
    fn add_worlds(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let game = self.game.clone();
        let name = self.name.clone();
        self.job(
            move || {
                let _reservation = game.reserve_modification(&name)?;
                let mut added = Vec::new();
                let mut refused = Vec::new();
                for path in &paths {
                    match store.add(path) {
                        Ok(world) => added.push(world),
                        Err(error) => {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            refused.push((name.into_owned(), error));
                        }
                    }
                }
                // One world alone: just its error, as always.
                if added.is_empty() && refused.len() == 1 {
                    return Err(refused.remove(0).1);
                }
                Ok((added, refused))
            },
            |this, (added, refused), cx| {
                this.refresh(this.offset, cx);
                this.message = Some(added_message(
                    &crate::i18n::text(cx, "Mundo añadido"),
                    &added,
                    &refused,
                    cx,
                ));
            },
            cx,
        );
    }
    fn open_folder(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.job(
            move || store.folder(),
            |this, path, cx| match gpui::http_client::Url::from_directory_path(path) {
                Ok(url) => cx.open_url(url.as_str()),
                Err(_) => this.message = Some("No se pudo abrir la carpeta".into()),
            },
            cx,
        );
    }
    fn open_menu(
        &mut self,
        index: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.rename.is_some() {
            return;
        }
        if let Some(row) = self.rows.get(index)
            && !self.selected.contains(&row.entry.folder)
        {
            self.select(index, gpui::Modifiers::default(), cx);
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
    pub(crate) fn list_available(&self) -> Available {
        let idle = !self.busy && self.rename.is_none();
        // A loaded world may be in use: changes wait for Minecraft to close.
        let free = idle && !self.game.is_active(&self.name);
        let some = !self.selected.is_empty();
        Available {
            open: false,
            open_folder: idle,
            rename: free && self.selected.len() == 1,
            copy: idle && some,
            paste: free,
            delete: free && some,
        }
    }
    /// The side panel's actions, in its order (as Prism does), plus Paste.
    fn list_entries(&self) -> Vec<Entry> {
        let available = self.list_available();
        let idle = !self.busy && self.rename.is_none();
        let single = self.selected.len() == 1;
        let free = idle && !self.game.is_active(&self.name);
        vec![
            Entry::item(
                "list-menu-add",
                ListAction::Extra(4),
                "Añadir",
                available.paste,
            ),
            Entry::rename(available.rename),
            Entry::copy(available.copy),
            Entry::paste(available.paste),
            Entry::delete(available.delete),
            Entry::Separator,
            Entry::item(
                "list-menu-datapacks",
                ListAction::Extra(0),
                "Data Packs",
                idle && single,
            ),
            Entry::item(
                "list-menu-seed",
                ListAction::Extra(1),
                "Copiar semilla",
                idle && single,
            ),
            Entry::item(
                "list-menu-backup",
                ListAction::Extra(2),
                "Hacer copia",
                free && !self.rows.is_empty(),
            ),
            Entry::item(
                "list-menu-backups",
                ListAction::Extra(3),
                "Copias",
                idle && single,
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
            ListAction::Rename => self.rename(window, cx),
            ListAction::Copy => self.copy(cx),
            ListAction::Paste => {
                let paths = crate::file_clipboard::read_paths(cx);
                self.add_paths(paths, cx);
            }
            ListAction::Delete => self.delete(window, cx),
            ListAction::Extra(0) => self.datapacks(cx),
            ListAction::Extra(1) => self.copy_seed(cx),
            ListAction::Extra(2) => self.backup_now(cx),
            ListAction::Extra(3) => self.open_backups(cx),
            ListAction::Extra(4) => self.add(cx),
            _ => {}
        }
    }
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        let menu = self.menu.clone()?;
        crate::ui::list_menu::render(
            menu,
            &self.menu_focus,
            self.list_entries(),
            crate::i18n::text(cx, "World actions"),
            |this: &mut Self, action, window, cx| {
                this.close_menu(window, cx);
                this.run_list_action(action, window, cx)
            },
            |this: &mut Self, window, cx| this.close_menu(window, cx),
            cx,
        )
    }
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self
            .rows
            .iter()
            .find(|r| self.selected.contains(&r.entry.folder))
        else {
            return;
        };
        let folder = row.entry.folder.clone();
        let name = row.entry.name.clone();
        let input = cx.new(|cx| TextInput::new("Nombre del mundo", 512, cx));
        input.update(cx, |input, cx| input.set_value(&name, cx));
        input.focus_handle(cx).focus(window, cx);
        self.rename = Some(Rename { folder, input });
        cx.notify();
    }
    fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.input.read(cx).value();
        let folder = rename.folder;
        self.restore_focus = true;
        self.mutate(
            move |store| {
                store
                    .rename(&folder, &name)
                    .map(|()| "Mundo renombrado".into())
            },
            cx,
        );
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
                    this.mutate(
                        move |store| store.remove(&names).map(|()| "Mundos eliminados".into()),
                        cx,
                    );
                }
                if this.search.pending && !this.busy {
                    this.refresh(0, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn copy_seed(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.selected.first().cloned() else {
            return;
        };
        let store = self.store.clone();
        self.job(
            move || store.seed(&folder),
            |this, seed, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(seed.to_string()));
                this.message = Some("Semilla copiada".into());
            },
            cx,
        );
    }
    fn datapacks(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.selected.first().cloned() else {
            return;
        };
        if let Some(handle) = self.packs.get(&folder)
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        self.packs.retain(|_, handle| handle.read(cx).is_ok());
        let instances = self.instances.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        let runtime = self.runtime.clone();
        let world = folder.clone();
        let title = format!(
            "Data Packs: {}",
            self.rows
                .iter()
                .find(|r| r.entry.folder == folder)
                .map_or(folder.as_str(), |r| &r.entry.name)
        );
        let bounds = gpui::Bounds::centered(None, gpui::size(px(1100.), px(700.)), cx);
        crate::window_state::open_in(
            "world-datapacks",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(620.), px(440.))),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    title: Some(title.clone().into()),
                    ..Default::default()
                }),
                app_id: Some("com.noxmera.native".into()),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let view = cx.new(|cx| {
                    let manager = cx
                        .new(|cx| ModManager::for_world(instances, name, world, game, runtime, cx));
                    manager.update(cx, |manager, cx| manager.watch_folder(cx));
                    PackWindow {
                        title: title.into(),
                        focus: cx.focus_handle(),
                        manager,
                    }
                });
                view.read(cx).focus.clone().focus(window, cx);
                view
            },
            move |this, result, cx| {
                match result {
                    Ok(handle) => {
                        this.packs.insert(folder, handle);
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                };
                cx.notify();
            },
        );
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
impl Focusable for WorldManager {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for WorldManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| menu);
        if self.restore_focus || window.focused(cx).is_none() {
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
        let version = table_width >= 330.;
        let played_column = table_width >= 490.;
        let columns = (version, played_column);
        self.sift.tick(window, cx);
        let gone = self
            .sift
            .gone(|(row, index)| self.row_view(*index, row, columns, window, cx));
        let action_columns = ((width + 8.) / 128.).floor().max(1.) as usize;
        let action_height = (10_usize.div_ceil(action_columns) as f32 * 48. + 48.).min(222.);
        let pane = cx.entity().downgrade();
        let locked = self.busy || self.game.is_active(&self.name) || self.rename.is_some();
        let single = self.selected.len() == 1;
        let mut actions = crate::ui::zone::zone(div(), &self.buttons_focus)
            // After the search in the Tab order (group 2; Launch is 3).
            .tab_group()
            .tab_index(2)
            .id("world-actions-scroll")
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
            .child(
                button(
                    "world-refresh",
                    crate::i18n::text(cx, "Refrescar"),
                    self.busy || self.rename.is_some(),
                    |this, _, cx| this.refresh(this.offset, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-add",
                    crate::i18n::text(cx, "Añadir"),
                    locked,
                    |this, _, cx| this.add(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-rename",
                    crate::i18n::text(cx, "Renombrar"),
                    locked || !single,
                    |this, window, cx| this.rename(window, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-copy",
                    crate::i18n::text(cx, "Copiar"),
                    !self.list_available().copy,
                    |this, _, cx| this.copy(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-delete",
                    crate::i18n::text(cx, "Eliminar"),
                    locked || self.selected.is_empty(),
                    |this, window, cx| this.delete(window, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-datapacks",
                    "Data Packs",
                    self.busy || !single || self.rename.is_some(),
                    |this, _, cx| this.datapacks(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-seed",
                    crate::i18n::text(cx, "Copiar semilla"),
                    self.busy || !single || self.rename.is_some(),
                    |this, _, cx| this.copy_seed(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-backup-now",
                    if crate::i18n::is_english(cx) {
                        "Back up"
                    } else {
                        "Hacer copia"
                    },
                    locked || self.rows.is_empty(),
                    |this, _, cx| this.backup_now(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "world-backups",
                    if crate::i18n::is_english(cx) {
                        "Backups"
                    } else {
                        "Copias"
                    },
                    self.busy || !single || self.rename.is_some(),
                    |this, _, cx| this.open_backups(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .when(!compact, |actions| {
                actions.child(div().h(px(1.0)).my_2().bg(rgb(p.border)))
            })
            .child(
                button(
                    "world-folder",
                    crate::i18n::text(cx, "Open folder"),
                    !self.list_available().open_folder,
                    |this, _, cx| this.open_folder(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            );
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
            .child(cell(crate::i18n::text(cx, "ICONO"), 40.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(crate::i18n::text(cx, "NOMBRE")),
            )
            .when(version, |header| {
                header.child(cell(crate::i18n::text(cx, "VERSIÓN"), 110.))
            })
            .when(played_column, |header| {
                header.child(cell(crate::i18n::text(cx, "Última partida"), 130.))
            });
        let table = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border))
            // A world folder or ZIP dropped from Explorer is added like "Add".
            .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| {
                style.border_color(rgb(p.focus))
            })
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.add_paths(paths.paths().to_vec(), cx)
            }))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(div().absolute().inset_0().overflow_hidden().children(gone))
                    .child(
                        uniform_list(
                            "world-list",
                            self.rows.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                                this.visible_range = range.clone();
                                cx.defer_in(window, |this, _, cx| {
                                    this.ensure_range(this.visible_range.clone(), cx)
                                });
                                range
                                    .map(|index| {
                                        let row = &this.rows[index];
                                        let view = this.row_view(index, row, columns, window, cx);
                                        this.sift.place(&row.entry.folder, view)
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
            );
        let count = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(p.muted))
            .child(div().w_full().child(crate::i18n::localized_format!(
                cx,
                "{} worlds | {} selected",
                "{} mundos | {} seleccionados",
                self.total,
                self.selected.len()
            )));
        actions = actions.child(count);
        if self.rows.is_empty() {
            actions = actions.child(div().text_color(rgb(p.muted)).child(
                crate::ui::progress::busy_or(
                    self.busy,
                    "worlds-loading",
                    crate::i18n::text(
                        cx,
                        if self.loading {
                            // A first read is quick: no text rather than a flash.
                            ""
                        } else if self.busy {
                            "Cargando…"
                        } else if !self.search.query.trim().is_empty() {
                            "Sin resultados"
                        } else {
                            "No hay mundos. Añade una carpeta o un ZIP."
                        },
                    ),
                    cx,
                ),
            ));
        }
        if let Some(row) = self
            .rows
            .iter()
            .find(|r| self.selected.contains(&r.entry.folder))
        {
            actions = actions.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(if row.entry.warning.is_some() {
                        p.warning
                    } else {
                        p.muted
                    }))
                    .child(
                        row.entry
                            .warning
                            .clone()
                            .unwrap_or_else(|| row.entry.folder.clone()),
                    ),
            );
        }
        if let Some(message) = &self.message {
            actions = actions.child(crate::ui::motion::notice(
                message,
                div()
                    .id("world-status")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, message.as_str()))
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, message.as_str())),
                cx,
            ));
        }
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
            .when(!crate::platform::OWN_TITLEBAR, |view| {
                view.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::text(cx, "Mundos")),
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
                            .child(table)
                            .when(!self.shared_search, |column| {
                                column.child(
                                    div()
                                        .debug_selector(|| "worlds-search".into())
                                        .w_full()
                                        .h(px(crate::ui::button::COMPACT_HEIGHT))
                                        .flex_shrink_0()
                                        .child(self.search.input.clone()),
                                )
                            }),
                    )
                    .child(actions),
            );
        let fading =
            crate::ui::closing::begin(self, crate::ui::closing::slot!(rename, rename_leaving), cx);
        if let Some(rename) = &self.rename {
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
                                .id("world-rename-dialog")
                                .role(Role::Dialog)
                                .track_focus(&self.rename_focus)
                                .tab_group()
                                .w((window.viewport_size().width - px(32.)).min(px(420.)))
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
                                .on_key_down(cx.listener(
                                    |this, event: &gpui::KeyDownEvent, _, cx| {
                                        if event.keystroke.key == "escape" {
                                            this.rename = None;
                                            this.restore_focus = true;
                                            cx.notify();
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(crate::ui::typography::lg())
                                        .child(crate::i18n::text(cx, "Renombrar mundo")),
                                )
                                .child(rename.input.clone())
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .child(
                                            button(
                                                "rename-world-cancel",
                                                crate::i18n::text(cx, "Cancelar"),
                                                false,
                                                |this, _, cx| {
                                                    this.rename = None;
                                                    this.restore_focus = true;
                                                    cx.notify();
                                                },
                                                cx,
                                            )
                                            .flex_1(),
                                        )
                                        .child(
                                            button(
                                                "rename-world-save",
                                                crate::i18n::text(cx, "Guardar"),
                                                false,
                                                |this, _, cx| this.save_rename(cx),
                                                cx,
                                            )
                                            .flex_1(),
                                        ),
                                ),
                            cx,
                        )),
                )
                .priority(2),
            );
        }
        crate::ui::closing::end(self, fading);
        root = root.children(crate::ui::closing::draw(
            self,
            crate::ui::closing::slot!(backups, backups_leaving),
            cx,
            |this, cx| this.render_backups(window, cx),
        ));
        root = root.children(self.render_menu(cx));
        root
    }
}
struct PackWindow {
    title: gpui::SharedString,
    focus: FocusHandle,
    manager: Entity<ModManager>,
}
impl Render for PackWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            self.manager.read(cx).focus_handle(cx).focus(window, cx);
        }
        let p = theme::palette(cx);
        div()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .p_4()
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .text_color(rgb(p.text))
            .bg(rgb(p.background))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .child(self.manager.clone())
            .map(|body| crate::platform::window_frame(self.title.clone(), None, body, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn copy_and_paste_add_a_world_with_a_free_name_and_the_menu_is_shared(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let saves = instances.directory("test").unwrap().join("saves");
        noxmera_core::worlds::create_test_world(&saves.join("World"), "World");
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(800.), px(500.)), |_, cx| {
            WorldManager::new(
                instances.clone(),
                "test".into(),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            this.select(0, gpui::Modifiers::default(), cx);
            this.run_list_action(ListAction::Copy, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            this.run_list_action(ListAction::Paste, window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        // Like Explorer: the pasted copy takes the next free name.
        assert!(saves.join("World(2)/level.dat").is_file());
        assert!(saves.join("World/level.dat").is_file());
        // A world that cannot be added does not stop the ones after it.
        let notes = root.path().join("notes.txt");
        std::fs::write(&notes, b"text").unwrap();
        view.update(cx, |this, _, cx| {
            this.add_paths(vec![notes, saves.join("World")], cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert!(saves.join("World(3)/level.dat").is_file());
        view.read_with(cx, |this, _| {
            let message = this.message.as_ref().unwrap();
            assert!(message.contains("World(3)") && message.contains("notes.txt"));
        })
        .unwrap();
        view.update(cx, |this, window, cx| {
            assert_eq!(this.total, 3);
            this.open_menu(0, gpui::point(px(100.), px(100.)), window, cx);
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        for id in [
            "list-menu-add",
            "list-menu-rename",
            "list-menu-copy",
            "list-menu-paste",
            "list-menu-delete",
            "list-menu-datapacks",
            "list-menu-open-folder",
        ] {
            assert!(visual.debug_bounds(id).is_some(), "{id}");
        }
    }
    #[gpui::test]
    fn world_filter_selects_and_trashes_only_matching_folders(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let saves = instances.directory("test").unwrap().join("saves");
        for i in 0..105 {
            std::fs::create_dir_all(saves.join(format!("world-{i:03}"))).unwrap();
        }
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(800.), px(500.)), |_, cx| {
            WorldManager::new(
                instances.clone(),
                "test".into(),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(this.total, 105);
            assert_eq!(this.rows.len(), 100);
            this.select_all(&SelectAll, window, cx);
            assert_eq!(this.selected.len(), 105);
            this.search
                .input
                .update(cx, |input, cx| input.set_value("world-10", cx));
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
        view.update(cx, |this, _, _| {
            assert_eq!(this.total, 5);
            assert_eq!(this.selected.len(), 5);
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "delete");
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert!(saves.join("world-099").is_dir());
        assert!(!saves.join("world-104").exists());
        assert_eq!(std::fs::read_dir(&saves).unwrap().count(), 100);
        // Deleted items go to the system Recycle Bin, not a folder in the instance.
        assert!(
            !instances
                .directory("test")
                .unwrap()
                .join(".noxmera-trash")
                .exists()
        );
        view.update(cx, |this, _, _| {
            assert_eq!(this.total, 0);
            assert!(this.selected.is_empty());
        })
        .unwrap();
    }
}
