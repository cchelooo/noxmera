//! Responsive, virtual screenshot gallery with a viewport-sized thumbnail cache.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, control},
    ui::list_menu::{Available, Entry, ListAction, ListMenu},
    ui::list_search::{DeleteSelection, FocusSearch, Search, SelectAll},
};
use gpui::{
    Context, Focusable, Render, RenderImage, Task, UniformListScrollHandle, div, img, prelude::*,
    px, rgb,
};
use noxmera_core::{
    InstanceStore,
    screenshots::{ScreenshotEntry, ScreenshotStore},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
mod viewer;
use crate::ui::{flight, motion};
pub struct Screenshots {
    store: ScreenshotStore,
    rows: Vec<ScreenshotEntry>,
    all_rows: Vec<ScreenshotEntry>,
    search: Search,
    /// Pictures leaving and coming on after a search.
    sift: crate::ui::sift::Sift<Shown>,
    shared_search: bool,
    _search_subscription: gpui::Subscription,
    selection: std::collections::BTreeSet<String>,
    anchor: Option<usize>,
    /// The grid is one tab stop; arrows move `cursor` by cell or by row.
    cells_focus: gpui::FocusHandle,
    /// Refresh / Delete / Open folder: one Tab, arrows inside.
    top_focus: gpui::FocusHandle,
    cursor: Option<usize>,
    images: HashMap<usize, Arc<RenderImage>>,
    failed: HashSet<usize>,
    retained: Range<usize>,
    visible_items: Range<usize>,
    visible: bool,
    width: f32,
    scroll: UniformListScrollHandle,
    task: Option<Task<()>>,
    image_task: Option<Task<()>>,
    decode_cancel: Option<Arc<AtomicBool>>,
    generation: u64,
    busy: bool,
    message: Option<String>,
    selected: Option<usize>,
    preview: Option<Arc<RenderImage>>,
    preview_failed: bool,
    /// The picture growing from its thumbnail, or going back to it.
    flight: Rc<RefCell<flight::Flight>>,
    /// The picture that just closed, until it reaches its thumbnail.
    returning: Option<Returning>,
    /// Where the thumbnails on screen are.
    places: Rc<RefCell<HashMap<usize, flight::Place>>>,
    focus: gpui::FocusHandle,
    /// Right-click menu position.
    menu: Option<ListMenu>,
    menu_focus: gpui::FocusHandle,
    /// Screenshot being renamed and its name field.
    rename: Option<(String, gpui::Entity<crate::ui::input::TextInput>)>,
    leaving: crate::ui::closing::Closing<(String, gpui::Entity<crate::ui::input::TextInput>)>,
    /// Confirmation of a finished action (copy, rename).
    notice: Option<String>,
}

struct Returning {
    index: usize,
    /// The large picture, freed on landing.
    preview: Option<Arc<RenderImage>>,
}

#[derive(Clone, Copy)]
enum MenuAction {
    Open,
    Reveal,
    Copy,
    Rename,
    Delete,
}

use crate::i18n::tr;
impl Screenshots {
    pub fn with_shared_search(mut self) -> Self {
        self.shared_search = true;
        self
    }
    pub fn footer_search(&self) -> Option<gpui::Entity<crate::ui::input::TextInput>> {
        (self.shared_search).then(|| self.search.input.clone())
    }

    pub fn new(instances: InstanceStore, name: String, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.clear_images(cx)).detach();
        let search = Search::new(cx);
        let search_subscription = cx.observe(&search.input, |this: &mut Self, _, cx| {
            if this.search.changed(cx) {
                this.search_rows(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            store: ScreenshotStore::new(instances, name),
            rows: vec![],
            all_rows: vec![],
            search,
            sift: Default::default(),
            shared_search: false,
            _search_subscription: search_subscription,
            selection: Default::default(),
            anchor: None,
            cells_focus: cx.focus_handle().tab_stop(true),
            top_focus: cx.focus_handle(),
            cursor: None,
            images: HashMap::new(),
            failed: HashSet::new(),
            retained: 0..0,
            visible_items: 0..0,
            visible: true,
            width: 600.,
            scroll: UniformListScrollHandle::new(),
            task: None,
            image_task: None,
            decode_cancel: None,
            generation: 0,
            busy: false,
            message: None,
            selected: None,
            preview: None,
            preview_failed: false,
            flight: Rc::default(),
            returning: None,
            places: Rc::default(),
            focus: cx.focus_handle(),
            menu: None,
            menu_focus: cx.focus_handle(),
            rename: None,
            leaving: Default::default(),
            notice: None,
        };
        this.refresh(cx);
        this
    }
    fn clear_images(&mut self, cx: &mut gpui::App) {
        self.selected = None;
        self.clear_preview(cx);
        self.generation = self.generation.wrapping_add(1);
        if let Some(cancel) = &self.decode_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.retained = 0..0;
        for (_, image) in self.images.drain() {
            crate::images::release(image, cx);
        }
        self.failed.clear();
    }
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if !visible {
            self.clear_images(cx);
            self.sift = Default::default();
        }
        cx.notify();
    }
    /// Where the gallery reads from (`folder_watch`).
    pub(crate) fn watched_folder(&self) -> crate::folder_watch::Locate {
        let store = self.store.clone();
        Box::new(move || store.folder().ok())
    }
    /// The folder changed outside the launcher; `false` to be told again later
    /// (a reload closes the open viewer).
    pub(crate) fn folder_changed(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy || self.menu.is_some() || self.rename.is_some() || self.selected.is_some() {
            return false;
        }
        self.refresh(cx);
        true
    }
    /// Re-reads the folder while the gallery stays on screen (no `busy`, no
    /// cleared thumbnails); an unchanged folder leaves everything as it was,
    /// so coming back to the tab does not flicker.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.message = None;
        // The open viewer closes (its picture may be gone); thumbnails stay.
        if self.selected.is_some() {
            self.cancel_decode();
            self.selected = None;
            self.clear_preview(cx);
        }
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move { store.list() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.busy {
                    return;
                }
                if result.as_ref().is_ok_and(|rows| *rows == this.all_rows) {
                    return;
                }
                this.clear_images(cx);
                this.rows.clear();
                this.all_rows.clear();
                this.selection.clear();
                this.scroll = UniformListScrollHandle::new();
                match result {
                    Ok(rows) => {
                        this.all_rows = rows;
                        this.filter(cx);
                    }
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// A picture of the grid. One that is not `here` any more is only drawn on its way out.
    #[allow(clippy::too_many_arguments)]
    fn cell(
        &self,
        i: usize,
        entry: &ScreenshotEntry,
        image: Option<&Arc<RenderImage>>,
        height: f32,
        here: bool,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::Styled + IntoElement + use<> {
        let p = theme::palette(cx);
        let mut preview = div()
            .relative()
            .w_full()
            .h(px(height))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.background));
        let away = here
            && self
                .returning
                .as_ref()
                .is_some_and(|returning| returning.index == i);
        preview = if away {
            preview
        } else if let Some(image) = image {
            preview.child(
                img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            )
        } else {
            preview.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(
                        cx,
                        if self.failed.contains(&i) {
                            "Preview unavailable"
                        } else {
                            "Cargando…"
                        },
                    )),
            )
        };
        if here && motion::on(cx) {
            preview = preview.child(self.note_place(i));
        }
        control(
            ("screenshot", i),
            entry.name.clone(),
            self.busy,
            move |this, window, cx| this.select(i, window, cx),
            cx,
        )
        .debug_selector(move || format!("screenshot-card-{i}"))
        .tab_stop(false)
        .map(|card| {
            let count = if self.selection.contains(&entry.name) {
                self.selection.len()
            } else {
                1
            };
            let (pane, name) = (cx.entity().downgrade(), entry.name.clone());
            crate::ui::file_drag::draggable(
                card,
                crate::ui::file_drag::label(&entry.name, count, cx),
                move |cx| {
                    pane.read_with(cx, |pane, _| pane.dragged_paths(&name))
                        .unwrap_or_default()
                },
            )
        })
        .on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_menu(i, event.position, window, cx);
                cx.stop_propagation();
            }),
        )
        .flex_1()
        .min_w_0()
        .h_full()
        .p_0()
        .map(|cell| {
            let chosen = self.selection.contains(&entry.name);
            motion::card(cell, &entry.name, chosen, p.panel, cx)
        })
        .when(
            crate::ui::keyboard_focused(&self.cells_focus, window)
                && self.cursor.or(self.anchor).unwrap_or(0) == i,
            |cell| cell.border_2().border_color(rgb(p.focus)),
        )
        .overflow_hidden()
        .flex()
        .flex_col()
        .aria_description(crate::i18n::text(cx, "Ampliar imagen"))
        .child(preview)
        .child(
            div()
                .w_full()
                .px_2()
                .py_1()
                .text_size(crate::ui::typography::xs())
                .text_ellipsis()
                .overflow_hidden()
                .child(entry.name.clone()),
        )
    }
    /// Answers a search: the pictures it leaves out go, and the ones that change place go out
    /// where they were and come on where they are.
    fn search_rows(&mut self, cx: &mut Context<Self>) {
        use crate::ui::sift::{Layout, View};
        let view = View::of(&self.scroll);
        let (columns, height) = geometry(self.width);
        let step = step(view.width, columns);
        let old = self.rows.iter().cloned().enumerate();
        let old: Vec<_> = old
            .map(|(i, entry)| {
                let image = self.images.get(&i).cloned();
                (entry.name.clone(), (entry, i, image, step - 12.))
            })
            .collect();
        let mut images = std::mem::take(&mut self.images);
        let scroll = self.scroll.clone();
        self.filter(cx);
        View::rewind(&scroll);
        self.scroll = scroll;
        // The pictures that stay are not read again.
        let places = self.rows.iter().enumerate();
        let places: HashMap<_, _> = places.map(|(i, entry)| (entry.name.clone(), i)).collect();
        for (name, (_, i, ..)) in &old {
            if let Some(image) = images.remove(i) {
                match places.get(name) {
                    Some(&now) => drop(self.images.insert(now, image)),
                    None => crate::images::release(image, cx),
                }
            }
        }
        let layout = Layout {
            row: height + 48.,
            columns,
            step,
        };
        let new = self.rows.iter().map(|entry| entry.name.clone()).collect();
        self.sift.turn(layout, (view, old), (view.top(), new), cx);
    }
    fn filter(&mut self, cx: &mut Context<Self>) {
        self.clear_images(cx);
        self.selection.clear();
        self.anchor = None;
        let query = noxmera_core::search::Query::new(&self.search.query);
        self.rows = self
            .all_rows
            .iter()
            .filter(|entry| query.matches(&[&entry.name]))
            .cloned()
            .collect();
        self.scroll = UniformListScrollHandle::new();
    }
    pub(crate) fn select_all(
        &mut self,
        _: &SelectAll,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.selected.is_some() {
            return;
        }
        self.selection = self.rows.iter().map(|entry| entry.name.clone()).collect();
        self.anchor = None;
        cx.notify();
    }
    /// ←→ (h/l) move one picture, ↑↓ (k/j) one row; Enter opens it like a
    /// click and Space adds or removes it from the selection.
    fn cells_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.cells_focus.is_focused(window) || self.busy || self.rows.is_empty() {
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let columns = geometry(self.width).0;
        let last = self.rows.len() - 1;
        let at = self.cursor.or(self.anchor).unwrap_or(0).min(last);
        let next = match event.keystroke.key.as_str() {
            "left" | "h" => at.saturating_sub(1),
            "right" | "l" => (at + 1).min(last),
            "up" | "k" => at.saturating_sub(columns),
            "down" | "j" => (at + columns).min(last),
            "home" => 0,
            "end" => last,
            "enter" => {
                self.select(at, window, cx);
                cx.stop_propagation();
                return;
            }
            "space" => {
                let name = self.rows[at].name.clone();
                if !self.selection.remove(&name) {
                    self.selection.insert(name);
                }
                self.anchor = Some(at);
                at
            }
            _ => return,
        };
        self.cursor = Some(next);
        self.scroll
            .scroll_to_item(next / columns, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
    fn select(&mut self, i: usize, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.busy || i >= self.rows.len() {
            return;
        }
        self.cursor = Some(i);
        let modifiers = window.modifiers();
        if modifiers.shift {
            let anchor = self.anchor.unwrap_or(i);
            if !modifiers.platform && !modifiers.control {
                self.selection.clear();
            }
            self.selection.extend(
                self.rows[anchor.min(i)..=anchor.max(i)]
                    .iter()
                    .map(|entry| entry.name.clone()),
            );
        } else if modifiers.platform || modifiers.control {
            let name = self.rows[i].name.clone();
            if !self.selection.remove(&name) {
                self.selection.insert(name);
            }
            self.anchor = Some(i);
        } else {
            self.selection.clear();
            self.anchor = Some(i);
            self.show_preview(i, window, cx);
        }
        cx.notify();
    }
    pub(crate) fn focus_search(
        &mut self,
        _: &FocusSearch,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.search
            .input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }
    pub(crate) fn delete_selection(
        &mut self,
        _: &DeleteSelection,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.selection.is_empty() {
            return;
        }
        let names: Vec<_> = self.selection.iter().cloned().collect();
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
            let answer = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if answer == Ok(crate::ui::delete_prompt::DELETE) {
                    this.busy = true;
                    let store = this.store.clone();
                    let operation = cx
                        .background_executor()
                        .spawn(async move { store.remove(&names) });
                    this.task = Some(cx.spawn(async move |this, cx| {
                        let result = operation.await;
                        let _ = this.update(cx, |this, cx| {
                            this.busy = false;
                            match result {
                                Ok(()) => this.refresh(cx),
                                Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                            }
                            cx.notify();
                        });
                    }));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn ensure_images(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if !self.visible || self.busy {
            return;
        }
        let range = crate::images::retained_range(range, self.rows.len());
        if self.retained == range {
            return;
        }
        if let Some(cancel) = &self.decode_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.retained = range.clone();
        let evicted: Vec<_> = self
            .images
            .keys()
            .copied()
            .filter(|i| !range.contains(i))
            .collect();
        for i in evicted {
            if let Some(image) = self.images.remove(&i) {
                crate::images::release(image, cx);
            }
        }
        self.failed.retain(|i| range.contains(i));
        self.load_images(cx);
    }
    fn load_images(&mut self, cx: &mut Context<Self>) {
        if self.image_task.is_some() || !self.visible || self.busy {
            return;
        }
        let preview = self.selected.is_some();
        let requests: Vec<_> = if let Some(i) = self.selected {
            if self.preview.is_some() || self.preview_failed {
                return;
            }
            vec![(i, self.rows[i].name.clone())]
        } else {
            self.retained
                .clone()
                .filter(|i| !self.images.contains_key(i) && !self.failed.contains(i))
                .map(|i| (i, self.rows[i].name.clone()))
                .collect()
        };
        if requests.is_empty() {
            return;
        }
        let store = self.store.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.decode_cancel = Some(cancel.clone());
        let generation = self.generation;
        // One decoder per gallery, including during rapid scrolling/reload. Cancel between files.
        let task = cx.background_executor().spawn(async move {
            let mut output = Vec::new();
            for (i, name) in requests {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                output.push((
                    i,
                    if preview {
                        store.preview(&name)
                    } else {
                        store.thumbnail(&name)
                    },
                ));
            }
            output
        });
        self.image_task = Some(cx.spawn(async move |this, cx| {
            let images = task.await;
            let _ = this.update(cx, |this, cx| {
                this.image_task = None;
                this.decode_cancel = None;
                for (i, image) in images {
                    if !this.visible || generation != this.generation {
                        continue;
                    }
                    if preview {
                        if this.selected == Some(i) {
                            match image {
                                Ok(image) => {
                                    this.preview =
                                        Some(Arc::new(RenderImage::new([image::Frame::new(image)])))
                                }
                                Err(_) => this.preview_failed = true,
                            }
                        }
                        continue;
                    }
                    if !this.retained.contains(&i) {
                        continue;
                    }

                    match image {
                        Ok(image) => {
                            this.images
                                .insert(i, Arc::new(RenderImage::new([image::Frame::new(image)])));
                        }
                        Err(_) => {
                            this.failed.insert(i);
                        }
                    }
                }
                this.load_images(cx);
                cx.notify();
            });
        }));
    }
    fn open(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let name = index.and_then(|i| self.rows.get(i).map(|r| r.name.clone()));
        if index.is_some() && name.is_none() {
            return;
        }
        let store = self.store.clone();
        let file = name.is_some();
        let task = cx.background_executor().spawn(async move {
            if let Some(name) = name {
                store.image_path(&name)
            } else {
                let path = store.folder()?;
                std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
                Ok(path)
            }
        });
        cx.spawn(async move |this, cx| {
            // A picture opens in its program, or "Open with" without one.
            let opened = match task.await {
                Ok(path) if file => {
                    match this.update(cx, |_, cx| crate::platform::open_file(&path, cx)) {
                        Ok(opening) => opening.await,
                        Err(_) => return,
                    }
                }
                Ok(path) => gpui::http_client::Url::from_file_path(path)
                    .map_err(|_| "Could not open screenshot path".to_owned())
                    .and_then(|url| {
                        this.update(cx, |_, cx| cx.open_url(url.as_str()))
                            .map_err(|error| error.to_string())
                    }),
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = opened {
                    this.message = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Screenshots {
    /// Right-clicking an unselected screenshot selects it alone; a selected one
    /// keeps the multi-selection (copy and delete act on all of it).
    fn open_menu(
        &mut self,
        index: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.rename.is_some() {
            return;
        }
        let Some(name) = self.rows.get(index).map(|row| row.name.clone()) else {
            return;
        };
        if !self.selection.contains(&name) {
            self.selection.clear();
            self.selection.insert(name);
            self.anchor = Some(index);
        }
        self.menu = Some(ListMenu::on_list(position, &self.scroll));
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    fn close_menu(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn single(&self) -> Option<String> {
        (self.selection.len() == 1)
            .then(|| self.selection.first().cloned())
            .flatten()
    }
    fn run_menu(&mut self, action: MenuAction, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.notice = None;
        self.focus.focus(window, cx);
        match action {
            MenuAction::Open => {
                if let Some(name) = self.single()
                    && let Some(index) = self.rows.iter().position(|row| row.name == name)
                {
                    self.open(Some(index), cx);
                }
            }
            MenuAction::Reveal => self.reveal(cx),
            MenuAction::Copy => self.copy(cx),
            MenuAction::Rename => self.start_rename(window, cx),
            MenuAction::Delete => self.delete_selection(&DeleteSelection, window, cx),
        }
        cx.notify();
    }
    /// What a drag out of the grid carries: the selection when `name` is part of it.
    fn dragged_paths(&self, name: &str) -> Vec<std::path::PathBuf> {
        let names: Vec<&String> = if self.selection.contains(name) {
            self.selection.iter().collect()
        } else {
            self.rows
                .iter()
                .map(|row| &row.name)
                .filter(|row| *row == name)
                .collect()
        };
        names
            .into_iter()
            .filter_map(|name| self.store.image_path(name).ok())
            .collect()
    }
    /// The file manager opens the folder with the screenshot selected.
    fn reveal(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.single() else {
            return;
        };
        let store = self.store.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.image_path(&name) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => cx.reveal_path(&path),
                    Err(error) => this.message = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// The files (paste in Explorer) and, for one screenshot, the image itself
    /// (paste in Discord, a browser or Paint).
    fn copy(&mut self, cx: &mut Context<Self>) {
        let names: Vec<String> = self.selection.iter().cloned().collect();
        if names.is_empty() {
            return;
        }
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let paths = names
                .iter()
                .map(|name| store.image_path(name))
                .collect::<Result<Vec<_>, _>>()?;
            let picture = match names.as_slice() {
                [name] => {
                    let (_, png, image) = store.original(name)?;
                    Some(crate::file_clipboard::Picture {
                        png,
                        width: image.width(),
                        height: image.height(),
                        rgba: image.into_raw(),
                    })
                }
                _ => None,
            };
            #[cfg(all(target_os = "windows", not(test)))]
            crate::file_clipboard::copy(&paths, picture.as_ref())?;
            Ok::<_, String>((paths, picture))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((paths, picture)) => {
                        #[cfg(any(not(target_os = "windows"), test))]
                        {
                            let mut entries = vec![gpui::ClipboardEntry::ExternalPaths(
                                gpui::ExternalPaths(paths.clone().into()),
                            )];
                            if let Some(picture) = &picture {
                                entries.push(gpui::ClipboardEntry::Image(gpui::Image::from_bytes(
                                    gpui::ImageFormat::Png,
                                    picture.png.clone(),
                                )));
                            }
                            cx.write_to_clipboard(gpui::ClipboardItem { entries });
                        }
                        let _ = &picture;
                        this.notice = Some(crate::i18n::localized_format!(
                            cx,
                            "Copied: {}",
                            "Copiado: {}",
                            paths.len()
                        ));
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn start_rename(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(name) = self.single() else {
            return;
        };
        let stem = name
            .rsplit_once('.')
            .filter(|(_, extension)| extension.eq_ignore_ascii_case("png"))
            .map_or(name.as_str(), |(stem, _)| stem)
            .to_owned();
        let input =
            cx.new(|cx| crate::ui::input::TextInput::new(tr(cx, "Name", "Nombre"), 255, cx));
        input.update(cx, |input, cx| input.set_value(&stem, cx));
        input.focus_handle(cx).focus(window, cx);
        self.rename = Some((name, input));
        cx.notify();
    }
    fn cancel_rename(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.rename = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn confirm_rename(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some((from, input)) = self.rename.take() else {
            return;
        };
        let to = input.read(cx).value();
        self.focus.focus(window, cx);
        let store = self.store.clone();
        self.busy = true;
        let operation = cx
            .background_executor()
            .spawn(async move { store.rename(&from, &to) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = operation.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(name) => {
                        this.notice = Some(crate::i18n::localized_format!(
                            cx,
                            "Renamed: {}",
                            "Renombrada: {}",
                            name
                        ));
                        this.refresh(cx);
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Shared actions (`ui::list_menu`); screenshots have no Add, so no Paste.
    pub(crate) fn list_available(&self) -> Available {
        let idle = !self.busy && self.rename.is_none();
        let some = !self.selection.is_empty();
        Available {
            open: idle && self.selection.len() == 1,
            open_folder: idle,
            rename: idle && self.selection.len() == 1,
            copy: idle && some,
            paste: false,
            delete: idle && some,
        }
    }
    pub(crate) fn run_list_action(
        &mut self,
        action: ListAction,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.list_available().allows(action) {
            return;
        }
        match action {
            ListAction::Open => self.run_menu(MenuAction::Open, window, cx),
            // One screenshot: the folder opens with it selected.
            ListAction::OpenFolder if self.single().is_some() => {
                self.run_menu(MenuAction::Reveal, window, cx)
            }
            ListAction::OpenFolder => {
                self.menu = None;
                self.open(None, cx);
            }
            ListAction::Rename => self.run_menu(MenuAction::Rename, window, cx),
            ListAction::Copy => self.run_menu(MenuAction::Copy, window, cx),
            ListAction::Delete => self.run_menu(MenuAction::Delete, window, cx),
            ListAction::Paste | ListAction::Extra(_) => {}
        }
    }
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.clone()?;
        Some(
            crate::ui::list_menu::render(
                menu,
                &self.menu_focus,
                {
                    let available = self.list_available();
                    vec![
                        Entry::item("list-menu-open", ListAction::Open, "Open", available.open),
                        Entry::rename(available.rename),
                        Entry::copy(available.copy),
                        Entry::delete(available.delete),
                        Entry::Separator,
                        Entry::open_folder(available.open_folder),
                    ]
                },
                tr(cx, "Screenshot actions", "Acciones de la captura").into(),
                |this: &mut Self, action, window, cx| this.run_list_action(action, window, cx),
                |this: &mut Self, window, cx| this.close_menu(window, cx),
                cx,
            )?
            .into_any_element(),
        )
    }
    fn render_rename(
        &self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (from, input) = self.rename.as_ref()?;
        let p = theme::palette(cx);
        let title = tr(cx, "Rename screenshot", "Renombrar captura");
        Some(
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
                            .id("screenshots-rename")
                            .debug_selector(|| "screenshots-rename".into())
                            .role(gpui::Role::Dialog)
                            .aria_label(title.clone())
                            .tab_group()
                            .w((window.viewport_size().width - px(32.)).min(px(460.)))
                            .p_5()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.border))
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    match event.keystroke.key.as_str() {
                                        "escape" => this.cancel_rename(window, cx),
                                        "enter" => this.confirm_rename(window, cx),
                                        _ => return,
                                    }
                                    cx.stop_propagation();
                                },
                            ))
                            .child(div().text_size(crate::ui::typography::lg()).child(title))
                            .child(
                                div()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .child(from.clone()),
                            )
                            .child(input.clone())
                            .child(
                                div()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        button(
                                            "screenshots-rename-cancel",
                                            tr(cx, "Cancel", "Cancelar"),
                                            false,
                                            |this, window, cx| this.cancel_rename(window, cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    )
                                    .child(
                                        crate::ui::button::accent_button(
                                            "screenshots-rename-save",
                                            tr(cx, "Rename", "Renombrar"),
                                            false,
                                            |this, window, cx| this.confirm_rename(window, cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    ),
                            ),
                        cx,
                    )),
            )
            .priority(4)
            .into_any_element(),
        )
    }
}
/// A picture as it was: its entry, its place among the rest, its thumbnail and its width.
type Shown = (ScreenshotEntry, usize, Option<Arc<RenderImage>>, f32);
/// How far apart the columns start.
fn step(width: f32, columns: usize) -> f32 {
    (width.max(1.) + 12.) / columns as f32
}
fn geometry(width: f32) -> (usize, f32) {
    let width = width.max(1.);
    let columns = ((width + 12.) / 232.).floor().clamp(1., 6.) as usize;
    let cell = (width - 12. * (columns - 1) as f32) / columns as f32;
    (columns, (cell * 9. / 16.).clamp(80., 180.))
}
impl Focusable for Screenshots {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}
impl Render for Screenshots {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| menu);
        if self.selected.is_some() {
            let background = rgb(theme::palette(cx).background);
            let viewer = self.viewer(window, cx);
            return motion::page("screenshot-viewer", background, viewer, cx);
        }
        self.places.borrow_mut().clear();
        let p = theme::palette(cx);
        let (columns, height) = geometry(self.width);
        self.sift.tick(window, cx);
        let gone = self.sift.gone(|(entry, i, image, width)| {
            let cell = self.cell(*i, entry, image.as_ref(), height, false, window, cx);
            let place = div().w(px(*width)).h(px(height + 36.)).flex();
            place.child(cell).into_any_element()
        });
        let pane = cx.entity().downgrade();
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
            .min_w_0()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .gap_3()
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::text(cx, "Capturas")),
                )
            })
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        let _ = pane.update(cx, |this, cx| {
                            let width = f32::from(bounds.size.width);
                            if (this.width - width).abs() > 1. {
                                this.width = width;
                                cx.defer_in(window, |_, _, cx| cx.notify());
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                crate::ui::zone::zone(div(), &self.top_focus)
                    .debug_selector(|| "screenshots-toolbar".into())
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
                                "{} / {} screenshots | {} selected",
                                "{} / {} capturas | {} seleccionadas",
                                self.rows.len(),
                                self.all_rows.len(),
                                self.selection.len()
                            )),
                    )
                    .child(button(
                        "screenshots-refresh",
                        crate::i18n::text(cx, "Refrescar"),
                        self.busy,
                        |this, _, cx| this.refresh(cx),
                        cx,
                    ))
                    .child(button(
                        "screenshots-delete",
                        crate::i18n::text(cx, "Eliminar"),
                        self.busy || self.selection.is_empty(),
                        |this, window, cx| this.delete_selection(&DeleteSelection, window, cx),
                        cx,
                    ))
                    .child(button(
                        "screenshots-folder",
                        crate::i18n::text(cx, "Open folder"),
                        false,
                        |this, _, cx| this.open(None, cx),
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
                            "screenshots-grid",
                            self.rows.len().div_ceil(columns),
                            cx.processor(move |this, range: Range<usize>, window, cx| {
                                let visible = range.start * columns
                                    ..(range.end * columns).min(this.rows.len());
                                this.visible_items = visible;
                                cx.defer_in(window, |this, _, cx| {
                                    this.ensure_images(this.visible_items.clone(), cx)
                                });
                                range
                                    .map(|row| {
                                        let mut strip = div()
                                            .w_full()
                                            .h(px(height + 48.))
                                            .flex()
                                            .gap_3()
                                            .pb_3();
                                        for column in 0..columns {
                                            let i = row * columns + column;
                                            let Some(entry) = this.rows.get(i) else {
                                                strip = strip.child(div().flex_1().min_w_0());
                                                continue;
                                            };
                                            let image = this.images.get(&i);
                                            let cell = this
                                                .cell(i, entry, image, height, true, window, cx);
                                            strip = strip.child(this.sift.shift(&entry.name, cell));
                                        }
                                        strip
                                    })
                                    .collect()
                            }),
                        )
                        .flex_1()
                        .min_h_0()
                        .with_tracked_scrollbars(&self.scroll)
                        .track_focus(&self.cells_focus)
                        .on_key_down(cx.listener(
                            |this, event: &gpui::KeyDownEvent, window, cx| {
                                this.cells_key(event, window, cx)
                            },
                        )),
                    ),
            )
            .when(!self.shared_search, |view| {
                view.child(
                    div()
                        .debug_selector(|| "screenshots-search".into())
                        .w_full()
                        .h(px(crate::ui::button::COMPACT_HEIGHT))
                        .flex_shrink_0()
                        .child(self.search.input.clone()),
                )
            });
        if self.rows.is_empty() {
            root = root.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::ui::progress::busy_or(
                        self.busy,
                        "screenshots-loading",
                        crate::i18n::text(
                            cx,
                            if self.busy {
                                "Cargando…"
                            } else if !self.search.query.trim().is_empty() {
                                "Sin resultados"
                            } else {
                                "No screenshots yet. Take one in Minecraft with F2."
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
        if let Some(notice) = &self.notice {
            root = root.child(crate::ui::motion::notice(
                notice,
                div()
                    .debug_selector(|| "screenshots-notice".into())
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::shown(cx, &notice)),
                cx,
            ));
        }
        root = root
            .children(self.render_returning(cx))
            .children(self.render_menu(cx))
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(rename, leaving),
                cx,
                |this, cx| this.render_rename(window, cx),
            ));
        root.into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn gallery_search_bulk_delete_keeps_unmatched_captures_and_reindexes_images(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances.clone(), "test".into());
        let folder = store.folder().unwrap();
        std::fs::create_dir(&folder).unwrap();
        for name in ["friends-1.png", "friends-2.png", "keep.png"] {
            image::RgbaImage::new(16, 9)
                .save(folder.join(name))
                .unwrap();
        }
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(700.), px(420.)), |_, cx| {
            Screenshots::new(instances, "test".into(), cx)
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
            assert_eq!(this.rows.len(), 2);
            assert_eq!(this.selection.len(), 2);
            assert!(this.selected.is_none());
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "delete");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(store.list().unwrap().len(), 3);
        cx.simulate_keystrokes(view.into(), "delete");
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(folder.join("keep.png").is_file());
        view.update(cx, |this, _, cx| {
            this.search
                .input
                .update(cx, |input, cx| input.set_value("", cx))
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(this.rows[0].name, "keep.png");
            this.show_preview(0, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert_eq!(this.selected, Some(0));
            assert!(this.preview.is_some());
        })
        .unwrap();
    }
    #[gpui::test]
    fn gallery_click_opens_viewer_and_external_actions_remain_explicit(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances.clone(), "test".into());
        let folder = store.folder().unwrap();
        std::fs::create_dir(&folder).unwrap();
        for i in 0..20 {
            image::RgbaImage::new(16, 9)
                .save(folder.join(format!("capture ñ #{i}.png")))
                .unwrap();
        }
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let view = cx.open_window(gpui::size(px(520.), px(360.)), |_, cx| {
            Screenshots::new(instances, "test".into(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| this.ensure_images(0..2, cx))
            .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(!this.images.is_empty());
            assert!(this.images.len() <= 8);
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let search = visual.debug_bounds("screenshots-search").unwrap();
        let toolbar = visual.debug_bounds("screenshots-toolbar").unwrap();
        assert_eq!(search.left(), toolbar.left());
        assert_eq!(search.size.width, toolbar.size.width);
        assert_eq!(search.size.height, px(crate::ui::button::COMPACT_HEIGHT));
        let card = visual.debug_bounds("screenshot-card-0").unwrap();
        click(view, card.center(), cx);
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert_eq!(this.selected, Some(0));
            assert!(this.preview.is_some());
        })
        .unwrap();
        assert!(
            cx.opened_url().is_none(),
            "Gallery click stays in the launcher"
        );
        for language in [theme::Language::English, theme::Language::Spanish] {
            cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
            for (width, height) in [(860., 560.), (420., 240.)] {
                visual.simulate_resize(gpui::size(px(width), px(height)));
                cx.update_window(view.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                let image = visual.debug_bounds("screenshot-viewer-image").unwrap();
                let footer = visual.debug_bounds("screenshot-viewer-footer").unwrap();
                assert!(image.size.height > px(30.));
                assert!(image.bottom() <= footer.top());
                // The actions sit in a column right of the picture, above the footer;
                // a low window scrolls the column to reach its last buttons.
                let column = visual.debug_bounds("screenshot-viewer-actions").unwrap();
                assert!(
                    column.bottom() <= footer.top(),
                    "{column:?} at {width}x{height}"
                );
                for selector in [
                    "screenshot-back",
                    "screenshot-viewer-folder",
                    "screenshot-external",
                ] {
                    let bounds = visual.debug_bounds(selector).unwrap();
                    assert!(
                        bounds.left() >= image.right() && bounds.right() <= px(width),
                        "{selector}: {bounds:?} at {width}x{height}"
                    );
                }
                let back = visual.debug_bounds("screenshot-back").unwrap();
                assert!(
                    back.bottom() <= footer.top(),
                    "{back:?} at {width}x{height}"
                );
            }
        }
        cx.simulate_keystrokes(view.into(), "right");
        cx.run_until_parked();
        view.update(cx, |this, _, _| assert_eq!(this.selected, Some(1)))
            .unwrap();
        cx.simulate_keystrokes(view.into(), "left escape");
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(this.selected.is_none());
            assert!(this.preview.is_none());
        })
        .unwrap();
        // Back to a normal size: the low one scrolls the last buttons out of view.
        visual.simulate_resize(gpui::size(px(860.), px(560.)));
        let path = view
            .update(cx, |this, window, cx| {
                let path = this.store.image_path(&this.rows[0].name).unwrap();
                this.show_preview(0, window, cx);
                path
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let external = visual.debug_bounds("screenshot-external").unwrap();
        click(view, external.center(), cx);
        cx.run_until_parked();
        assert_eq!(
            gpui::http_client::Url::parse(&cx.opened_url().unwrap())
                .unwrap()
                .to_file_path()
                .unwrap(),
            path
        );
        let folder_button = visual.debug_bounds("screenshot-viewer-folder").unwrap();
        click(view, folder_button.center(), cx);
        cx.run_until_parked();
        assert_eq!(
            gpui::http_client::Url::parse(&cx.opened_url().unwrap())
                .unwrap()
                .to_file_path()
                .unwrap(),
            folder
        );
        view.update(cx, |this, _, cx| {
            this.visible(false, cx);
            assert!(this.images.is_empty());
            assert!(this.preview.is_none());
            assert!(this.selected.is_none());
            assert!(this.image_task.is_none());
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| assert!(this.images.is_empty()))
            .unwrap();
    }
    fn click(
        view: gpui::WindowHandle<Screenshots>,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update_window(view.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    ..Default::default()
                }),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
    #[gpui::test]
    fn right_click_menu_selects_the_card_and_renames_it(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let store = ScreenshotStore::new(instances.clone(), "test".into());
        let folder = store.folder().unwrap();
        std::fs::create_dir(&folder).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbaImage::new(16, 9)
                .save(folder.join(name))
                .unwrap();
        }
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let view = cx.open_window(gpui::size(px(640.), px(420.)), |_, cx| {
            Screenshots::new(instances, "test".into(), cx)
        });
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let card = visual.debug_bounds("screenshot-card-1").unwrap();
        cx.update_window(view.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: card.center(),
                    button: gpui::MouseButton::Right,
                    ..Default::default()
                }),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let name = view
            .update(cx, |this, _, _| {
                assert!(this.menu.is_some(), "menu opens");
                assert_eq!(this.selection.len(), 1, "the card is selected");
                assert!(
                    this.selected.is_none(),
                    "right click never opens the viewer"
                );
                this.selection.first().cloned().unwrap()
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        assert!(visual.debug_bounds("list-context-menu").is_some());
        let rename = visual.debug_bounds("list-menu-rename").unwrap();
        click(view, rename.center(), cx);
        view.update(cx, |this, _, cx| {
            assert!(this.menu.is_none());
            let (from, input) = this.rename.clone().expect("rename dialog");
            assert_eq!(from, name);
            assert_eq!(input.read(cx).value(), name.trim_end_matches(".png"));
            input.update(cx, |input, cx| input.set_value("renamed", cx));
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let save = visual.debug_bounds("screenshots-rename").unwrap();
        assert!(save.size.width > px(100.));
        view.update(cx, |this, window, cx| this.confirm_rename(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(folder.join("renamed.png").exists());
        assert!(!folder.join(&name).exists());
        view.update(cx, |this, _, _| {
            assert!(this.rows.iter().any(|row| row.name == "renamed.png"));
        })
        .unwrap();
    }
    #[test]
    fn grid_adapts_and_keeps_previews_small() {
        assert_eq!(geometry(180.).0, 1);
        assert_eq!(geometry(500.).0, 2);
        assert_eq!(geometry(980.).0, 4);
        assert_eq!(geometry(4000.).0, 6);
        assert!(geometry(4000.).1 <= 180.);
    }
}
