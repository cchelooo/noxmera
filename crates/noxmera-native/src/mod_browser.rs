//! Instance-specific native download dialog. Holds one page, one description and a small queue.
mod curseforge;
mod decision;
mod details;
mod explorer;
mod filters;
mod keys;
mod memory;
mod merge;
mod pack_icons;
mod readme_images;
mod selection;
mod view;
use crate::{
    images,
    runtime::NetworkRuntime,
    theme,
    ui::button::{button, control},
    ui::description::{self, Block},
    ui::input::TextInput,
    ui::select::{Marks, OptionItem, Select, Selection},
};
pub(crate) use decision::{change_line, sections_panel};
use explorer::Explorer;
use filters::CatalogFilters;
use futures::{StreamExt, stream};
use gpui::{
    AnyWindowHandle, Context, Entity, EventEmitter, FocusHandle, Focusable, RenderImage,
    Subscription, Task, UniformListScrollHandle, Window, WindowHandle, prelude::*,
};
use noxmera_core::{
    InstanceStore,
    content::ContentKind,
    game::GameLauncher,
    mod_catalog::{
        self, BrowseCompatibility, BrowseType, CatalogApi, ChosenMod, Compatibility, Decision,
        Details, DownloadControl, DownloadProgress, InstallPlan, MAX_MODS, ModKey, Outcome,
        PAGE_SIZE, Project, Provider, Release, SortOrder,
    },
};
pub(crate) use review::replacement_notes;
use std::{collections::HashMap, future::Future, sync::Arc};
pub(crate) use view::progress_label;
mod review;
use review::DownloadReview;
pub enum BrowserEvent {
    Cancelled,
    /// Files installed, and the change of the mods that can be undone.
    Installed(usize, Option<u32>),
}
struct Row {
    project: Project,
    image: Option<Arc<RenderImage>>,
}
struct Description {
    blocks: Vec<Block>,
    versions: Arc<[Release]>,
    truncated: bool,
}
#[derive(Clone, PartialEq, Eq)]
struct ReplacementRequest {
    instance: String,
    provider: Provider,
    project: String,
    version: String,
    search_generation: u64,
    installed_generation: u64,
}
pub struct ModBrowser {
    explorer: Option<Explorer>,
    filters: CatalogFilters,
    kind: ContentKind,
    store: InstanceStore,
    name: String,
    game: GameLauncher,
    runtime: NetworkRuntime,
    focus: FocusHandle,
    api: Option<CatalogApi>,
    compatibility: Option<Compatibility>,
    query: Entity<TextInput>,
    active_query: String,
    observed_query: String,
    observed_composing: bool,
    debounce_task: Option<Task<()>>,
    search_generation: u64,
    sort_select: Entity<Select>,
    version_select: Entity<Select>,
    provider: Provider,
    sort: SortOrder,
    rows: crate::ui::paging::PageCache<Row>,
    /// The first results of a search, coming one after another.
    arriving: crate::ui::sift::Sift<()>,
    selected: Option<Project>,
    select_latest_pending: bool,
    replacement_pending: Option<ReplacementRequest>,
    replacement_task: Option<Task<()>>,
    installed_projects: std::collections::HashSet<String>,
    installed_task: Option<Task<()>>,
    installed_generation: u64,
    installed_error: Option<String>,
    description: Option<Description>,
    details: details::Details,
    zones: keys::Zones,
    readme_images: HashMap<String, Option<Arc<RenderImage>>>,
    readme_sizes: HashMap<String, (u32, u32)>,
    readme_task: Option<Task<()>>,
    readme_generation: u64,
    readme_bytes: usize,
    version: Option<String>,
    queue: Vec<ChosenMod>,
    total: usize,
    loading: bool,
    loading_details: bool,
    working: bool,
    conflicts_leaving: crate::ui::closing::Closing<()>,
    installing: bool,
    download_control: Option<DownloadControl>,
    download_progress: Option<DownloadProgress>,
    pending_pack: Option<mod_catalog::modpack::PreparedCurseForgePack>,
    /// Every manual file of the pending pack (rows stay; arrived ones are marked).
    manual_all: Vec<mod_catalog::modpack::ManualFile>,
    /// Watches Downloads for the manual files while the pack is pending.
    manual_watch: Option<Task<()>>,
    /// Downloads already checked (path, size), so a wrong file is not rehashed.
    manual_tried: std::collections::HashSet<(std::path::PathBuf, u64)>,
    merge: Option<merge::Session>,
    merge_window: Option<WindowHandle<merge::MergeWindow>>,
    merge_workspace: Option<mod_catalog::modpack::merge::Workspace>,
    manual_scroll: UniformListScrollHandle,
    window: AnyWindowHandle,
    review: Option<WindowHandle<DownloadReview>>,
    planning: bool,
    plan_error: Option<String>,
    planning_task: Option<Task<()>>,
    review_icons: HashMap<ModKey, Arc<RenderImage>>,
    plan_icon_task: Option<Task<()>>,
    version_names: HashMap<ModKey, String>,
    plan: Option<InstallPlan>,
    /// The downloaded plan would break something: what to do is up to the player.
    decision: Option<Box<Decision>>,
    /// Explore: the instance and the change its last install can undo.
    undo: Option<(String, u32)>,
    status: Option<String>,
    pack_success: Option<String>,
    search_task: Option<Task<()>>,
    details_task: Option<Task<()>>,
    icon_task: Option<Task<()>>,
    operation: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    visible_range: std::ops::Range<usize>,
    icon_range: std::ops::Range<usize>,
    visible: bool,
    window_active: bool,
    images_suspended: bool,
    inactive_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}
