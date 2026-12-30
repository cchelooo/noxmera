//! Native skin library, account capes and on-demand player preview.
use crate::{
    accounts::Accounts,
    runtime::{NetworkRuntime, Request},
    skin_render::{self, Pose},
    theme,
    ui::button::{button, control},
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, IntoElement, MouseButton, Render, RenderImage, Role,
    Task, UniformListScrollHandle, Window, div, img, prelude::*, px, rgb,
};
use noxmera_core::{
    accounts::AccountStore,
    skins::{self, Appearance, Cape, LibrarySkin, Model, SkinStore},
};
use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

mod actions;
mod view;
use actions::{SkinDialog, SkinMenu};
pub(crate) use view::RIGHT_BLEED;
struct SkinRow {
    entry: LibrarySkin,
    thumbnail: Option<Arc<RenderImage>>,
}
struct CapeRow {
    entry: Cape,
    texture: Option<Arc<image::RgbaImage>>,
    thumbnail: Option<Arc<RenderImage>>,
}
#[derive(Clone)]
struct ImportDialog {
    input: Entity<TextInput>,
}
pub struct Skins {
    focus: FocusHandle,
    runtime: NetworkRuntime,
    store: SkinStore,
    account_store: AccountStore,
    accounts: Entity<Accounts>,
    account_uuid: Option<String>,
    _account_subscription: gpui::Subscription,
    appearance: Option<Appearance>,
    rows: Vec<SkinRow>,
    capes: Vec<CapeRow>,
    selected: Option<String>,
    active: Option<String>,
    /// The skin library is one tab stop; arrows move the selection.
    cards_focus: gpui::FocusHandle,
    /// Keyboard zones: the preview's controls, the capes and the library with its buttons.
    zones: [gpui::FocusHandle; 3],
    model: Model,
    active_model: Model,
    cape: Option<String>,
    active_cape: Option<String>,
    skin: Arc<image::RgbaImage>,
    cape_texture: Option<Arc<image::RgbaImage>>,
    preview: Option<Arc<RenderImage>>,
    texture_mode: bool,
    capes_open: bool,
    /// How open the capes are on their way, and now (0–1).
    capes_fold: (crate::ui::motion::Stretch, f32),
    newest: bool,
    pose: Pose,
    playing: Option<usize>,
    animation_time: Option<Instant>,
    preview_task: Option<Task<()>>,
    /// A new pose or skin waits for the next display frame.
    wants_frame: bool,
    /// A display-frame callback is registered.
    frame_requested: bool,
    /// The page is on screen. Hidden, it draws nothing and keeps no images.
    shown: bool,
    render_generation: u64,
    busy: bool,
    refreshing: bool,
    refresh_task: Option<Task<()>>,
    message: Option<String>,
    task: Option<Task<()>>,
    selection_task: Option<Task<()>>,
    cape_task: Option<Task<()>>,
    thumbnail_task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    visible: Range<usize>,
    thumbnail_range: Range<usize>,
    dialog: Option<ImportDialog>,
    leaving: crate::ui::closing::Closing<ImportDialog>,
    menu: Option<SkinMenu>,
    menu_focus: FocusHandle,
    library_dialog: Option<SkinDialog>,
    library_leaving: crate::ui::closing::Closing<SkinDialog>,
    dialog_focus: FocusHandle,
    restore_focus: bool,
    drag: Option<gpui::Point<gpui::Pixels>>,
    view_width: f32,
    /// Width the cape and skin grids share, for the wheel hit test.
    pane_width: f32,
    cape_columns: usize,
    skin_columns: usize,
    cape_scroll: UniformListScrollHandle,
    cape_anchor: Option<usize>,
    skin_anchor: Option<usize>,
    slider_bounds: [gpui::Bounds<gpui::Pixels>; 3],
}
fn cape_thumbnail(texture: &image::RgbaImage) -> Arc<RenderImage> {
    let front = image::imageops::crop_imm(texture, 1, 1, 10, 16).to_image();
    render_image(image::imageops::resize(
        &front,
        40,
        64,
        image::imageops::FilterType::Nearest,
    ))
}
fn render_image(image: image::RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new([image::Frame::new(skin_render::bgra(
        image,
    ))]))
}
impl Skins {
    pub fn new(
        store: SkinStore,
        account_store: AccountStore,
        accounts: Entity<Accounts>,
        runtime: NetworkRuntime,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| this.clear_images(cx)).detach();
        let account_uuid = accounts.read(cx).uuid().map(str::to_owned);
        let account_subscription = cx.observe(&accounts, |this, accounts, cx| {
            let next = accounts.read(cx).uuid().map(str::to_owned);
            if this.account_uuid == next {
                return;
            }
            this.account_uuid = next;
            this.task = None;
            this.refresh_task = None;
            this.selection_task = None;
            this.cape_task = None;
            this.busy = false;
            this.refreshing = false;
            this.appearance = None;
            this.selected = None;
            this.active = None;
            this.cape = None;
            this.active_cape = None;
            this.cape_texture = None;
            this.clear_images(cx);
            this.capes.clear();
            this.skin = Arc::new(skin_render::fallback());
            this.model = Model::Classic;
            this.active_model = Model::Classic;
            this.queue_render(cx);
            this.reload(cx);
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            runtime,
            store,
            account_store,
            accounts,
            account_uuid,
            _account_subscription: account_subscription,
            appearance: None,
            rows: vec![],
            capes: vec![],
            selected: None,
            active: None,
            cards_focus: cx.focus_handle().tab_stop(true),
            zones: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            model: Model::Classic,
            active_model: Model::Classic,
            cape: None,
            active_cape: None,
            skin: Arc::new(skin_render::fallback()),
            cape_texture: None,
            preview: None,
            texture_mode: false,
            capes_open: true,
            capes_fold: (Default::default(), 1.),
            newest: false,
            pose: Pose::default(),
            playing: None,
            animation_time: None,
            preview_task: None,
            wants_frame: false,
            frame_requested: false,
            shown: true,
            render_generation: 0,
            busy: false,
            refreshing: false,
            refresh_task: None,
            message: None,
            task: None,
            selection_task: None,
            cape_task: None,
            thumbnail_task: None,
            scroll: UniformListScrollHandle::new(),
            visible: 0..0,
            thumbnail_range: 0..0,
            dialog: None,
            leaving: Default::default(),
            menu: None,
            menu_focus: cx.focus_handle(),
            library_dialog: None,
            library_leaving: Default::default(),
            dialog_focus: cx.focus_handle(),
            restore_focus: false,
            drag: None,
            view_width: 0.,
            pane_width: 0.,
            cape_columns: 1,
            skin_columns: 1,
            cape_scroll: UniformListScrollHandle::new(),
            cape_anchor: None,
            skin_anchor: None,
            slider_bounds: Default::default(),
        };
        this.queue_render(cx);
        this.reload(cx);
        this
    }
    /// The launcher keeps the page while another one is shown: hidden, it stops
    /// rendering and frees its images; shown again, it redraws without rebuilding.
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.shown == visible {
            return;
        }
        self.shown = visible;
        if visible {
            // Cape thumbnails were freed while hidden; their textures were kept.
            for row in &mut self.capes {
                if row.thumbnail.is_none()
                    && let Some(texture) = &row.texture
                {
                    row.thumbnail = Some(cape_thumbnail(texture));
                }
            }
            if self.playing.is_some() {
                self.animation_time = Some(Instant::now());
            }
            self.queue_render(cx);
        } else {
            self.preview_task = None;
            self.thumbnail_task = None;
            self.thumbnail_range = 0..0;
            self.menu = None;
            self.animation_time = None;
            self.clear_images(cx);
        }
        cx.notify();
    }
    fn clear_images(&mut self, cx: &mut gpui::App) {
        if let Some(image) = self.preview.take() {
            crate::images::release(image, cx);
        }
        for row in &mut self.rows {
            if let Some(image) = row.thumbnail.take() {
                crate::images::release(image, cx);
            }
        }
        for row in &mut self.capes {
            if let Some(image) = row.thumbnail.take() {
                crate::images::release(image, cx);
            }
        }
    }
    fn request<T: Send + 'static>(
        &mut self,
        mut request: Request<Result<T, String>>,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.message = None;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "The skin operation could not finish".to_string())
                .and_then(|v| v);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(v) => apply(this, v, cx),
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.refreshing {
            return;
        }
        self.refreshing = true;
        self.message = None;
        let store = self.store.clone();
        let account = self.account_store.clone();
        let runtime = self.runtime.clone();
        // Publish disk data before starting any network operation.
        let local_store = store.clone();
        let local_account = account.clone();
        let local = cx.background_executor().spawn(async move {
            let rows = local_store.list()?;
            let appearance = local_store.cached_appearance(&local_account);
            let skin = appearance.as_ref().and_then(|a| {
                let skin = a.skin()?;
                let bytes = local_store.cached_texture(&skin.url).ok()?;
                let entry = local_store
                    .import(&bytes, &a.name, Some(skin.variant))
                    .ok()?;
                Some((entry, skins::decode_skin(&bytes).ok()?))
            });
            Ok::<_, String>((rows, appearance, skin))
        });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let local = local.await;
            if this
                .update(cx, |this, cx| {
                    match local {
                        Ok((rows, appearance, skin)) => {
                            this.replace_rows(rows, cx);
                            if let Some(a) = appearance {
                                this.show_appearance(a, cx);
                            }
                            if let Some((entry, image)) = skin {
                                this.show_account_skin(entry, image, cx);
                            }
                        }
                        Err(e) => this.message = Some(e),
                    }
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            let mut request = runtime.spawn(async move {
                let a = skins::load_account(&account).await?;
                let writer = store.clone();
                let cached = a.clone();
                let _ = tokio::task::spawn_blocking(move || writer.cache_appearance(&cached)).await;
                Ok::<_, String>((a, store))
            });
            let result = (&mut request.handle).await;
            let (a, store) = match result {
                Ok(Ok(value)) => value,
                error => {
                    let _ = this.update(cx, |this, cx| {
                        this.refreshing = false;
                        this.message = Some(match error {
                            Ok(Err(e)) => e,
                            _ => "Could not refresh appearance".into(),
                        });
                        cx.notify();
                    });
                    return;
                }
            };
            let skin = a.skin().cloned();
            let name = a.name.clone();
            if this
                .update(cx, |this, cx| {
                    this.show_appearance(a, cx);
                    this.accounts.update(cx, |a, cx| a.reload(cx));
                })
                .is_err()
            {
                return;
            }
            if let Some(skin) = skin {
                let mut request = runtime.spawn(async move {
                    let bytes = store.texture(&skin.url).await?;
                    tokio::task::spawn_blocking(move || {
                        let entry = store.import(&bytes, &name, Some(skin.variant))?;
                        Ok::<_, String>((entry, skins::decode_skin(&bytes)?))
                    })
                    .await
                    .map_err(|_| "Could not read account skin")?
                });
                let result = (&mut request.handle).await;
                let _ = this.update(cx, |this, cx| {
                    this.refreshing = false;
                    match result {
                        Ok(Ok((entry, image))) => this.show_account_skin(entry, image, cx),
                        Ok(Err(e)) => this.message = Some(e),
                        Err(_) => this.message = Some("Could not read account skin".into()),
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.refreshing = false;
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }
    fn show_account_skin(
        &mut self,
        entry: LibrarySkin,
        image: image::RgbaImage,
        cx: &mut Context<Self>,
    ) {
        let preserve = self.selected.is_some()
            && (self.selected != self.active || self.model != self.active_model);
        self.active = Some(entry.id.clone());
        if !preserve {
            self.selection_task = None;
            self.selected = self.active.clone();
            self.model = self.active_model;
            self.skin = Arc::new(skin_render::normalize(&image));
            self.queue_render(cx);
        }
        if let Some(row) = self.rows.iter_mut().find(|r| r.entry.id == entry.id) {
            row.entry.model = self.active_model;
        } else {
            self.rows.push(SkinRow {
                entry,
                thumbnail: None,
            });
        }
        self.thumbnail_range = 0..0;
    }
    fn show_appearance(&mut self, a: Appearance, cx: &mut Context<Self>) {
        let preserve = self.changed();
        self.active_model = a.skin().map(|s| s.variant).unwrap_or_default();
        self.active_cape = a.cape().map(|c| c.id.clone());
        if !preserve {
            self.model = self.active_model;
            self.cape = self.active_cape.clone();
        }
        self.cape_task = None;
        let mut previous = std::mem::take(&mut self.capes);
        self.capes = a
            .capes
            .iter()
            .take(64)
            .cloned()
            .map(|entry| {
                if let Some(index) = previous
                    .iter()
                    .position(|row| row.entry.id == entry.id && row.entry.url == entry.url)
                {
                    let mut row = previous.swap_remove(index);
                    row.entry = entry;
                    row
                } else {
                    CapeRow {
                        entry,
                        texture: None,
                        thumbnail: None,
                    }
                }
            })
            .collect();
        for row in previous {
            if let Some(image) = row.thumbnail {
                crate::images::release(image, cx);
            }
        }
        self.capes.sort_by(|a, b| {
            a.entry
                .alias
                .to_lowercase()
                .cmp(&b.entry.alias.to_lowercase())
                .then(a.entry.id.cmp(&b.entry.id))
        });
        self.set_cape_texture();
        self.queue_render(cx);
        self.appearance = Some(a);
        self.load_capes(cx);
        cx.notify();
    }
    fn replace_rows(&mut self, rows: Vec<LibrarySkin>, cx: &mut Context<Self>) {
        self.thumbnail_task = None;
        for row in &mut self.rows {
            if let Some(image) = row.thumbnail.take() {
                crate::images::release(image, cx);
            }
        }
        self.rows = rows
            .into_iter()
            .map(|entry| SkinRow {
                entry,
                thumbnail: None,
            })
            .collect();
        if self.newest {
            self.rows.reverse();
        }
        self.thumbnail_range = 0..0;
    }
    fn load_capes(&mut self, cx: &mut Context<Self>) {
        let mut capes: Vec<_> = self
            .capes
            .iter()
            .filter(|r| r.texture.is_none())
            .map(|r| (r.entry.id.clone(), r.entry.url.clone()))
            .collect();
        capes.sort_by_key(|(id, _)| Some(id) != self.cape.as_ref());
        let store = self.store.clone();
        let (sender, mut receiver) = futures::channel::mpsc::channel(3);
        let request = self.runtime.spawn(async move {
            use futures::{SinkExt, StreamExt, stream};
            let work = stream::iter(capes.into_iter().map(|(id, url)| {
                let store = store.clone();
                async move {
                    let result = match store.texture(&url).await {
                        Ok(bytes) => skins::decode_cape(&bytes),
                        Err(e) => Err(e),
                    };
                    (id, result)
                }
            }))
            .buffer_unordered(3);
            futures::pin_mut!(work);
            let mut sender = sender;
            while let Some(item) = work.next().await {
                if sender.send(item).await.is_err() {
                    break;
                }
            }
        });
        self.cape_task = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            let _request = request; // Dropping this view cancels outstanding downloads.
            while let Some((id, result)) = receiver.next().await {
                if this
                    .update(cx, |this, cx| {
                        if let (Some(row), Ok(texture)) =
                            (this.capes.iter_mut().find(|r| r.entry.id == id), result)
                        {
                            row.thumbnail = Some(cape_thumbnail(&texture));
                            row.texture = Some(Arc::new(texture));
                            if Some(&id) == this.cape.as_ref() {
                                this.set_cape_texture();
                                this.queue_render(cx);
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
    fn set_cape_texture(&mut self) {
        self.cape_texture = self
            .capes
            .iter()
            .find(|r| Some(&r.entry.id) == self.cape.as_ref())
            .and_then(|r| r.texture.clone());
    }
    fn select_cape(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.busy || self.cape == id {
            return;
        }
        self.cape = id;
        self.set_cape_texture();
        self.queue_render(cx);
        cx.notify();
    }
    /// ←→ (h/l) one skin, ↑↓ (k/j) one row, Inicio/Fin. Applying stays a button.
    fn cards_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.rows.len();
        if !self.cards_focus.is_focused(window) || self.busy || count == 0 {
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let columns = self.skin_columns.max(1);
        let last = count - 1;
        let at = self
            .selected
            .as_ref()
            .and_then(|id| self.rows.iter().position(|row| &row.entry.id == id))
            .unwrap_or(0);
        let next = match event.keystroke.key.as_str() {
            "left" | "h" => at.saturating_sub(1),
            "right" | "l" => (at + 1).min(last),
            // From the first row the zone takes ↑ up to the buttons.
            "up" | "k" if at < columns => return,
            "up" | "k" => at - columns,
            "down" | "j" => (at + columns).min(last),
            "home" => 0,
            "end" => last,
            "space" | "enter" => at,
            _ => return,
        };
        let id = self.rows[next].entry.id.clone();
        self.select_skin(id, cx);
        self.scroll
            .scroll_to_item(next / columns, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
    fn select_skin(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy || self.selected.as_ref() == Some(&id) {
            return;
        }
        let Some(row) = self.rows.iter().find(|r| r.entry.id == id) else {
            return;
        };
        let model = if self.active.as_ref() == Some(&id) {
            self.active_model
        } else {
            row.entry.model
        };
        let store = self.store.clone();
        self.selected = Some(id.clone());
        self.message = None;
        let mut request = self.runtime.spawn(async move {
            let bytes = store.read(&id)?;
            skins::decode_skin(&bytes)
        });
        self.selection_task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.selection_task = None;
                match result {
                    Ok(Ok(image)) => {
                        this.model = model;
                        this.skin = Arc::new(skin_render::normalize(&image));
                        this.queue_render(cx);
                    }
                    Ok(Err(e)) => {
                        this.selected = None;
                        this.message = Some(e);
                    }
                    Err(_) => this.message = Some("Could not read skin".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn queue_render(&mut self, cx: &mut Context<Self>) {
        self.render_generation = self.render_generation.wrapping_add(1);
        // The next display frame renders the latest state: a pointer burst
        // between two frames becomes one render.
        self.wants_frame = true;
        cx.notify();
    }
    /// Called from `render`: ask the window for display frames while something
    /// changes. Frames follow the display's refresh rate (120/144 Hz panels get
    /// 120/144 updates), and a hidden page is not drawn, so it asks for none.
    pub(crate) fn pace_frames(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shown || self.frame_requested || !(self.wants_frame || self.playing.is_some()) {
            return;
        }
        self.frame_requested = true;
        schedule_frame(cx.entity().downgrade(), window);
    }
    /// One display frame: start a render if none is in flight. Returns whether
    /// to keep receiving frames.
    fn on_frame(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shown && self.wants_frame && self.preview_task.is_none() {
            self.render_latest(cx);
        }
        let keep = self.shown
            && (self.wants_frame || self.preview_task.is_some() || self.playing.is_some());
        if !keep {
            self.frame_requested = false;
        }
        keep
    }
    fn render_latest(&mut self, cx: &mut Context<Self>) {
        self.wants_frame = false;
        let now = Instant::now();
        if let Some(axis) = self.playing {
            let previous = self.animation_time.replace(now).unwrap_or(now);
            advance_pose(&mut self.pose, axis, now.duration_since(previous));
        }
        let skin = self.skin.clone();
        let cape = self.cape_texture.clone();
        let model = self.model;
        let pose = self.pose;
        let generation = self.render_generation;
        let task = cx.background_executor().spawn(async move {
            render_image(skin_render::render(
                &skin,
                cape.as_deref(),
                model,
                pose,
                256,
                352,
            ))
        });
        // One render in flight; the next frame starts the following one.
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            let image = task.await;
            let _ = this.update(cx, |this, cx| {
                this.preview_task = None;
                if let Some(old) = this.preview.take() {
                    crate::images::release(old, cx);
                }
                this.preview = Some(image);
                if generation != this.render_generation || this.playing.is_some() {
                    this.wants_frame = true;
                }
                cx.notify();
            });
        }));
    }
    fn thumbnails(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let start = range.start / 3 * 3;
        let end = (range.end + 3).min(self.rows.len());
        let range = start..end;
        if self.thumbnail_range == range {
            return;
        }
        self.thumbnail_range = range.clone();
        self.thumbnail_task = None;
        for (i, row) in self.rows.iter_mut().enumerate() {
            if !range.contains(&i)
                && let Some(image) = row.thumbnail.take()
            {
                crate::images::release(image, cx);
            }
        }
        let work: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(i, r)| range.contains(i) && r.thumbnail.is_none())
            .map(|(_, r)| (r.entry.id.clone(), r.entry.model))
            .collect();
        let store = self.store.clone();
        let texture_mode = self.texture_mode;
        let task = cx.background_executor().spawn(async move {
            work.into_iter()
                .filter_map(|(id, model)| {
                    let image = skins::decode_skin(&store.read(&id).ok()?).ok()?;
                    let thumbnail = if texture_mode {
                        image::imageops::resize(
                            &image,
                            80,
                            80,
                            image::imageops::FilterType::Nearest,
                        )
                    } else {
                        skin_render::render(
                            &skin_render::normalize(&image),
                            None,
                            model,
                            Pose::default(),
                            80,
                            104,
                        )
                    };
                    Some((id, thumbnail))
                })
                .collect::<Vec<_>>()
        });
        self.thumbnail_task = Some(cx.spawn(async move |this, cx| {
            let images = task.await;
            let _ = this.update(cx, |this, cx| {
                for (id, image) in images {
                    if let Some(row) = this.rows.iter_mut().find(|r| r.entry.id == id) {
                        row.thumbnail = Some(render_image(image));
                    }
                }
                cx.notify();
            });
        }));
    }
    fn toggle_texture(&mut self, cx: &mut Context<Self>) {
        self.texture_mode = !self.texture_mode;
        self.thumbnail_task = None;
        for row in &mut self.rows {
            if let Some(image) = row.thumbnail.take() {
                crate::images::release(image, cx);
            }
        }
        self.thumbnail_range = 0..0;
        cx.notify();
    }
    fn reset(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.cape = self.active_cape.clone();
        self.set_cape_texture();
        self.model = self.active_model;
        if let Some(id) = self
            .active
            .clone()
            .filter(|id| self.rows.iter().any(|r| &r.entry.id == id))
        {
            self.selected = None;
            self.select_skin(id, cx);
        } else {
            self.selected = None;
            self.skin = Arc::new(skin_render::fallback());

            self.queue_render(cx);
        }
        cx.notify();
    }
    fn changed(&self) -> bool {
        self.selected.is_some() && (self.selected != self.active || self.model != self.active_model)
            || self.cape != self.active_cape
    }
    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.refreshing || !self.changed() || self.selection_task.is_some() {
            return;
        }
        let Some(a) = &self.appearance else {
            return;
        };
        self.selection_task = None;
        let uuid = a.id.clone();
        let store = self.store.clone();
        let account = self.account_store.clone();
        let selected = self.selected.clone();
        let model = self.model;
        let skin_changed =
            self.selected.is_some() && (self.selected != self.active || model != self.active_model);
        let cape = (self.cape != self.active_cape).then(|| self.cape.clone());
        let request = self.runtime.spawn(async move {
            let skin = if skin_changed {
                Some((
                    store.read(selected.as_deref().ok_or("Select a skin first")?)?,
                    model,
                ))
            } else {
                None
            };
            skins::apply(&account, &uuid, skin, cape).await
        });
        self.request(
            request,
            move |this, a, cx| {
                if skin_changed {
                    this.active = this.selected.clone();
                    this.active_model = this.model;
                }
                if skin_changed
                    && let Some(row) = this
                        .rows
                        .iter_mut()
                        .find(|r| Some(&r.entry.id) == this.active.as_ref())
                {
                    row.entry.model = this.model;
                    if let Some(image) = row.thumbnail.take() {
                        crate::images::release(image, cx);
                    }
                    this.thumbnail_range = 0..0;
                }
                this.active_cape = this.cape.clone();
                let cache = this.store.clone();
                let appearance = a.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = cache.cache_appearance(&appearance);
                    })
                    .detach();
                this.appearance = Some(a);
                this.message = Some("Appearance updated".into());
                this.accounts.update(cx, |a, cx| a.reload(cx));
            },
            cx,
        );
    }
    fn imported(&mut self, entry: LibrarySkin, cx: &mut Context<Self>) {
        let id = entry.id.clone();
        if !self.rows.iter().any(|r| r.entry.id == id) {
            let row = SkinRow {
                entry,
                thumbnail: None,
            };
            if self.newest {
                self.rows.insert(0, row);
            } else {
                self.rows.push(row);
            }
        }
        self.thumbnail_range = 0..0;
        self.selected = None;
        self.select_skin(id, cx);
        self.dialog = None;
        self.restore_focus = true;
    }
    /// A PNG chosen in "Add" or dropped on the window.
    fn import_skin_file(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let store = self.store.clone();
        let request = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || store.import_file(&path))
                .await
                .map_err(|_| "Could not import skin")?
        });
        self.request(request, |this, entry, cx| this.imported(entry, cx), cx);
    }
    fn add_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, "Add skin (.png)")),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.restore_focus = true;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.import_skin_file(path, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.message = Some("Could not open the file picker".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = crate::i18n::text(cx, "Minecraft player name");
        let input = cx.new(|cx| TextInput::new(placeholder, 2048, cx));
        self.dialog = Some(ImportDialog {
            input: input.clone(),
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    fn import_remote(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(d) = &self.dialog else {
            return;
        };
        let value = d.input.read(cx).value();
        let store = self.store.clone();
        let request = self.runtime.spawn(async move {
            let (bytes, model) = skins::copy_player(value.trim()).await?;
            store.import(&bytes, value.trim(), Some(model))
        });
        self.request(request, |this, entry, cx| this.imported(entry, cx), cx);
    }
    fn open_folder(&mut self, cx: &mut Context<Self>) {
        match self.store.folder() {
            Ok(path) => {
                if let Ok(url) = gpui::http_client::Url::from_directory_path(path) {
                    cx.open_url(url.as_str());
                }
            }
            Err(e) => {
                self.message = Some(e);
                cx.notify();
            }
        }
    }
    fn toggle_play(&mut self, axis: usize, cx: &mut Context<Self>) {
        if self.playing == Some(axis) {
            self.playing = None;
            self.animation_time = None;
            cx.notify();
            return;
        }
        self.playing = Some(axis);
        self.animation_time = Some(Instant::now());
        // The preview worker schedules its own next frame. One clock and one
        // render in flight, even when rasterization exceeds the frame budget.
        self.queue_render(cx);
        cx.notify();
    }
    fn slider(&mut self, axis: usize, x: gpui::Pixels, cx: &mut Context<Self>) {
        let b = self.slider_bounds[axis];
        if b.size.width <= px(0.) {
            return;
        }
        let amount = ((x - b.origin.x) / b.size.width).clamp(0., 1.);
        match axis {
            0 => self.pose.yaw = amount * 360. - 180.,
            1 => self.pose.pitch = amount * 120. - 60.,
            _ => self.pose.walk = amount * std::f32::consts::TAU,
        }
        self.queue_render(cx);
    }
}

/// Yaw stays in the slider's range, -180° to 180°, whichever way it turns.
fn wrap_yaw(yaw: f32) -> f32 {
    (yaw + 180.).rem_euclid(360.) - 180.
}
fn advance_pose(pose: &mut Pose, axis: usize, elapsed: Duration) {
    let seconds = elapsed.as_secs_f32();
    // Preserve the original 6 degrees / 0.18 radians per 125 ms.
    pose.walk = (pose.walk + 1.44 * seconds).rem_euclid(std::f32::consts::TAU);
    match axis {
        0 => pose.yaw = wrap_yaw(pose.yaw + 48. * seconds),
        1 => pose.pitch = 25. * pose.walk.cos(),
        _ => {}
    }
}

fn schedule_frame(skins: gpui::WeakEntity<Skins>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        if skins
            .update(cx, |this, cx| this.on_frame(cx))
            .unwrap_or(false)
        {
            schedule_frame(skins, window);
        }
    });
}
