//! Bounded local mod table: disk work off the UI thread, virtualized rows and small icons.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    editor_columns::EditorColumns,
    images,
    mod_browser::{BrowserEvent, ModBrowser},
    runtime::NetworkRuntime,
    theme,
    ui::button::button,
    ui::list_search::{DeleteSelection, FocusSearch, Search, SelectAll},
};
use gpui::{
    Context, FocusHandle, Focusable, IntoElement, Render, RenderImage, Role, Subscription, Task,
    UniformListScrollHandle, Window, WindowHandle, div, img, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::{
    InstanceStore,
    content::ContentKind,
    game::GameLauncher,
    launcher_settings::ContentOrder,
    mods::{ModEntry, ModPage, ModStore, is_enabled},
};
use std::{collections::BTreeSet, sync::Arc};
mod added;
#[cfg(test)]
mod added_tests;
mod columns;
mod details;
mod icons;
mod menu;
mod pack_issue;
mod pack_update;
mod question;
#[cfg(test)]
mod sort_tests;
mod status;
#[cfg(test)]
mod status_tests;
#[cfg(test)]
mod tests;
/// A read faster than this swaps the rows without showing "Loading…".
const SLOW_LOADING: std::time::Duration = std::time::Duration::from_millis(250);
#[derive(Clone)]
struct Row {
    entry: ModEntry,
    image: Option<Arc<RenderImage>>,
}
pub struct ModManager {
    store: ModStore,
    instances: InstanceStore,
    browser: Option<WindowHandle<ModBrowser>>,
    browser_subscription: Option<Subscription>,
    focus: FocusHandle,
    menu_focus: FocusHandle,
    menu: Option<menu::ModMenu>,
    /// The homepage of the row the menu opened on; kept after the menu closes.
    menu_homepage: Option<String>,
    name: String,
    game: GameLauncher,
    runtime: NetworkRuntime,
    rows: Vec<Row>,
    search: Search,
    shared_search: bool,
    columns: EditorColumns,
    _search_subscription: gpui::Subscription,
    selected: BTreeSet<String>,
    anchor: Option<usize>,
    /// The rows are one tab stop; arrows move `cursor` and the selection
    /// (`list_keys`). Shift keeps `anchor` as the start of the range.
    rows_focus: FocusHandle,
    /// The column of buttons: one zone, after the search in the Tab order.
    buttons_focus: FocusHandle,
    cursor: Option<usize>,
    /// Column titles (`columns`): one tab stop, arrows move `header_cursor`.
    header_focus: FocusHandle,
    header_cursor: usize,
    order: ContentOrder,
    order_saver: columns::OrderSaver,
    order_task: Option<Task<()>>,
    offset: usize,
    total: usize,
    busy: bool,
    question: Option<question::Question>,
    leaving: crate::ui::closing::Closing<question::Question>,
    message: Option<String>,
    /// The last download from the catalog, while nothing else changed here.
    undo: Option<u32>,
    /// Files the last "Add" left out (`added`).
    skipped: Option<noxmera_core::mods::Added>,
    skipped_leaving: crate::ui::closing::Closing<noxmera_core::mods::Added>,
    detail_file: Option<String>,
    detail_icon: Option<Arc<RenderImage>>,
    /// The mod in the box and its icon, as they were last drawn.
    detail: Option<(Row, Option<Arc<RenderImage>>)>,
    detail_leaving: crate::ui::closing::Closing<(Row, Option<Arc<RenderImage>>)>,
    detail_task: Option<Task<()>>,
    detail_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    detail_decode: Arc<futures::lock::Mutex<()>>,
    /// «Find the version on Modrinth» for a pack made for another version.
    pack_lookup: Option<pack_update::PackLookup>,
    /// The detail panel's buttons: one zone.
    detail_focus: FocusHandle,
    task: Option<Task<()>>,
    icon_task: Option<Task<()>>,
    icon_range: std::ops::Range<usize>,
    icon_cache: std::collections::HashMap<String, icons::CachedIcon>,
    icon_generation: u64,
    icon_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    image_activity: Option<Subscription>,
    window_active: bool,
    visible: bool,
    images_suspended: bool,
    inactive_task: Option<Task<()>>,
    more_failed: bool,
    /// Background folder read (`refresh`); the rows stay visible meanwhile.
    reload: Option<Task<()>>,
    /// Own watch of the folder, for a list in its own window.
    folder_watch: Option<Task<()>>,
    reload_generation: u64,
    loading: bool,
    slow_loading: bool,
    /// Catalog icons for files without one of their own (shader packs).
    remote_icons: std::collections::HashMap<String, icons::RemoteIcon>,
    remote_task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    visible_range: std::ops::Range<usize>,
    /// Rows leaving and coming back after a search (`sifting`: the next read answers one).
    sift: crate::ui::sift::Sift<Row>,
    sifting: bool,
    view_width: f32,
    view_height: f32,
}
impl ModManager {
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
        Self::for_content(instances, name, game, runtime, ContentKind::Mod, cx)
    }
    pub fn for_content(
        instances: InstanceStore,
        name: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        kind: ContentKind,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = ModStore::for_content(instances.clone(), name.clone(), kind);
        Self::with_store(store, instances, name, game, runtime, cx)
    }
    pub fn for_world(
        instances: InstanceStore,
        name: String,
        world: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = ModStore::for_world(instances.clone(), name.clone(), world);
        Self::with_store(store, instances, name, game, runtime, cx)
    }
    fn with_store(
        store: ModStore,
        instances: InstanceStore,
        name: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            this.cancel_icons();
            this.inactive_task = None;
            this.clear_images(cx);
        })
        .detach();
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
            store,
            instances,
            browser: None,
            browser_subscription: None,
            focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            rows_focus: cx.focus_handle().tab_stop(true),
            buttons_focus: cx.focus_handle(),
            cursor: None,
            // Reached with ↑ from the first row: Tab goes straight to the rows.
            header_focus: cx.focus_handle(),
            header_cursor: 1,
            order: columns::saved_order(cx).unwrap_or_default(),
            order_saver: Default::default(),
            order_task: None,
            menu: None,
            menu_homepage: None,
            name,
            game,
            runtime,
            rows: vec![],
            search,
            shared_search: false,
            columns: EditorColumns::default(),
            _search_subscription: search_subscription,
            selected: BTreeSet::new(),
            anchor: None,
            offset: 0,
            total: 0,
            busy: false,
            question: None,
            leaving: Default::default(),
            message: None,
            undo: None,
            skipped: None,
            skipped_leaving: Default::default(),
            detail_file: None,
            detail_icon: None,
            detail: None,
            detail_leaving: Default::default(),
            detail_task: None,
            detail_cancel: None,
            detail_decode: Arc::new(futures::lock::Mutex::new(())),
            pack_lookup: None,
            detail_focus: cx.focus_handle(),
            task: None,
            icon_task: None,
            icon_range: 0..0,
            icon_cache: Default::default(),
            icon_generation: 0,
            icon_cancel: None,
            image_activity: None,
            window_active: true,
            visible: true,
            images_suspended: false,
            inactive_task: None,
            more_failed: false,
            reload: None,
            folder_watch: None,
            reload_generation: 0,
            loading: false,
            slow_loading: false,
            remote_icons: Default::default(),
            remote_task: None,
            scroll: UniformListScrollHandle::new(),
            visible_range: 0..0,
            sift: Default::default(),
            sifting: false,
            view_width: 0.,
            view_height: 0.,
        };
        this.refresh(0, cx);
        this
    }
    fn open_download(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.browser
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let store = self.instances.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        let runtime = self.runtime.clone();
        let kind = self.store.kind();
        let bounds = gpui::Bounds::centered(None, gpui::size(px(980.), px(650.)), cx);
        let title = crate::i18n::localized_format!(
            cx,
            "Download {}: {name}",
            "Descargar {}: {name}",
            crate::i18n::text(cx, kind.label()),
            name = name
        );
        crate::window_state::open_in(
            "content-download",
            cx,
            gpui::WindowOptions {
                kind: gpui::WindowKind::Normal,
                is_resizable: true,
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(780.), px(530.))),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    title: Some(title.into()),
                    ..Default::default()
                }),
                app_id: Some("com.noxmera.native".into()),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let browser =
                    cx.new(|cx| ModBrowser::new(store, name, game, runtime, kind, window, cx));
                browser.focus_handle(cx).focus(window, cx);
                browser
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => {
                        if let Ok(browser) = handle.entity(cx) {
                            this.browser_subscription = Some(cx.subscribe(
                                &browser,
                                |this, _, event: &BrowserEvent, cx| {
                                    if let BrowserEvent::Installed(count, undo) = event {
                                        let text = crate::i18n::localized_format!(
                                            cx,
                                            "Files installed: {count}",
                                            "Archivos instalados: {count}",
                                            count = count
                                        );
                                        this.changed(text, *undo, cx);
                                    } else {
                                        this.browser = None;
                                        this.browser_subscription = None;
                                        this.refresh(this.offset, cx);
                                    }
                                    cx.notify();
                                },
                            ));
                        }
                        this.browser = Some(handle);
                    }
                    Err(error) => this.message = Some(error.to_string()),
                }
                cx.notify();
            },
        );
    }
    fn render_summary(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        let count = crate::i18n::localized_format!(
            cx,
            "{} files | {} selected",
            "{} archivos | {} seleccionados",
            self.total,
            self.selected.len()
        );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .w_full()
            .flex_shrink_0()
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(p.muted))
            .child(
                div()
                    .id("mods-count")
                    .debug_selector(|| "mods-count".into())
                    .role(Role::Label)
                    .aria_label(count.clone())
                    .child(count),
            )
            .when_some(self.message.as_ref(), |view, message| {
                let label = crate::i18n::text(cx, message);
                view.child(crate::ui::motion::notice(
                    message,
                    div()
                        .id("mods-status")
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .text_color(rgb(p.warning))
                        .child(label),
                    cx,
                ))
            })
            .when_some(self.undo.filter(|_| !self.busy), |view, id| {
                view.child(
                    div().flex().child(
                        crate::ui::button::button(
                            "mods-undo",
                            crate::i18n::tr(cx, "Undo", "Deshacer"),
                            self.game.is_active(&self.name),
                            move |this: &mut Self, _, cx| this.undo_change(id, cx),
                            cx,
                        )
                        .w_full()
                        .debug_selector(|| "mods-undo".into()),
                    ),
                )
            })
    }
    /// Another window changed the mods: read them again, and offer to undo it.
    pub(crate) fn changed(&mut self, text: String, undo: Option<u32>, cx: &mut Context<Self>) {
        self.refresh(self.offset, cx);
        self.undo = undo;
        self.message = Some(text);
        cx.notify();
    }
    /// The change that «Deshacer» would take back now.
    pub(crate) fn undoable(&self) -> Option<u32> {
        self.undo
    }
    /// Takes back the last download: what it replaced returns.
    fn undo_change(&mut self, id: u32, cx: &mut Context<Self>) {
        self.mutate(
            move |store| store.undo_change(id),
            |this, _, cx| {
                this.message = Some(crate::i18n::tr(
                    cx,
                    "The last change was undone.",
                    "Se deshizo el último cambio.",
                ));
            },
            false,
            false,
            cx,
        );
    }
    pub fn release_thumbnails(&mut self, cx: &mut Context<Self>) {
        self.cancel_icons();
        self.icon_range = 0..0;
        self.clear_images(cx);
        // Nor what is on its way out keeps a picture.
        self.detail = None;
        self.detail_leaving = Default::default();
        self.sift = Default::default();
    }
    fn clear_images(&mut self, cx: &mut gpui::App) {
        self.clear_detail(cx);
        let mut images = self
            .icon_cache
            .drain()
            .filter_map(|(_, entry)| entry.image)
            .collect::<Vec<_>>();
        for row in &mut self.rows {
            if let Some(image) = row.image.take() {
                images.push(image);
            }
        }
        let mut seen = BTreeSet::new();
        for image in images {
            if seen.insert(Arc::as_ptr(&image) as usize) {
                crate::images::release(image, cx);
            }
        }
    }
    fn load_page(&mut self, page: ModPage, cx: &mut Context<Self>) {
        let append = page.offset > 0;
        if append && page.offset != self.rows.len() {
            self.more_failed = true;
            self.message = Some("La lista cambió. Pulsa Refrescar.".into());
            return;
        }
        if !append {
            self.cancel_icons();
            self.clear_detail(cx);
            self.rows.clear();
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
        self.rows.extend(
            page.entries
                .into_iter()
                .map(|entry| Row { entry, image: None }),
        );
        self.load_icons(self.icon_range.clone(), cx);
    }
    fn ensure_range(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let icons = images::retained_range(range.clone(), self.rows.len());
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
            // A reload read before this job would undo it: read again afterwards.
            self.stop_reload();
            self.search.pending = true;
        }
        let operation = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = operation.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(error) => {
                        this.more_failed = true;
                        this.message = Some(error);
                    }
                }
                if this.search.pending && !this.busy {
                    this.refresh(0, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Re-read the folder when the tab is shown again; a read already in
    /// flight (first load, prefetch) is enough.
    pub fn refresh_current(&mut self, cx: &mut Context<Self>) {
        if !self.loading {
            self.refresh(self.offset, cx);
        }
    }
    /// Where the list reads from (`folder_watch`).
    pub(crate) fn watched_folder(&self) -> crate::folder_watch::Locate {
        let store = self.store.clone();
        Box::new(move || store.location())
    }
    /// What a drag out of the list carries: the selection when `file` is part of it.
    pub(crate) fn dragged_paths(&self, file: &str) -> Vec<std::path::PathBuf> {
        let Some(folder) = self.store.location() else {
            return Vec::new();
        };
        if self.selected.contains(file) {
            self.selected.iter().map(|name| folder.join(name)).collect()
        } else {
            vec![folder.join(file)]
        }
    }
    /// The folder changed outside the launcher; `false` to be told again later.
    pub(crate) fn folder_changed(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy || self.loading || self.menu.is_some() || self.question.is_some() {
            return false;
        }
        self.refresh_current(cx);
        true
    }
    /// Which zone has the keyboard, for the Tab order tests.
    #[cfg(test)]
    pub(crate) fn keyboard_spot(&self, window: &Window, cx: &gpui::App) -> &'static str {
        use gpui::Focusable as _;
        if self.rows_focus.is_focused(window) {
            "rows"
        } else if self.header_focus.is_focused(window) {
            "header"
        } else if self.buttons_focus.contains_focused(window, cx) {
            "buttons"
        } else if self
            .search
            .input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            "search"
        } else {
            "elsewhere"
        }
    }
    #[cfg(test)]
    pub(crate) fn list_total(&self) -> usize {
        self.total
    }
    pub(crate) fn watch_folder(&mut self, cx: &mut Context<Self>) {
        self.folder_watch = Some(crate::folder_watch::watch(
            cx,
            |this, _| Some(this.watched_folder()),
            Self::folder_changed,
        ));
    }
    fn stop_reload(&mut self) {
        self.reload_generation = self.reload_generation.wrapping_add(1);
        self.reload = None;
        self.loading = false;
        self.slow_loading = false;
    }
    /// Reads the folder in the background while the current rows stay on
    /// screen, then swaps them in place: no empty table, no "Loading…" and no
    /// disabled buttons for a fast read, which is what made tabs flicker.
    fn refresh(&mut self, _: usize, cx: &mut Context<Self>) {
        self.menu = None;
        if self.busy {
            self.search.pending = true;
            return;
        }
        self.more_failed = false;
        self.stop_reload();
        // Another list (or tab) may have changed the shared order meanwhile.
        if let Some(order) = columns::saved_order(cx) {
            self.order = order;
        }
        let store = self.store.clone();
        let query = self.search.query.clone();
        let cancel = self.search.begin();
        let order = self.order;
        // Every row is read to order the list by any column; files that did
        // not change reuse the metadata already on screen.
        let known: std::collections::HashMap<String, ModEntry> = self
            .rows
            .iter()
            .map(|row| (row.entry.file_name.clone(), row.entry.clone()))
            .collect();
        let generation = self.reload_generation;
        self.loading = true;
        let operation = cx.background_executor().spawn(async move {
            let entries = store.list_sorted(&query, order, &known, &cancel)?;
            let names = Arc::new(
                entries
                    .iter()
                    .map(|entry| entry.file_name.clone())
                    .collect::<Vec<_>>(),
            );
            let page = ModPage {
                total: entries.len(),
                offset: 0,
                entries,
            };
            Ok::<_, String>((names, page))
        });
        let slow = cx.background_executor().timer(SLOW_LOADING);
        self.reload = Some(cx.spawn(async move |this, cx| {
            let operation = std::pin::pin!(operation);
            let slow = std::pin::pin!(slow);
            let result = match futures::future::select(operation, slow).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right(((), operation)) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.reload_generation == generation {
                            this.slow_loading = true;
                            cx.notify();
                        }
                    });
                    operation.await
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.reload_generation != generation {
                    return;
                }
                this.loading = false;
                this.slow_loading = false;
                match result {
                    Ok((names, page)) => this.replace_rows(names, page, cx),
                    Err(error) => {
                        this.more_failed = true;
                        this.message = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Swap in freshly read rows, keeping decoded icons, the selection, the
    /// keyboard cursor and the scroll position for files that are still listed.
    fn replace_rows(&mut self, names: Arc<Vec<String>>, page: ModPage, cx: &mut Context<Self>) {
        let name_at = |rows: &[Row], index: Option<usize>| {
            index
                .and_then(|i| rows.get(i))
                .map(|row| row.entry.file_name.clone())
        };
        let anchor = name_at(&self.rows, self.anchor);
        let cursor = name_at(&self.rows, self.cursor);
        let sifting = std::mem::take(&mut self.sifting) && crate::ui::motion::on(cx);
        let shown = sifting.then(|| {
            let rows = self.rows.iter();
            let rows = rows.map(|row| (row.entry.file_name.clone(), row.clone()));
            (crate::ui::sift::View::of(&self.scroll), rows.collect())
        });
        let mut images: std::collections::HashMap<String, Row> = self
            .rows
            .drain(..)
            .map(|row| (row.entry.file_name.clone(), row))
            .collect();
        self.rows = page
            .entries
            .into_iter()
            .map(|entry| {
                let image = images
                    .remove(&entry.file_name)
                    .filter(|old| old.entry.file_stamp == entry.file_stamp)
                    .and_then(|old| old.image);
                Row { entry, image }
            })
            .collect();
        if let Some(shown) = shown {
            let rows = self.rows.iter().map(|row| row.entry.file_name.clone());
            let now = (shown.0, rows.collect());
            let layout = crate::ui::sift::Layout::rows(row_height());
            self.sift.turn(layout, shown, now, cx);
        }
        self.total = page.total;
        self.offset = 0;
        if self.rows.is_empty() && self.total > 0 {
            self.more_failed = true;
        }
        let listed: BTreeSet<&String> = names.iter().collect();
        self.selected.retain(|name| listed.contains(name));
        self.search.names = names;
        let position = |name: Option<String>, rows: &[Row]| {
            name.and_then(|name| rows.iter().position(|row| row.entry.file_name == name))
        };
        self.anchor = position(anchor, &self.rows);
        self.cursor = position(cursor, &self.rows);
        self.cancel_icons();
        self.update_detail(cx);
        self.load_icons(self.icon_range.clone(), cx);
    }
    pub(crate) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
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
        if self.can_change_files() && !self.selected.is_empty() {
            self.delete(window, cx);
        }
    }
    pub(crate) fn focus_search(
        &mut self,
        _: &FocusSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search
            .input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }
    fn select(&mut self, index: usize, modifiers: gpui::Modifiers, cx: &mut Context<Self>) {
        if self.busy || index >= self.rows.len() {
            return;
        }
        self.cursor = Some(index);
        if modifiers.shift {
            let start = self.anchor.unwrap_or(index);
            if !modifiers.platform && !modifiers.control {
                self.selected.clear();
            }
            for row in &self.rows[start.min(index)..=start.max(index)] {
                self.selected.insert(row.entry.file_name.clone());
            }
        } else {
            let name = self.rows[index].entry.file_name.clone();
            if modifiers.platform || modifiers.control {
                if !self.selected.remove(&name) {
                    self.selected.insert(name);
                }
            } else {
                self.selected.clear();
                self.selected.insert(name);
            }
            self.anchor = Some(index);
        }
        cx.notify();
    }
    /// Add and Delete work with Minecraft open (see `status::request_change`),
    /// but not while the instance is being prepared or changed elsewhere.
    fn can_mutate(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy || self.question.is_some() {
            return false;
        }
        if !self.can_change_files() {
            self.message = Some("Espera a que termine la operación actual".into());
            cx.notify();
            return false;
        }
        true
    }
    fn mutate<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&ModStore) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        allow_running: bool,
        hide_warning: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.can_mutate(cx) {
            return;
        }
        self.undo = None;
        let store = self.store.clone();
        let game = self.game.clone();
        let name = self.name.clone();
        let root = self.instances.paths().root().to_owned();
        self.job(
            move || {
                let _reservation = game.reserve_file_change(&name, allow_running)?;
                let result = work(&store)?;
                Ok((result, Self::hide_live_warning(&root, hide_warning)))
            },
            |this, (result, preference), cx| {
                this.refresh(0, cx);
                this.message = Some("Archivos actualizados".into());
                done(this, result, cx);
                this.apply_hidden_warning(preference, cx);
            },
            cx,
        );
    }
    fn toggle(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let names: Vec<_> = self
            .selected
            .iter()
            .filter(|name| is_enabled(name) != enabled)
            .cloned()
            .collect();
        if !names.is_empty() {
            self.set_enabled_files(names, enabled, cx);
        }
    }
    /// Arrows move the selection (Shift extends it), Space switches the mod on
    /// or off, Enter selects. Ctrl+A and Delete stay list actions.
    fn rows_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_keys::{ListKey, list_key, step};
        if !self.rows_focus.is_focused(window) || self.busy {
            return;
        }
        let Some((key, shift)) = list_key(event) else {
            return;
        };
        if key == ListKey::Up && !shift && self.cursor.or(self.anchor).is_none_or(|at| at == 0) {
            self.header_focus.focus(window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(index) = step(self.cursor.or(self.anchor), self.rows.len(), key) else {
            return;
        };
        if key == ListKey::Toggle {
            let row = &self.rows[index].entry;
            self.toggle_file(row.file_name.clone(), !row.enabled, cx);
        } else {
            let modifiers = gpui::Modifiers {
                shift,
                ..Default::default()
            };
            self.select(index, modifiers, cx);
            self.scroll
                .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn toggle_file(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        self.set_enabled_files(vec![name], enabled, cx);
    }
    fn add(&mut self, cx: &mut Context<Self>) {
        if !self.can_mutate(cx) {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(crate::i18n::text(
                cx,
                if self.store.kind() == ContentKind::Mod {
                    "Añadir mods (.jar)"
                } else {
                    "Añadir packs (.zip)"
                },
            )),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => this.request_change(status::LiveChange::Add(paths), cx),
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.message = Some(error.to_string()),
                    Err(error) => this.message = Some(error.to_string()),
                }
                if this.search.pending && !this.busy {
                    this.refresh(0, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() || !self.can_mutate(cx) {
            return;
        }
        let names: Vec<_> = self.selected.iter().cloned().collect();
        if self.store.kind() != ContentKind::Mod {
            let answer = Self::delete_prompt(&names, window, cx);
            self.delete_when(answer, names, cx);
            return;
        }
        // Other mods may need them, or stay behind without use: that dialog also
        // confirms the deletion, like the one for an open Minecraft.
        let window = window.window_handle();
        let change = status::LiveChange::Remove {
            names: names.clone(),
            disable: vec![],
        };
        self.look_ahead(
            change,
            move |this, change, ahead, cx| {
                if !ahead.after.is_empty() || this.game_running() && this.warns_live_changes(cx) {
                    this.ask_or_run(change, ahead, cx);
                    return;
                }
                let answer =
                    window.update(cx, |_, window, cx| Self::delete_prompt(&names, window, cx));
                if let Ok(answer) = answer {
                    this.delete_when(answer, names, cx);
                }
            },
            cx,
        );
    }
    fn delete_prompt(
        names: &[String],
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> futures::channel::oneshot::Receiver<usize> {
        let name = names.first().filter(|_| names.len() == 1);
        crate::ui::delete_prompt::confirm(window, name.map(String::as_str), names.len(), cx)
    }
    fn delete_when(
        &mut self,
        answer: futures::channel::oneshot::Receiver<usize>,
        names: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if answer == Ok(crate::ui::delete_prompt::DELETE) {
                    let disable = vec![];
                    let change = status::LiveChange::Remove { names, disable };
                    this.ask_or_run(change, Default::default(), cx);
                }
                if this.search.pending && !this.busy {
                    this.refresh(0, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected.len() != 1 {
            return;
        }
        let name = self.selected.first().unwrap().clone();
        let store = self.store.clone();
        self.job(
            move || store.folder(false),
            move |this, folder, cx| {
                let chooser = cx.prompt_for_new_path(&folder, Some(&name));
                this.busy = true;
                this.task = Some(cx.spawn(async move |this, cx| {
                    let result = chooser.await;
                    let _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok(Ok(Some(target))) => {
                                let store = this.store.clone();
                                this.job(
                                    move || store.export(&name, &target),
                                    |this, (), _| this.message = Some("Archivo exportado".into()),
                                    cx,
                                );
                            }
                            Ok(Ok(None)) => {}
                            Ok(Err(error)) => this.message = Some(error.to_string()),
                            Err(error) => this.message = Some(error.to_string()),
                        }
                        if this.search.pending && !this.busy {
                            this.refresh(0, cx);
                        }
                        cx.notify();
                    });
                }));
            },
            cx,
        );
    }
    fn open_folder(&mut self, configs: bool, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.job(
            move || store.folder(configs),
            |this, path, cx| match gpui::http_client::Url::from_directory_path(path) {
                Ok(url) => cx.open_url(url.as_str()),
                Err(_) => this.message = Some("No se pudo abrir la carpeta".into()),
            },
            cx,
        );
    }
}
/// What a row looks like, for the ones in the list and the ones leaving it.
fn row_height() -> f32 {
    crate::ui::typography::grow(48.)
}
fn row_shape<E: Styled>(row: E, cx: &gpui::App) -> E {
    let palette = theme::palette(cx);
    row.w_full()
        .h(px(row_height()))
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_none()
        .border_0()
        .border_b_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.elevated))
}
fn row_icon(row: &Row, cx: &gpui::App) -> gpui::Div {
    let icon = div()
        .size(px(30.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_none()
        .overflow_hidden()
        .bg(rgb(theme::palette(cx).selection));
    match &row.image {
        Some(image) => icon.child(img(image.clone()).size(px(30.0))),
        None => {
            let first = row.entry.name.chars().next().unwrap_or('?');
            icon.child(first.to_uppercase().to_string())
        }
    }
}
fn row_mark(entry: &ModEntry, locked: bool) -> crate::ui::tick::Tick {
    // The same file, enabled or not.
    let file = entry.file_name.trim_end_matches(".disabled").to_owned();
    crate::ui::tick::tick(file, entry.enabled, crate::ui::tick::Tone::Item).disabled(locked)
}
/// The version, date and author, those of `shown`.
fn row_columns<E: ParentElement>(
    mut view: E,
    entry: &ModEntry,
    [version, modified, author]: [bool; 3],
    cx: &gpui::App,
) -> E {
    let muted = rgb(theme::palette(cx).muted);
    let or_dash = |text: &String| match text.is_empty() {
        true => "—".to_owned(),
        false => text.clone(),
    };
    if version {
        view = view.child(
            cell(
                or_dash(&entry.version),
                columns::width(columns::VERSION_WIDTH),
            )
            .text_size(crate::ui::typography::xs()),
        );
    }
    if modified {
        view = view.child(
            cell(date(entry.modified), columns::width(columns::DATE_WIDTH))
                .text_size(crate::ui::typography::xs())
                .text_color(muted),
        );
    }
    if author {
        view = view.child(
            cell(
                or_dash(&entry.authors),
                columns::width(columns::AUTHOR_WIDTH),
            )
            .text_size(crate::ui::typography::xs())
            .text_color(muted),
        );
    }
    view
}
/// A row a search left out, going away: only its looks.
fn gone_row(row: &Row, locked: bool, shown: [bool; 3], cx: &gpui::App) -> gpui::AnyElement {
    let status = div()
        .w(px(columns::width(columns::STATUS_WIDTH)))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .child(row_mark(&row.entry, locked));
    let icon = div()
        .w(px(columns::width(columns::ICON_WIDTH)))
        .flex_shrink_0()
        .child(row_icon(row, cx));
    let name = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .font_weight(gpui::FontWeight::MEDIUM)
        .child(row.entry.name.clone());
    let view = row_shape(div(), cx).child(status).child(icon).child(name);
    row_columns(view, &row.entry, shown, cx).into_any_element()
}
fn cell(text: String, width: f32) -> gpui::Div {
    div()
        .w(px(width))
        .min_w_0()
        .flex_shrink_0()
        .overflow_hidden()
        .text_ellipsis()
        .child(text)
}
fn date(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%d/%m/%Y\n%H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}
impl Focusable for ModManager {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for ModManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.focus_question(window, cx);
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| &menu.list);
        if self.image_activity.is_none() {
            cx.defer_in(window, |this, window, cx| this.watch_window(window, cx));
        }
        let palette = theme::palette(cx);
        let detail_file = self.detail_row().map(|row| &row.entry.file_name);
        if !self.images_suspended && self.detail_file.as_ref() != detail_file {
            cx.defer_in(window, |this, _, cx| this.update_detail(cx));
        }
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
        let version = table_width >= columns::width(340.);
        let date_column = table_width >= columns::width(460.);
        let author = table_width >= columns::width(590.);
        let action_count: usize = match self.store.kind() {
            ContentKind::Mod => 9,
            ContentKind::DataPack => 7,
            _ => 8,
        };
        let action_columns = ((width + 8.) / 128.).floor().max(1.) as usize;
        let height = if self.view_height > 0. {
            self.view_height
        } else {
            (f32::from(window.viewport_size().height) - 134.).max(1.)
        };
        let action_height = (action_count.div_ceil(action_columns) as f32 * 48. + 48.)
            .min((height * 0.28).clamp(80., 174.));
        let detail_height = (height
            - if compact { action_height + 12. } else { 0. }
            - if self.shared_search {
                0.
            } else {
                crate::ui::button::COMPACT_HEIGHT + 8.
            }
            - 8.
            - 80.)
            .clamp(40., 112.);
        let pane = cx.entity().downgrade();
        let locked = !self.can_change_files();
        let status_locked = locked;
        let has_enabled = self.selected.iter().any(|name| is_enabled(name));
        let has_disabled = self.selected.iter().any(|name| !is_enabled(name));
        let mut actions = crate::ui::zone::zone(div(), &self.buttons_focus)
            // After the search in the Tab order (group 2; Launch is 3).
            .tab_group()
            .tab_index(2)
            .id(("mods-actions-scroll", self.store.kind() as usize))
            .debug_selector(|| "mods-actions".into())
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
                    "mods-refresh",
                    crate::i18n::text(cx, "Refrescar"),
                    self.busy,
                    |this, _, cx| this.refresh(this.offset, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .when(self.store.kind() != ContentKind::DataPack, |actions| {
                actions.child(
                    button(
                        "mods-download",
                        crate::i18n::text(cx, "Descargar"),
                        self.busy,
                        |this, window, cx| this.open_download(window, cx),
                        cx,
                    )
                    .w(px(if compact { 120. } else { self.columns.actions }))
                    .flex_shrink_0(),
                )
            })
            .child(
                button(
                    "mods-add",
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
                    "mods-delete",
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
                    "mods-enable",
                    crate::i18n::text(cx, "Activar"),
                    status_locked || !has_disabled,
                    |this, _, cx| this.toggle(true, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "mods-disable",
                    crate::i18n::text(cx, "Desactivar"),
                    status_locked || !has_enabled,
                    |this, _, cx| this.toggle(false, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .child(
                button(
                    "mods-export",
                    crate::i18n::text(cx, "Exportar"),
                    self.busy || self.selected.len() != 1,
                    |this, _, cx| this.export(cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .when(!compact, |actions| {
                actions.child(div().h(px(1.0)).my_2().bg(rgb(palette.border)))
            })
            .child(
                button(
                    "mods-folder",
                    crate::i18n::text(cx, "Open folder"),
                    self.busy,
                    |this, _, cx| this.open_folder(false, cx),
                    cx,
                )
                .w(px(if compact { 120. } else { self.columns.actions }))
                .flex_shrink_0(),
            )
            .when(self.store.kind() == ContentKind::Mod, |actions| {
                actions.child(
                    button(
                        "mods-configs",
                        "Configs",
                        self.busy,
                        |this, _, cx| this.open_folder(true, cx),
                        cx,
                    )
                    .debug_selector(|| "mods-configs".into())
                    .w(px(if compact { 120. } else { self.columns.actions }))
                    .flex_shrink_0(),
                )
            });
        actions = actions.child(self.render_summary(cx));
        if self.busy || self.slow_loading {
            actions = actions.child(
                div()
                    .w(px(80.))
                    .flex_shrink_0()
                    .child(crate::ui::progress::bar("mods-busy", None, cx)),
            );
        }
        let sort_columns = Self::sort_columns(version, date_column, author);
        let header = self.render_header(&sort_columns, window, cx);
        let table = div()
            .debug_selector(|| "mods-table".into())
            .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| {
                style.border_color(rgb(palette.focus))
            })
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.add_external(paths.paths().to_vec(), cx)
            }))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(palette.border))
            .rounded_none()
            .overflow_hidden()
            .children(self.skipped_notice(window, cx))
            .child(header);
        let shown = [version, date_column, author];
        self.sift.tick(window, cx);
        let gone = self
            .sift
            .gone(|row| gone_row(row, status_locked, shown, cx));
        let cleared = self.sift.cleared();
        // The rows a search leaves out fade under the list, where they were.
        let body = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().absolute().inset_0().overflow_hidden().children(gone));
        let body = if self.rows.is_empty() {
            body.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .text_center()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(palette.muted))
                    .opacity(cleared)
                    // A fast first read shows nothing rather than flashing "Loading…".
                    .when(!self.loading || self.slow_loading || self.busy, |empty| {
                        empty.child(crate::ui::progress::busy_or(
                            self.busy || self.slow_loading,
                            "mods-loading",
                            crate::i18n::text(
                                cx,
                                if self.busy || self.slow_loading {
                                    "Cargando…"
                                } else if !self.search.query.trim().is_empty() {
                                    "Sin resultados"
                                } else if self.store.kind() != ContentKind::Mod {
                                    "No hay packs. Usa Añadir para importar archivos .zip."
                                } else {
                                    "No hay mods. Usa Añadir para importar archivos .jar."
                                },
                            ),
                            cx,
                        ))
                    }),
            )
        } else {
            body.child(
                uniform_list(
                    "mods-list",
                    self.rows.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let palette = theme::palette(cx);
                        this.visible_range = range.clone();
                        cx.defer_in(window, |this, _, cx| {
                            this.ensure_range(this.visible_range.clone(), cx)
                        });
                        range
                            .map(|index| {
                                let row = &this.rows[index];
                                let selected = this.selected.contains(&row.entry.file_name);
                                let icon = row_icon(row, cx);
                                let label = crate::i18n::localized_format!(
                                    cx,
                                    "Select {}",
                                    "Seleccionar {}",
                                    row.entry.name
                                );
                                let pack_note = row
                                    .entry
                                    .pack_issue
                                    .as_ref()
                                    .map(|issue| pack_issue::note(issue, cx));
                                let pack_explanation = row.entry.pack_issue.as_ref().map(|issue| {
                                    pack_issue::explanation(issue, this.store.kind(), cx)
                                });
                                let status_name = row.entry.file_name.clone();
                                // Dragged out of the window: this row, or the whole
                                // selection when it is part of it.
                                let drag_label = crate::ui::file_drag::label(
                                    &row.entry.name,
                                    if this.selected.contains(&status_name) {
                                        this.selected.len()
                                    } else {
                                        1
                                    },
                                    cx,
                                );
                                let drag_paths = {
                                    let (pane, file) =
                                        (cx.entity().downgrade(), status_name.clone());
                                    move |cx: &gpui::App| {
                                        pane.read_with(cx, |pane, _| pane.dragged_paths(&file))
                                            .unwrap_or_default()
                                    }
                                };
                                let enabled = row.entry.enabled;
                                let status_label = if enabled {
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Disable {}",
                                        "Desactivar {}",
                                        row.entry.name
                                    )
                                } else {
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Enable {}",
                                        "Activar {}",
                                        row.entry.name
                                    )
                                };
                                let status = crate::ui::button::bare_control(
                                    ("mod-status", index),
                                    status_label,
                                    status_locked,
                                    move |this: &mut Self, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_file(status_name.clone(), !enabled, cx);
                                    },
                                    cx,
                                )
                                .debug_selector(move || format!("mod-status-{index}"))
                                // Space on the list toggles it: no stop per row.
                                .tab_stop(false)
                                .role(Role::CheckBox)
                                .aria_description(crate::i18n::text(
                                    cx,
                                    if enabled { "Activado" } else { "Desactivado" },
                                ))
                                .w(px(columns::width(columns::STATUS_WIDTH)))
                                .h(px(32.))
                                .flex_shrink_0()
                                .p_0()
                                .border_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .debug_selector(move || format!("mod-status-mark-{index}"))
                                        .child(row_mark(&row.entry, status_locked)),
                                );
                                let row_view = div()
                                    .id(("mod-row", index))
                                    .debug_selector(move || format!("mod-row-{index}"))
                                    .role(Role::Button)
                                    .aria_label(label)
                                    .tab_index(0)
                                    .tab_stop(false)
                                    .when(
                                        crate::ui::keyboard_focused(&this.rows_focus, window)
                                            && this.cursor.or(this.anchor).unwrap_or(0) == index,
                                        |row| row.border_1().border_color(rgb(palette.focus)),
                                    )
                                    .cursor_pointer()
                                    .map(|row| crate::ui::motion::lit(row, rgb(palette.hover), cx))
                                    .focus_visible(|style| style.border_color(rgb(palette.focus)))
                                    .map(|row| {
                                        crate::ui::file_drag::draggable(row, drag_label, drag_paths)
                                    })
                                    .on_click(cx.listener(
                                        move |this, event: &gpui::ClickEvent, window, cx| {
                                            this.focus.focus(window, cx);
                                            this.select(index, event.modifiers(), cx)
                                        },
                                    ))
                                    .on_mouse_down(
                                        gpui::MouseButton::Right,
                                        cx.listener(
                                            move |this,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                this.open_menu(index, event.position, window, cx);
                                                cx.stop_propagation();
                                            },
                                        ),
                                    )
                                    .on_key_down(cx.listener(
                                        move |this, event: &gpui::KeyDownEvent, _, cx| {
                                            if matches!(
                                                event.keystroke.key.as_str(),
                                                "enter" | "space"
                                            ) {
                                                this.select(index, event.keystroke.modifiers, cx);
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .on_a11y_action(gpui::AccessibleAction::Click, {
                                        let entity = cx.entity().downgrade();
                                        move |_, _, cx| {
                                            let _ = entity.update(cx, |this, cx| {
                                                this.select(index, gpui::Modifiers::default(), cx)
                                            });
                                        }
                                    })
                                    .map(|view| {
                                        // The same file, enabled or not.
                                        let file =
                                            row.entry.file_name.trim_end_matches(".disabled");
                                        let rest = theme::palette(cx).elevated;
                                        crate::ui::motion::row(
                                            row_shape(view, cx),
                                            file,
                                            selected,
                                            rest,
                                            cx,
                                        )
                                    })
                                    .child(status)
                                    .child(
                                        div()
                                            .w(px(columns::width(columns::ICON_WIDTH)))
                                            .flex_shrink_0()
                                            .child(icon),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(move || format!("mod-name-{index}"))
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(row.entry.name.clone())
                                            .when_some(pack_note.clone(), |name, note| {
                                                name.child(
                                                    div()
                                                        .id(("mod-pack-note", index))
                                                        .debug_selector(move || {
                                                            format!("mod-pack-note-{index}")
                                                        })
                                                        .when_some(
                                                            pack_explanation.clone(),
                                                            |note, text| {
                                                                note.tooltip(
                                                                    crate::ui::tooltip::description(
                                                                        text,
                                                                    ),
                                                                )
                                                                .tooltip_show_delay(
                                                                    crate::ui::tooltip::DELAY,
                                                                )
                                                            },
                                                        )
                                                        .text_size(crate::ui::typography::xs())
                                                        .truncate()
                                                        .text_color(rgb(palette.warning))
                                                        .child(note),
                                                )
                                            }),
                                    )
                                    .map(|view| row_columns(view, &row.entry, shown, cx))
                                    .aria_description(format!(
                                        "{} | {} | {} | {} | {} | {}",
                                        row.entry.version,
                                        row.entry.authors,
                                        date(row.entry.modified),
                                        crate::i18n::text(
                                            cx,
                                            if row.entry.enabled {
                                                "Activado"
                                            } else {
                                                "Desactivado"
                                            }
                                        ),
                                        row.entry.file_name,
                                        pack_note
                                            .as_deref()
                                            .or(row.entry.warning.as_deref())
                                            .unwrap_or(&row.entry.description)
                                    ));
                                this.sift.place(&row.entry.file_name, row_view)
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .with_tracked_scrollbars(&self.scroll)
                .track_focus(&self.rows_focus)
                .on_key_down(cx.listener(
                    |this, event: &gpui::KeyDownEvent, window, cx| this.rows_key(event, window, cx),
                )),
            )
        };
        let table = table.child(body);
        div()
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
                        let height = f32::from(bounds.size.height);
                        let _ = pane.update(cx, |this, cx| {
                            if (this.view_width - width).abs() > 1.
                                || (this.view_height - height).abs() > 1.
                            {
                                this.view_width = width;
                                this.view_height = height;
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
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .text_size(crate::ui::typography::xl())
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(crate::i18n::text(cx, self.store.kind().label())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_size(crate::ui::typography::sm())
                                .text_color(rgb(palette.muted))
                                .child(self.name.clone()),
                        ),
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
                            .children(self.detail_box(detail_height, window, cx))
                            .when(!self.shared_search, |column| {
                                column.child(
                                    div()
                                        .debug_selector(|| "mods-search".into())
                                        .w_full()
                                        .h(px(crate::ui::button::COMPACT_HEIGHT))
                                        .flex_shrink_0()
                                        .child(self.search.input.clone()),
                                )
                            }),
                    )
                    .child(actions),
            )
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(question, leaving),
                cx,
                |this, cx| this.render_question(cx),
            ))
            .children(self.render_menu(cx))
    }
}