impl EventEmitter<BrowserEvent> for ModBrowser {}
impl Focusable for ModBrowser {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModBrowser {
    pub fn new(
        store: InstanceStore,
        name: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        kind: ContentKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(store, name, game, runtime, kind, None, window, cx)
    }
    pub fn new_catalog(
        store: InstanceStore,
        game: GameLauncher,
        runtime: NetworkRuntime,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let explorer = Explorer::new(cx);
        let mut browser = Self::build(
            store,
            String::new(),
            game,
            runtime,
            ContentKind::Mod,
            Some(explorer),
            window,
            cx,
        );
        browser.provider = provider;
        browser
    }
    pub fn catalog_provider(&self) -> Provider {
        self.provider
    }
    pub fn resume_catalog(&mut self, provider: Provider, cx: &mut Context<Self>) {
        self.set_catalog_provider(provider, cx);
        self.refresh_instances(cx);
    }
    pub fn set_catalog_provider(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.explorer.is_none() || self.working || self.provider == provider {
            return;
        }
        self.provider = provider;
        self.reset_selection(cx);
        self.refresh_installed(cx);
        self.refresh_categories(cx);
        self.sync_catalog_filters(cx);
        self.search(0, cx);
    }
    #[allow(clippy::too_many_arguments)]
    fn build(
        store: InstanceStore,
        name: String,
        game: GameLauncher,
        runtime: NetworkRuntime,
        kind: ContentKind,
        explorer: Option<Explorer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            this.dismiss_merge(cx);
            if let Some(pack) = this.pending_pack.take() {
                cx.background_executor()
                    .spawn(async move {
                        drop(pack);
                    })
                    .detach();
            }
            if let Some(control) = &this.download_control {
                control.abort();
            }
            this.clear_images(cx);
            this.clear_readme_images(cx);
            for (_, image) in this.review_icons.drain() {
                crate::images::release(image, cx);
            }
            if let Some(handle) = this.review {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            }
        })
        .detach();
        let sort_select = cx.new(|cx| {
            let mut select = Select::without_search("Ordenar", cx);
            select.set_compact(true, cx);
            select
        });
        sort_select.update(cx, |select, cx| {
            select.set_items(
                [
                    SortOrder::Relevance,
                    SortOrder::Downloads,
                    SortOrder::Updated,
                    SortOrder::Newest,
                ]
                .into_iter()
                .map(|sort| OptionItem::new(sort.id().into(), sort.label().into()))
                .collect(),
                Some("relevance".into()),
                cx,
            )
        });
        let version_select = cx.new(|cx| {
            let mut select = Select::new("Versión", cx);
            select.set_compact(true, cx);
            select
        });
        let subscriptions = vec![
            cx.subscribe(&sort_select, |this, _, selection: &Selection, cx| {
                this.sort = SortOrder::from_id(&selection.0);
                this.search(0, cx);
            }),
            cx.subscribe(&version_select, |this, _, selection: &Selection, cx| {
                this.version = Some(selection.0.clone());
                this.version_changed(cx);
            }),
        ];
        let mut this = Self {
            explorer,
            filters: CatalogFilters::new(cx),
            kind,
            store: store.clone(),
            name: name.clone(),
            game,
            runtime,
            focus: cx.focus_handle(),
            api: None,
            compatibility: None,
            query: cx.new(|cx| TextInput::new("Buscar…", 1024, cx)),
            active_query: String::new(),
            observed_query: String::new(),
            observed_composing: false,
            debounce_task: None,
            search_generation: 0,
            sort_select,
            version_select,
            provider: Provider::Modrinth,
            sort: SortOrder::Relevance,
            rows: crate::ui::paging::PageCache::new(PAGE_SIZE),
            arriving: Default::default(),
            selected: None,
            select_latest_pending: false,
            replacement_pending: None,
            replacement_task: None,
            installed_projects: Default::default(),
            installed_task: None,
            installed_generation: 0,
            installed_error: None,
            description: None,
            details: Default::default(),
            zones: keys::Zones::new(cx),
            readme_images: HashMap::new(),
            readme_sizes: HashMap::new(),
            readme_task: None,
            readme_generation: 0,
            readme_bytes: 0,
            version: None,
            queue: vec![],
            total: 0,
            loading: true,
            loading_details: false,
            working: false,
            conflicts_leaving: Default::default(),
            installing: false,
            download_control: None,
            download_progress: None,
            pending_pack: None,
            manual_all: Vec::new(),
            manual_watch: None,
            manual_tried: Default::default(),
            merge: None,
            merge_window: None,
            merge_workspace: None,
            manual_scroll: UniformListScrollHandle::new(),
            window: window.window_handle(),
            review: None,
            planning: false,
            plan_error: None,
            planning_task: None,
            review_icons: HashMap::new(),
            plan_icon_task: None,
            version_names: HashMap::new(),
            plan: None,
            decision: None,
            undo: None,
            status: None,
            pack_success: None,
            search_task: None,
            details_task: None,
            icon_task: None,
            operation: None,
            scroll: UniformListScrollHandle::new(),
            visible_range: 0..0,
            icon_range: 0..0,
            visible: true,
            window_active: window.is_window_active(),
            images_suspended: false,
            inactive_task: None,
            _subscriptions: subscriptions,
        };
        this._subscriptions
            .push(cx.observe(&this.query, |this, _, cx| this.query_changed(cx)));
        this._subscriptions
            .push(cx.observe_window_activation(window, |this, window, cx| {
                this.window_activation(window.is_window_active(), cx)
            }));
        this.update_image_activity(cx);
        this.watch_category(cx);
        if this.explorer.is_some() {
            this.load_instances(cx);
            return this;
        }
        let work = cx.background_executor().spawn(async move {
            let document = store.load(&name).map_err(|e| e.to_string())?;
            Ok::<_, String>((
                CatalogApi::new(store.paths()),
                Compatibility::for_content(&document.instance, kind),
            ))
        });
        this.operation = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok((api, compatibility)) => {
                        this.api = Some(api);
                        this.compatibility = Some(compatibility);
                        this.sync_catalog_filters(cx);
                        this.refresh_categories(cx);
                        this.refresh_installed(cx);
                        this.search(0, cx);
                    }
                    Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
                }
                cx.notify();
            });
        }));
        this
    }
    fn run<T: Send + 'static>(
        &self,
        future: impl Future<Output = Result<T, String>> + Send + 'static,
        apply: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let mut request = self.runtime.spawn(future);
        cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "La operación se interrumpió".to_owned())
                .and_then(|value| value);
            if let Err(error) = &result {
                log::error!("Content operation: {error}");
            }
            let _ = this.update(cx, |this, cx| {
                apply(this, result, cx);
                cx.notify();
            });
        })
    }
    fn clear_images(&mut self, cx: &mut gpui::App) {
        for row in self.rows.iter_mut() {
            if let Some(image) = row.image.take() {
                crate::images::release(image, cx);
            }
        }
    }
    fn search(&mut self, _: usize, cx: &mut Context<Self>) {
        self.debounce_task = None;
        if self.working || self.query.read(cx).is_composing() {
            return;
        }
        self.reset_search(cx);
        self.active_query = self.query.read(cx).value();
        self.observed_query = self.active_query.clone();
        self.observed_composing = false;
        self.fetch_page(0, cx);
    }
    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value();
        let composing = self.query.read(cx).is_composing();
        // Inputs also notify on cursor/focus/selection changes; these are not new queries.
        if query == self.observed_query && composing == self.observed_composing {
            return;
        }
        if self.working {
            return;
        }
        self.observed_query = query;
        self.observed_composing = composing;
        self.debounce_task = None;
        self.reset_search(cx);
        if composing {
            cx.notify();
            return;
        }
        self.debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |this, cx| this.search(0, cx));
        }));
        cx.notify();
    }
    fn reset_search(&mut self, cx: &mut Context<Self>) {
        self.pack_success = None;
        self.clear_readme_images(cx);
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_task = None;
        self.loading = false;
        self.details_task = None;
        self.icon_task = None;
        self.clear_images(cx);
        self.rows.clear();
        self.zones.cursor = None;
        self.total = 0;
        self.visible_range = 0..0;
        self.icon_range = 0..0;
        self.selected = None;
        self.reset_details();
        self.select_latest_pending = false;
        self.replacement_pending = None;
        self.description = None;
        self.version = None;
        self.status = None;
        self.loading_details = false;
        self.scroll = UniformListScrollHandle::new();
        self.version_select
            .update(cx, |select, cx| select.set_items(vec![], None, cx));
    }
    fn fetch_page(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.loading || self.working {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let compatibility = self.compatibility.clone();
        let browse_type = self.browse_type();
        let browse_compatibility = browse_type.map(|_| self.browse_compatibility());
        let categories = self.filters.categories.clone();
        let environment = self.environment_filter();
        self.rows.begin(offset);
        self.loading = true;
        self.status = None;
        let provider = self.provider;
        let sort = self.sort;
        let query = self.active_query.clone();
        let generation = self.search_generation;
        self.search_task = Some(self.run(
            async move {
                if let Some(kind) = browse_type {
                    api.browse_filtered_search(
                        provider,
                        mod_catalog::BrowseFilter {
                            kind,
                            compatibility: browse_compatibility.as_ref(),
                            categories: &categories,
                            environment,
                        },
                        &query,
                        offset,
                        sort,
                    )
                    .await
                } else if let Some(compatibility) = compatibility {
                    api.search(provider, &compatibility, &query, offset, sort)
                        .await
                } else {
                    Err("No se pudo leer la instancia".into())
                }
            },
            move |this, result, cx| {
                if this.search_generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(page) => {
                        this.total = page.total;
                        if offset == 0 {
                            let found = page.projects.iter().map(|found| found.id.clone());
                            this.arriving.fill(found, cx);
                        }
                        this.icon_task = None;
                        for row in this.rows.insert(
                            offset,
                            page.total,
                            page.projects.into_iter().map(|project| Row {
                                project,
                                image: None,
                            }),
                        ) {
                            if let Some(image) = row.image {
                                crate::images::release(image, cx);
                            }
                        }
                        this.icon_range = 0..0;
                        this.load_icons(cx);
                    }
                    Err(error) => {
                        this.rows.fail(offset);
                        this.status = Some(crate::i18n::catalog_error(cx, &error));
                    }
                }
            },
            cx,
        ));
        cx.notify();
    }
    fn provider(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if self.provider == provider {
            return;
        }
        self.provider = provider;
        self.refresh_categories(cx);
        self.refresh_installed(cx);
        self.search(0, cx);
    }
    fn load_icons(&mut self, cx: &mut Context<Self>) {
        if !self.images_enabled() {
            return;
        }
        let range = images::retained_range(self.visible_range.clone(), self.rows.len());
        if self.icon_range == range {
            return;
        }
        self.icon_task = None;
        self.icon_range = range.clone();
        for (index, row) in self.rows.indexed_mut() {
            if !range.contains(&index)
                && let Some(image) = row.image.take()
            {
                crate::images::release(image, cx);
            }
        }
        let urls: Vec<_> = self
            .rows
            .indexed()
            .filter(|(index, row)| range.contains(index) && row.image.is_none())
            .filter_map(|(index, row)| row.project.icon.clone().map(|url| (index, url)))
            .collect();
        if urls.is_empty() {
            return;
        }
        // Deliver each thumbnail as it finishes; one slow CDN response must not
        // retain the entire batch or delay every icon in the viewport.
        let animate = crate::settings::animated_icons(cx);
        let (sender, mut events) = tokio::sync::mpsc::channel(2);
        let mut request = self.runtime.spawn(async move {
            let mut pending = stream::iter(urls)
                .map(|(index, url)| async move {
                    (index, images::catalog_icon_frames(&url, animate).await.ok())
                })
                .buffer_unordered(2);
            while let Some(result) = pending.next().await {
                if sender.send(result).await.is_err() {
                    break;
                }
            }
        });
        self.icon_task = Some(cx.spawn(async move |this, cx| {
            while let Some((index, image)) = events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if !this.images_enabled() {
                            return;
                        }
                        if let (Some(row), Some(image)) = (this.rows.get_mut(index), image) {
                            row.image = Some(Arc::new(RenderImage::new(image)));
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = (&mut request.handle).await;
        }));
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.zones.cursor = Some(index);
        let Some(api) = self.api.clone() else {
            return;
        };
        let compatibility = self.compatibility.clone();
        let browse_type = self.explorer.as_ref().map(|explorer| explorer.kind);
        let browse_compatibility = self.explorer.as_ref().map(|_| self.browse_compatibility());
        if self.working {
            return;
        }
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.id == row.project.id)
            && (self.loading_details || self.description.is_some())
        {
            return;
        }
        let project = row.project.clone();
        let id = project.id.clone();
        let response_project = id.clone();
        let generation = self.search_generation;
        let provider = self.provider;
        self.details_task = None;
        self.clear_readme_images(cx);
        self.description = None;
        self.version = None;
        self.selected = Some(project);
        self.reset_details();
        self.select_latest_pending = false;
        self.loading_details = true;
        self.status = None;
        self.version_select
            .update(cx, |select, cx| select.set_items(vec![], None, cx));
        self.details_task = Some(self.run(
            async move {
                let details = if let Some(kind) = browse_type {
                    api.browse_filtered_details(provider, kind, &id, browse_compatibility.as_ref())
                        .await?
                } else if let Some(compatibility) = compatibility {
                    api.details(provider, &id, &compatibility).await?
                } else {
                    return Err("No se pudo leer la instancia".into());
                };
                tokio::task::spawn_blocking(move || {
                    let Details {
                        body,
                        html,
                        versions,
                        truncated,
                    } = details;
                    Ok(Description {
                        blocks: description::parse(&body, html),
                        versions,
                        truncated,
                    })
                })
                .await
                .map_err(|_| "No se pudo leer la descripción")?
            },
            move |this, result, cx| {
                if generation != this.search_generation
                    || this.provider != provider
                    || !this
                        .selected
                        .as_ref()
                        .is_some_and(|project| project.id == response_project)
                {
                    return;
                }
                this.loading_details = false;
                match result {
                    Ok(details) => {
                        let saved = this
                            .selected
                            .as_ref()
                            .and_then(|project| {
                                this.queue.iter().find(|choice| {
                                    choice.provider == this.provider && choice.project == project.id
                                })
                            })
                            .map(|choice| choice.version.clone());
                        let selected = saved
                            .filter(|id| details.versions.iter().any(|version| &version.id == id))
                            .or_else(|| {
                                details
                                    .versions
                                    .iter()
                                    .find(|version| {
                                        version.channel == "release" && version.file.is_some()
                                    })
                                    .or_else(|| details.versions.first())
                                    .map(|version| version.id.clone())
                            });
                        let items = details
                            .versions
                            .iter()
                            .map(|release| {
                                OptionItem::new(
                                    release.id.clone(),
                                    format!(
                                        "{} | {} | {}",
                                        release.name,
                                        release.channel,
                                        release.published.chars().take(10).collect::<String>()
                                    ),
                                )
                            })
                            .collect();
                        this.version = selected.clone();
                        this.description = Some(details);
                        this.load_readme_images(cx);
                        this.version_changed(cx);
                        this.version_select
                            .update(cx, |select, cx| select.set_items(items, selected, cx));
                        if this.select_latest_pending {
                            this.select_latest_release(cx);
                        }
                    }
                    Err(error) => {
                        this.select_latest_pending = false;
                        this.status = Some(crate::i18n::catalog_error(cx, &error));
                    }
                }
            },
            cx,
        ));
        cx.notify();
    }
    fn selected_release(&self) -> Option<&Release> {
        self.description
            .as_ref()?
            .versions
            .iter()
            .find(|release| Some(&release.id) == self.version.as_ref())
    }
    fn toggle_selection(&mut self, cx: &mut Context<Self>) {
        if self.working
            || !self
                .compatibility
                .as_ref()
                .is_some_and(Compatibility::can_install)
        {
            return;
        }
        let (Some(project), Some(version)) =
            (self.selected.clone(), self.selected_release().cloned())
        else {
            return;
        };
        if version.file.is_none() {
            return;
        }
        if self.queue.len() >= MAX_MODS
            && !self
                .queue
                .iter()
                .any(|choice| choice.provider == self.provider && choice.project == project.id)
        {
            self.status = Some(crate::i18n::localized_format!(
                cx,
                "You can select up to {MAX_MODS} files per download",
                "Puedes seleccionar hasta {MAX_MODS} archivos por descarga",
                MAX_MODS = MAX_MODS
            ));
            cx.notify();
            return;
        }
        let key = (self.provider, project.id.clone());
        if let Some(api) = &self.api {
            api.remember_release(self.provider, version.clone());
        }
        self.version_names.insert(key.clone(), version.name.clone());
        if let Some(image) = self
            .rows
            .iter()
            .find(|row| row.project.id == project.id)
            .and_then(|row| row.image.clone())
        {
            self.review_icons.insert(key, image);
        }
        let choice = ChosenMod {
            provider: self.provider,
            project: project.id.clone(),
            version: version.id.clone(),
            title: project.title.clone(),
            icon: project.icon.clone(),
        };
        if let Some(index) = self.queue.iter().position(|existing| {
            existing.provider == choice.provider && existing.project == choice.project
        }) {
            if self.queue[index].version == choice.version {
                self.queue.remove(index);
            } else {
                self.queue[index] = choice;
            }
        } else if self.queue.len() < MAX_MODS {
            self.queue.push(choice);
        } else {
            self.status = Some(crate::i18n::localized_format!(
                cx,
                "You can select up to {MAX_MODS} files per download",
                "Puedes seleccionar hasta {MAX_MODS} archivos por descarga",
                MAX_MODS = MAX_MODS
            ));
        }
        let keys: std::collections::HashSet<_> = self
            .queue
            .iter()
            .map(|choice| (choice.provider, choice.project.clone()))
            .collect();
        self.version_names.retain(|key, _| keys.contains(key));
        let stale: Vec<_> = self
            .review_icons
            .keys()
            .filter(|key| !keys.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            if let Some(image) = self.review_icons.remove(&key) {
                crate::images::release(image, cx);
            }
        }
        self.prepare_plan(true, cx);
        cx.notify();
    }
    fn prepare_plan(&mut self, clear: bool, cx: &mut Context<Self>) {
        self.planning_task = None;
        self.plan_icon_task = None;
        self.decision = None;
        if clear {
            self.plan = None;
        }
        self.plan_error = None;
        if self.queue.is_empty() {
            self.planning = false;
            self.plan = None;
            return;
        }
        let (Some(api), Some(compatibility)) = (self.api.clone(), self.compatibility.clone())
        else {
            return;
        };
        self.planning = true;
        let store = self.store.clone();
        let name = self.name.clone();
        let choices = self.queue.clone();
        self.planning_task = Some(self.run(
            async move {
                match api.plan(store.clone(), name.clone(), compatibility.clone(), choices.clone()).await {
                    Ok(plan) => Ok((plan, None)),
                    Err(error) => api.plan_roots(store, name, compatibility, choices).await.map(|plan| (plan, Some(error))),
                }
            },
            |this, result, cx| {
                this.planning = false;
                match result {
                    Ok((plan, dependency_error)) => {
                        this.plan = Some(plan);
                        this.plan_error = dependency_error.map(|error| crate::i18n::localized_format!(cx, "Could not resolve dependencies: {error}. You can uncheck Download dependencies to continue without them.", "No se pudieron resolver las dependencias: {error}. Puedes desmarcar Descargar dependencias para continuar sin ellas.", error = crate::i18n::catalog_error(cx, &error)));
                        this.load_plan_icons(cx);
                    }
                    Err(error) => {
                        this.plan = None;
                        this.plan_error = Some(crate::i18n::catalog_error(cx, &error));
                    }
                }
            },
            cx,
        ));
        cx.notify();
    }
    fn load_plan_icons(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else {
            return;
        };
        let needed: std::collections::HashSet<_> = plan
            .files
            .iter()
            .map(|item| (item.choice.provider, item.choice.project.clone()))
            .collect();
        let stale: Vec<_> = self
            .review_icons
            .keys()
            .filter(|key| !needed.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            if let Some(image) = self.review_icons.remove(&key) {
                crate::images::release(image, cx);
            }
        }
        let urls: Vec<_> = plan
            .files
            .iter()
            .filter_map(|item| {
                let key = (item.choice.provider, item.choice.project.clone());
                if self.review_icons.contains_key(&key) {
                    None
                } else {
                    item.choice.icon.clone().map(|url| (key, url))
                }
            })
            .collect();
        let mut request = self.runtime.spawn(async move {
            stream::iter(urls)
                .map(|(key, url)| async move { (key, images::catalog_icon(&url).await.ok()) })
                .buffer_unordered(2)
                .collect::<Vec<_>>()
                .await
        });
        self.plan_icon_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(images) = (&mut request.handle).await {
                let _ = this.update(cx, |this, cx| {
                    for (key, image) in images {
                        if let Some(image) = image {
                            this.review_icons.insert(
                                key,
                                Arc::new(RenderImage::new([image::Frame::new(image)])),
                            );
                        }
                    }
                    cx.notify();
                });
            }
        }));
    }
    fn review(&mut self, cx: &mut Context<Self>) {
        if self.queue.is_empty() || self.working {
            return;
        }
        if let Some(handle) = self.review
            && handle.entity(cx).is_ok()
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
            return;
        }
        if !self.planning {
            self.prepare_plan(false, cx);
        }
        // The window is built on GPUI's next turn, after this update: the
        // confirmation can read the browser to display its plan.
        let source = cx.entity();
        let bounds = gpui::Bounds::centered(None, gpui::size(gpui::px(660.), gpui::px(420.)), cx);
        crate::window_state::open_in(
            "download-confirm",
            cx,
            gpui::WindowOptions {
                kind: gpui::WindowKind::Normal,
                is_resizable: true,
                window_min_size: Some(gpui::size(gpui::px(480.), gpui::px(300.))),
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    title: Some(crate::i18n::text(cx, "Confirmar descarga")),
                    ..Default::default()
                }),
                app_id: Some("com.noxmera.native".into()),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let view = cx.new(|cx| DownloadReview::new(&source, cx));
                view.focus_handle(cx).focus(window, cx);
                view
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.review = Some(handle),
                    Err(error) => this.status = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }
    fn install(
        &mut self,
        include_dependencies: bool,
        omitted: &std::collections::HashSet<ModKey>,
        cx: &mut Context<Self>,
    ) {
        if self.working {
            return;
        }
        if self.planning || (include_dependencies && self.plan_error.is_some()) {
            return;
        }
        let Some(plan) = self
            .plan
            .as_ref()
            .map(|plan| plan.with_selection(include_dependencies, omitted))
        else {
            return;
        };
        self.install_plan(plan, cx);
    }
    fn install_plan(&mut self, plan: InstallPlan, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !plan.files.is_empty()) else {
            return;
        };
        let store = self.store.clone();
        let game = self.game.clone();
        let mods = (plan.compatibility.kind == ContentKind::Mod)
            .then(|| noxmera_core::mods::ModStore::new(store.clone(), self.name.clone()));
        self.decision = None;
        self.undo = None;
        self.start_download(
            move |control, progress| async move {
                let outcome =
                    mod_catalog::install_reviewed(api, plan, store, game, control, progress)
                        .await?;
                let changed = matches!(outcome, Outcome::Installed(count, _) if count > 0);
                let undo = match mods.filter(|_| changed) {
                    Some(mods) => tokio::task::spawn_blocking(move || mods.last_change())
                        .await
                        .ok()
                        .and_then(|change| change.ok().flatten())
                        .map(|change| change.id),
                    None => None,
                };
                Ok((outcome, undo))
            },
            |this, result, cx| match result {
                Ok((Outcome::Decide(decision), _)) => {
                    this.status = None;
                    this.decision = Some(decision);
                }
                Ok((Outcome::Installed(count, already), undo)) => {
                    cx.emit(BrowserEvent::Installed(count, undo));
                    if this.explorer.is_some() {
                        this.undo = undo.map(|id| (this.name.clone(), id));
                        this.reset_selection(cx);
                        this.refresh_installed(cx);
                        this.status = Some(decision::installed_text(count, &already, cx));
                    } else {
                        this.close_windows(cx);
                    }
                }
                Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
            },
            cx,
        );
    }
    fn start_download<T: Send + 'static, F: Future<Output = Result<T, String>> + Send + 'static>(
        &mut self,
        start: impl FnOnce(DownloadControl, mod_catalog::DownloadProgressCallback) -> F,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.pack_success = None;
        self.working = true;
        self.installing = true;
        self.status = Some("Preparando descarga…".into());
        self.download_progress = None;
        let control = DownloadControl::default();
        self.download_control = Some(control.clone());
        let (sender, mut progress) = tokio::sync::watch::channel(None);
        let mut request = self.runtime.spawn(start(
            control,
            Arc::new(move |value| {
                let _ = sender.send(Some(value));
            }),
        ));
        self.operation = Some(cx.spawn(async move |this, cx| {
            while progress.changed().await.is_ok() {
                let value = progress.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        this.download_progress = value;
                        if !this
                            .download_control
                            .as_ref()
                            .is_some_and(DownloadControl::is_aborted)
                        {
                            this.status = None;
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = (&mut request.handle).await;
            if let Ok(Err(error)) = &result {
                log::error!("Content download failed: {error}");
            }
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                this.installing = false;
                this.download_control = None;
                this.download_progress = None;
                done(
                    this,
                    result.unwrap_or_else(|_| Err("La descarga se interrumpió".into())),
                    cx,
                );
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn abort_download(&mut self, cx: &mut Context<Self>) {
        if self.pending_pack.is_some() && self.download_control.is_none() {
            let pack = self.pending_pack.take();
            let workspace = self.merge_workspace.take();
            // A pack may contain many downloaded files; remove staging off the UI thread.
            cx.background_executor()
                .spawn(async move {
                    drop(pack);
                    drop(workspace);
                })
                .detach();
            self.working = false;
            self.status = Some(mod_catalog::DOWNLOAD_ABORTED.into());
            cx.notify();
            return;
        }
        if self
            .download_control
            .as_ref()
            .is_some_and(DownloadControl::abort)
        {
            self.status = Some("Cancelando descarga…".into());
            cx.notify();
        }
    }
    fn can_abort_download(&self) -> bool {
        self.pending_pack.is_some()
            || self
                .download_control
                .as_ref()
                .is_some_and(DownloadControl::can_abort)
    }
    #[cfg(test)]
    pub(crate) fn fixture_catalog_download(
        store: InstanceStore,
        runtime: NetworkRuntime,
        finish: tokio::sync::oneshot::Receiver<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Self, DownloadControl) {
        // A missing local target avoids HTTP; only the controlled transfer below runs.
        let mut browser = Self::new(
            store.clone(),
            "missing".into(),
            GameLauncher::default(),
            runtime,
            ContentKind::Mod,
            window,
            cx,
        );
        browser.operation = None;
        let mut explorer = Explorer::new(cx);
        explorer.kind = BrowseType::Modpack;
        browser.explorer = Some(explorer);
        browser.loading = false;
        browser.start_download(
            move |control, progress| async move {
                progress(DownloadProgress {
                    phase: mod_catalog::DownloadPhase::Downloading,
                    file: "fixture.mrpack".into(),
                    file_index: 1,
                    file_count: 1,
                    downloaded_bytes: 1,
                    reused_bytes: 0,
                    total_bytes: 2,
                });
                finish.await.map_err(|_| "Fixture cancelled")?;
                if control.is_aborted() {
                    return Err("Fixture aborted".into());
                }
                tokio::task::spawn_blocking(move || {
                    store.create(&noxmera_core::Instance::new(
                        "Downloaded pack".into(),
                        "1.21.1".into(),
                    ))
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                Ok(1)
            },
            |this, result, cx| {
                assert_eq!(this.explorer.as_ref().unwrap().kind, BrowseType::Modpack);
                let count = result.unwrap();
                cx.emit(BrowserEvent::Installed(count, None));
            },
            cx,
        );
        let control = browser.download_control.clone().unwrap();
        (browser, control)
    }
    fn close_windows(&mut self, cx: &mut Context<Self>) {
        let review = self.review.take();
        let window = self.window;
        cx.defer(move |cx| {
            if let Some(review) = review {
                let _ = review.update(cx, |_, window, _| window.remove_window());
            }
            let _ = window.update(cx, |_, window, _| window.remove_window());
        });
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.installing {
            self.abort_download(cx);
            return;
        }
        cx.emit(BrowserEvent::Cancelled);
        self.close_windows(cx);
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use gpui::EntityInputHandler;
    use std::time::Duration;
    #[gpui::test]
    fn hidden_catalog_releases_thumbnails_without_aborting_its_download(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let (finish, receiver) = tokio::sync::oneshot::channel();
        let mut control = None;
        let view = cx.open_window(gpui::size(gpui::px(760.), gpui::px(620.)), |window, cx| {
            let (browser, download) = ModBrowser::fixture_catalog_download(
                InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())),
                NetworkRuntime::new().unwrap(),
                receiver,
                window,
                cx,
            );
            control = Some(download);
            browser
        });
        cx.run_until_parked();
        let weak = view
            .update(cx, |this, _, cx| {
                let image = Arc::new(RenderImage::new([image::Frame::new(
                    image::RgbaImage::new(40, 40),
                )]));
                let weak = Arc::downgrade(&image);
                let project = Project {
                    id: "fixture".into(),
                    title: "Fixture".into(),
                    summary: String::new(),
                    author: String::new(),
                    icon: None,
                    url: String::new(),
                    ..Default::default()
                };
                this.selected = Some(project.clone());
                this.rows.insert(
                    0,
                    1,
                    [Row {
                        project,
                        image: Some(image),
                    }],
                );
                this.visible_range = 0..1;
                this.icon_range = 0..1;
                this.visible(false, cx);
                assert!(this.icon_task.is_none());
                assert!(this.rows.get(0).unwrap().image.is_none());
                this.load_icons(cx);
                assert!(
                    this.icon_task.is_none(),
                    "A late search response must not fetch hidden icons"
                );
                weak
            })
            .unwrap();
        cx.run_until_parked();
        assert!(
            weak.upgrade().is_none(),
            "The hidden catalog must release its image allocation"
        );
        assert!(!control.unwrap().is_aborted());
        view.update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.visible(true, cx);
            assert_eq!(this.rows.get(0).unwrap().project.id, "fixture");
            assert_eq!(this.selected.as_ref().unwrap().id, "fixture");
            assert_eq!(this.icon_range, 0..1);
            assert!(this.installing);
        })
        .unwrap();
        // Finish the fixture before its sender/window are torn down. Otherwise
        // Tokio can deliver "Fixture cancelled" between the two drops.
        finish.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            cx.run_until_parked();
            if view.read_with(cx, |this, _| !this.installing).unwrap() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Fixture did not finish"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[gpui::test]
    async fn typing_debounces_resets_the_timer_and_enter_cancels_it(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(temp.path()));
            crate::ui::input::init(cx);
        });
        let paths = noxmera_core::LauncherPaths::new(temp.path());
        // Missing instance fails locally, so this test never sends an HTTP request.
        let view = cx.open_window(gpui::size(gpui::px(760.), gpui::px(620.)), |window, cx| {
            ModBrowser::new(
                InstanceStore::new(paths),
                "missing".into(),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                ContentKind::Mod,
                window,
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.query.update(cx, |input, cx| input.set_value("xa", cx))
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.active_query, "");
            this.query
                .update(cx, |input, cx| input.set_value("xaero", cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        view.update(cx, |this, _, _| assert_eq!(this.active_query, ""))
            .unwrap();
        cx.executor().advance_clock(Duration::from_millis(101));
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.active_query, "xaero");
            assert!(this.debounce_task.is_none());
            let generation = this.search_generation;
            this.query.update(cx, |_, cx| cx.notify());
            assert_eq!(this.search_generation, generation);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.query
                .update(cx, |input, cx| input.set_value("sodium", cx));
        })
        .unwrap();
        cx.run_until_parked();
        let generation = view
            .update(cx, |this, _, cx| {
                this.search(0, cx);
                assert_eq!(this.active_query, "sodium");
                this.search_generation
            })
            .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.search_generation, generation);
            this.working = true;
            this.query
                .update(cx, |input, cx| input.set_value("bobby", cx));
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.active_query, "sodium");
            this.working = false;
            this.query_changed(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(301));
        cx.run_until_parked();
        view.update(cx, |this, _, _| assert_eq!(this.active_query, "bobby"))
            .unwrap();
        view.update(cx, |this, window, cx| {
            this.query.update(cx, |input, cx| {
                input.set_value("", cx);
                input.replace_and_mark_text_in_range(None, "猫", None, window, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(501));
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(this.active_query, "bobby");
            assert!(this.debounce_task.is_none());
            this.query
                .update(cx, |input, cx| input.unmark_text(window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(301));
        cx.run_until_parked();
        view.update(cx, |this, _, _| assert_eq!(this.active_query, "猫"))
            .unwrap();
    }
}
