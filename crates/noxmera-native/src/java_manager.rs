//! Shared installed-runtime list and downloader, embedded in Settings or used as a picker.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    runtime::NetworkRuntime,
    theme,
    ui::button::button,
    ui::input::TextInput,
    ui::panels as form,
    ui::select::{OptionItem, Select, Selection},
};
use gpui::{
    Context, Div, Entity, EventEmitter, Render, Role, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, div, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::{
    LauncherPaths,
    game::GameLauncher,
    java::{
        self, DownloadControl, InstalledJava, JavaPhase, JavaProgress, JavaProvider, JavaRelease,
    },
    minecraft::RuntimeRequirement,
};
use std::{path::PathBuf, sync::Arc};
pub struct JavaSelected(pub PathBuf);
pub struct JavaInstalled(pub PathBuf);
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Installed,
    Download,
}
pub struct JavaManager {
    paths: LauncherPaths,
    runtime: NetworkRuntime,
    game: GameLauncher,
    page: Page,
    installed: Vec<InstalledJava>,
    visible: Vec<usize>,
    selected: Option<usize>,
    releases: Vec<JavaRelease>,
    release_selected: Option<usize>,
    provider: JavaProvider,
    major: u32,
    architecture: String,
    search: Entity<TextInput>,
    provider_select: Entity<Select>,
    major_select: Entity<Select>,
    arch_select: Entity<Select>,
    scroll: UniformListScrollHandle,
    loading: bool,
    working: bool,
    removing: bool,
    progress: Option<JavaProgress>,
    control: Option<DownloadControl>,
    status: Option<SharedString>,
    error: bool,
    protected: Option<PathBuf>,
    installed_task: Option<Task<()>>,
    catalog_task: Option<Task<()>>,
    majors_task: Option<Task<()>>,
    operation: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    standalone: bool,
    focus: gpui::FocusHandle,
    download_window: Option<gpui::WindowHandle<JavaManager>>,
    download_subscription: Option<Subscription>,
    download_closed: Option<Subscription>,
    pending_installed: Option<PathBuf>,
    close_after_operation: bool,
    _state_observer: Task<()>,
}
impl EventEmitter<JavaSelected> for JavaManager {}
impl EventEmitter<JavaInstalled> for JavaManager {}
use crate::i18n::tr_shared as tr;
impl JavaManager {
    pub fn downloader(
        paths: LauncherPaths,
        runtime: NetworkRuntime,
        game: GameLauncher,
        requirement: RuntimeRequirement,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_page(
            paths,
            runtime,
            game,
            requirement.major,
            requirement.architecture,
            Page::Download,
            cx,
        )
        .standalone()
    }
    pub fn operation_active(&self) -> bool {
        self.working || self.removing || self.downloader_open()
    }
    pub fn prepare_native_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.working {
            self.close_after_operation = true;
            self.abort(cx);
            false
        } else {
            self.catalog_task = None;
            self.majors_task = None;
            true
        }
    }
    pub fn new(
        paths: LauncherPaths,
        runtime: NetworkRuntime,
        game: GameLauncher,
        major: u32,
        architecture: String,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_page(
            paths,
            runtime,
            game,
            major,
            architecture,
            Page::Installed,
            cx,
        )
    }
    fn with_page(
        paths: LauncherPaths,
        runtime: NetworkRuntime,
        game: GameLauncher,
        major: u32,
        architecture: String,
        page: Page,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search Java installations", 128, cx));
        let provider_select = cx.new(|cx| Select::with_search("Provider", "Search…", cx));
        provider_select.update(cx, |select, cx| {
            select.set_items(
                JavaProvider::ALL
                    .into_iter()
                    .map(|p| OptionItem::new(p.key().into(), p.label().into()))
                    .collect(),
                Some("temurin".into()),
                cx,
            )
        });
        let major_select = cx.new(|cx| Select::with_search("Java version", "Search…", cx));
        major_select.update(cx, |select, cx| {
            select.set_items(
                [25, 21, 17, 16, 11, 8]
                    .into_iter()
                    .map(|major| OptionItem::new(major.to_string(), format!("Java {major}")))
                    .collect(),
                Some(major.to_string()),
                cx,
            )
        });
        let arch_select = cx.new(|cx| Select::with_search("Architecture", "Search…", cx));
        arch_select.update(cx, |select, cx| {
            select.set_items(
                vec![
                    OptionItem::new("aarch64".into(), "ARM64".into()),
                    OptionItem::new("x86_64".into(), "x64 / Intel".into()),
                    OptionItem::new("x86".into(), "x86 (32-bit)".into()),
                ],
                Some(architecture.clone()),
                cx,
            )
        });
        let subscriptions = vec![
            cx.observe(&search, |this, _, cx| {
                this.filter(cx);
                cx.notify();
            }),
            cx.subscribe(&provider_select, |this, _, event: &Selection, cx| {
                if let Some(provider) = JavaProvider::ALL.into_iter().find(|p| p.key() == event.0) {
                    this.provider = provider;
                    this.load_catalog(cx);
                }
            }),
            cx.subscribe(&major_select, |this, _, event: &Selection, cx| {
                if let Ok(major) = event.0.parse() {
                    this.major = major;
                    this.load_catalog(cx);
                }
            }),
            cx.subscribe(&arch_select, |this, _, event: &Selection, cx| {
                this.architecture = event.0.clone();
                this.load_catalog(cx);
            }),
            cx.on_release(|this, cx| {
                if let Some(control) = &this.control {
                    control.abort();
                }
                if let Some(handle) = this.download_window.take() {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                }
            }),
        ];
        let mut changes = game.subscribe();
        let state_observer = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            paths,
            runtime,
            game,
            page,
            installed: Vec::new(),
            visible: Vec::new(),
            selected: None,
            releases: Vec::new(),
            release_selected: None,
            provider: JavaProvider::Temurin,
            major,
            architecture,
            search,
            provider_select,
            major_select,
            arch_select,
            scroll: UniformListScrollHandle::new(),
            loading: false,
            working: false,
            removing: false,
            progress: None,
            control: None,
            status: None,
            error: false,
            protected: None,
            installed_task: None,
            catalog_task: None,
            majors_task: None,
            operation: None,
            _subscriptions: subscriptions,
            standalone: false,
            focus: cx.focus_handle(),
            download_window: None,
            download_subscription: None,
            download_closed: None,
            pending_installed: None,
            close_after_operation: false,
            _state_observer: state_observer,
        };
        if page == Page::Installed {
            this.refresh(cx);
        } else {
            this.load_catalog(cx);
            this.load_majors(cx);
        }
        this
    }
    pub fn standalone(mut self) -> Self {
        self.standalone = true;
        self
    }
    pub fn downloader_open(&self) -> bool {
        self.download_window.is_some()
    }
    pub fn focus_download(&self, cx: &mut gpui::App) {
        if let Some(handle) = self.download_window {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.downloader_open() {
            self.focus_download(cx);
            return;
        }
        if self.working {
            self.close_after_operation = true;
            self.abort(cx);
        } else {
            // Idle close must not wait for an outstanding catalog request or rescan.
            self.catalog_task = None;
            self.majors_task = None;
            window.remove_window();
        }
    }
    pub fn protect(&mut self, path: Option<PathBuf>) {
        self.protected = path;
    }
    pub fn close_selectors(&self, cx: &mut gpui::App) {
        for select in [&self.provider_select, &self.major_select, &self.arch_select] {
            select.update(cx, |select, cx| select.close(cx));
        }
    }
    fn filter(&mut self, cx: &gpui::App) {
        let query = self.search.read(cx).value().to_lowercase();
        self.visible = self
            .installed
            .iter()
            .enumerate()
            .filter(|(_, j)| {
                format!(
                    "{} {} {} {}",
                    j.version,
                    j.architecture,
                    j.vendor,
                    crate::ui::path_display::display(&j.executable)
                )
                .to_lowercase()
                .contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
        if self.selected.is_some_and(|i| !self.visible.contains(&i)) {
            self.selected = None;
        }
        self.scroll = UniformListScrollHandle::new();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.downloader_open() {
            return;
        }
        let paths = self.paths.clone();
        let selected = self
            .selected
            .and_then(|i| self.installed.get(i))
            .map(|j| j.executable.clone());
        let work = cx
            .background_executor()
            .spawn(async move { java::list_installations(&paths) });
        self.installed_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(java) => {
                        this.installed = java;
                        this.selected = selected
                            .and_then(|p| this.installed.iter().position(|j| j.executable == p));
                        this.filter(cx);
                    }
                    Err(error) => {
                        this.status = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
    }
    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        self.catalog_task = None;
        self.loading = true;
        self.releases.clear();
        self.release_selected = None;
        self.status = None;
        self.error = false;
        self.scroll = UniformListScrollHandle::new();
        let requirement = RuntimeRequirement {
            major: self.major,
            architecture: self.architecture.clone(),
        };
        let provider = self.provider;
        let mut request = self
            .runtime
            .spawn(java::available_releases(provider, requirement));
        self.catalog_task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(Ok(releases)) => {
                        this.releases = releases;
                        this.release_selected = (!this.releases.is_empty()).then_some(0);
                    }
                    Ok(Err(error)) => {
                        this.status = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                    Err(_) => {
                        this.status = Some(tr(
                            cx,
                            "Could not load Java versions.",
                            "No se pudieron cargar las versiones Java.",
                        ));
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn open_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.downloader_open() {
            self.focus_download(cx);
            return;
        }
        if self.working || self.removing {
            return;
        }
        let child = cx.new(|cx| {
            Self::with_page(
                self.paths.clone(),
                self.runtime.clone(),
                self.game.clone(),
                self.major,
                self.architecture.clone(),
                Page::Download,
                cx,
            )
            .standalone()
        });
        self.show_downloader(child, window, cx);
    }
    fn show_downloader(
        &mut self,
        child: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.downloader_open() {
            self.focus_download(cx);
            return;
        }
        if crate::window_state::opening(Some("java-download"), cx) {
            return;
        }
        self.focus.focus(window, cx);
        let parent = window.window_handle();
        self.download_subscription = Some(cx.subscribe(
            &child,
            |this, _, installed: &JavaInstalled, cx| {
                this.pending_installed = Some(installed.0.clone());
                if let Some(handle) = this.download_window {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                }
            },
        ));
        let bounds = gpui::Bounds::centered(None, gpui::size(px(820.), px(560.)), cx);
        let title = tr(cx, "Download Java", "Descargar Java");
        crate::window_state::open_in(
            "java-download",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(640.), px(440.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title),
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let weak = child.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |child, cx| {
                        if child.working {
                            child.close_after_operation = true;
                            child.abort(cx);
                            false
                        } else {
                            child.catalog_task = None;
                            child.majors_task = None;
                            let _ = window;
                            true
                        }
                    })
                    .unwrap_or(true)
                });
                child
            },
            move |this, result, cx| {
                match result {
                    Ok(handle) => {
                        this.download_window = Some(handle);
                        let id = handle.window_id();
                        let weak = cx.entity().downgrade();
                        this.download_closed = Some(cx.on_window_closed(move |cx, closed| {
                            if closed != id {
                                return;
                            }
                            let _ = weak.update(cx, |this, cx| {
                                this.download_window = None;
                                this.download_subscription = None;
                                this.download_closed = None;
                                if let Some(path) = this.pending_installed.take() {
                                    this.status = Some(tr(
                                        cx,
                                        "Java installed. Select it and press Use selected.",
                                        "Java instalado. Selecciónalo y pulsa Usar seleccionado.",
                                    ));
                                    this.error = false;
                                    this.refresh_selected(path, cx);
                                }
                                cx.notify();
                            });
                            // Finish closing the child before asking AppKit to activate the parent.
                            cx.defer(move |cx| {
                                let _ = parent.update(cx, |_, window, _| window.activate_window());
                            });
                        }));
                    }
                    Err(error) => {
                        this.status = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                        this.download_subscription = None;
                    }
                }
                cx.notify();
            },
        );
    }
    fn load_majors(&mut self, cx: &mut Context<Self>) {
        // Refresh major choices once when entering the downloader. Failures keep Minecraft majors.
        let mut request = self.runtime.spawn(java::available_majors());
        self.majors_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(Ok(majors)) = (&mut request.handle).await {
                let _ = this.update(cx, |this, cx| {
                    this.major_select.update(cx, |select, cx| {
                        select.set_items(
                            majors
                                .into_iter()
                                .map(|major| {
                                    OptionItem::new(major.to_string(), format!("Java {major}"))
                                })
                                .collect(),
                            Some(this.major.to_string()),
                            cx,
                        )
                    });
                    cx.notify();
                });
            }
        }));
    }
    fn start_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(release) = self
            .release_selected
            .and_then(|i| self.releases.get(i))
            .cloned()
        else {
            return;
        };
        if self.working {
            return;
        }
        let own_window = window.window_handle();
        self.working = true;
        self.progress = None;
        self.status = None;
        self.error = false;
        let control = DownloadControl::default();
        self.control = Some(control.clone());
        let paths = self.paths.clone();
        let (sender, mut progress) = tokio::sync::watch::channel(None);
        let mut request = self.runtime.spawn(release.install(
            paths,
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
                        this.progress = value;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                this.control = None;
                this.progress = None;
                match result {
                    Ok(Ok(java)) => {
                        cx.emit(JavaInstalled(java.executable));
                        this.status = Some(tr(
                            cx,
                            "Java installed. Select it and press Use selected.",
                            "Java instalado. Selecciónalo y pulsa Usar seleccionado.",
                        ));
                    }
                    Ok(Err(error)) => {
                        this.error = error != noxmera_core::mod_catalog::DOWNLOAD_ABORTED;
                        this.status = Some(crate::i18n::text(cx, error));
                    }
                    Err(_) => {
                        this.error = true;
                        this.status = Some(tr(
                            cx,
                            "Java installation interrupted.",
                            "Instalación Java interrumpida.",
                        ));
                    }
                }
                if this.close_after_operation {
                    cx.defer(move |cx| {
                        let _ = own_window.update(cx, |_, window, _| window.remove_window());
                    });
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn refresh_selected(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| input.set_value("", cx));
        let paths = self.paths.clone();
        let work = cx
            .background_executor()
            .spawn(async move { java::list_installations(&paths) });
        self.installed_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(java) => {
                        this.installed = java;
                        this.selected = this.installed.iter().position(|j| j.executable == path);
                        this.filter(cx);
                    }
                    Err(error) => {
                        this.status = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
    }
    fn use_selected(&mut self, cx: &mut Context<Self>) {
        if self.downloader_open() {
            return;
        }
        if let Some(java) = self.selected.and_then(|i| self.installed.get(i)) {
            cx.emit(JavaSelected(java.executable.clone()));
        }
    }
    fn can_remove(&self) -> bool {
        self.selected
            .and_then(|i| self.installed.get(i))
            .is_some_and(|java| {
                java.managed_directory
                    .as_ref()
                    .is_some_and(|directory| !java::draft_references(directory))
                    && self
                        .protected
                        .as_ref()
                        .is_none_or(|p| p != &java.executable)
            })
            && !self.working
            && !self.downloader_open()
            && !self.removing
            && !self.game.has_active_games()
    }
    fn remove(&mut self, cx: &mut Context<Self>) {
        if !self.can_remove() {
            return;
        }
        let path = self.installed[self.selected.unwrap()].executable.clone();
        let paths = self.paths.clone();
        let game = self.game.clone();
        let protected = self.protected.clone();
        self.removing = true;
        self.status = None;
        let work = cx.background_executor().spawn(async move {
            let _reservation = game.reserve_java_removal()?;
            if protected.is_some_and(|p| std::fs::canonicalize(p).is_ok_and(|p| p == path)) {
                return Err("Este Java está seleccionado en el borrador de ajustes".into());
            }
            java::remove_installation(&paths, &path)
        });
        self.operation = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.removing = false;
                match result {
                    Ok(instances) => {
                        this.status = Some(if instances.is_empty() {
                            tr(cx, "Java removed.", "Java eliminado.")
                        } else {
                            let names = instances.join(", ");
                            crate::i18n::localized_format!(
                                cx,
                                "Java removed. {names} will use another compatible Java, or offer to download one when launched.",
                                "Java eliminado. {names} usará otro Java compatible o, al lanzar, ofrecerá descargarlo.",
                                names = names
                            )
                            .into()
                        });
                        this.error = false;
                        this.selected = None;
                        this.refresh(cx);
                    }
                    Err(error) => {
                        this.status = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Why the selected Java cannot be deleted now, if anything stops it.
    fn remove_blocker(&self, cx: &gpui::App) -> Option<SharedString> {
        let java = self.selected.and_then(|i| self.installed.get(i))?;
        if java.managed_directory.is_none() {
            return Some(tr(
                cx,
                "This Java is installed outside Noxmera. Remove it through your system's package manager.",
                "Este Java está instalado fuera de Noxmera. Elimínalo mediante el gestor de paquetes del sistema.",
            ));
        }
        if java
            .managed_directory
            .as_ref()
            .is_some_and(|directory| java::draft_references(directory))
            || self
                .protected
                .as_ref()
                .is_some_and(|path| path == &java.executable)
        {
            return Some(tr(
                cx,
                "This Java is selected in the settings draft. Choose another Java first.",
                "Este Java está seleccionado en el borrador de ajustes. Elige otro Java primero.",
            ));
        }
        self.game.has_active_games().then(|| {
            tr(
                cx,
                "Stop Minecraft before removing Java.",
                "Detén Minecraft antes de eliminar Java.",
            )
        })
    }
    /// The system confirmation (Recycle Bin), like every other Delete.
    fn request_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() || self.downloader_open() || self.removing {
            return;
        }
        self.status = self.remove_blocker(cx);
        self.error = self.status.is_some();
        cx.notify();
        if self.status.is_some() {
            return;
        }
        let name = self
            .selected
            .and_then(|i| self.installed.get(i))
            .map(|java| format!("Java {} ({})", java.version, java.vendor));
        let prompt = crate::ui::delete_prompt::confirm(window, name.as_deref(), 1, cx);
        cx.spawn(async move |this, cx| {
            if prompt.await == Ok(crate::ui::delete_prompt::DELETE) {
                let _ = this.update(cx, |this, cx| this.remove(cx));
            }
        })
        .detach();
    }
    fn abort(&mut self, cx: &mut Context<Self>) {
        if self.control.as_ref().is_some_and(DownloadControl::abort) {
            self.status = Some(tr(cx, "Cancelling…", "Cancelando…"));
            cx.notify();
        }
    }
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.working || self.removing || self.downloader_open();
        let refresh = button(
            "java-refresh",
            tr(cx, "Refresh", "Actualizar"),
            busy,
            |this, _, cx| {
                if this.page == Page::Installed {
                    this.refresh(cx);
                } else {
                    this.load_catalog(cx);
                }
            },
            cx,
        )
        .flex_shrink_0();
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .min_w_0();
        if self.page == Page::Installed {
            bar = bar
                .child(form::field(&self.search, !busy, cx).flex_1())
                .child(
                    button(
                        "java-open-download",
                        tr(cx, "Download Java", "Descargar Java"),
                        busy,
                        |this, window, cx| this.open_download(window, cx),
                        cx,
                    )
                    .flex_shrink_0(),
                );
        }
        bar.child(refresh)
    }
    fn rows(&mut self, cx: &mut Context<Self>) -> Div {
        let count = if self.page == Page::Installed {
            self.visible.len()
        } else {
            self.releases.len()
        };
        let p = theme::palette(cx);
        if self.loading {
            return div()
                .flex_1()
                .min_h_0()
                .p_4()
                .child(crate::ui::progress::loading(
                    "java-versions-loading",
                    tr(cx, "Loading Java versions…", "Cargando versiones Java…"),
                    cx,
                ));
        }
        if count == 0 {
            let empty = if self.page == Page::Installed {
                tr(
                    cx,
                    "No matching Java installations found.",
                    "No se encontraron instalaciones Java.",
                )
            } else {
                tr(
                    cx,
                    "No releases for this provider, version and architecture. Try another selection.",
                    "No hay versiones para esta combinación. Prueba otro proveedor, versión o arquitectura.",
                )
            };
            return div().flex_1().min_h_0().p_4().child(form::note(empty, cx));
        }
        div()
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(rgb(p.border))
            .child(
                uniform_list(
                    "java-rows",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|row| {
                                let (label, detail, selected) = if this.page == Page::Installed {
                                    let index = this.visible[row];
                                    let java = &this.installed[index];
                                    (
                                        format!(
                                            "Java {} | {} | {}",
                                            java.version, java.architecture, java.vendor
                                        ),
                                        crate::ui::path_display::display(&java.executable),
                                        this.selected == Some(index),
                                    )
                                } else {
                                    let java = &this.releases[row];
                                    (
                                        format!(
                                            "Java {} | {} | {}",
                                            java.version,
                                            java.requirement.architecture,
                                            java.package_type
                                        ),
                                        format!(
                                            "{} | {}",
                                            java.name,
                                            if java.size == 0 {
                                                tr(
                                                    cx,
                                                    "Size checked before download",
                                                    "Tamaño verificado antes de descargar",
                                                )
                                                .to_string()
                                            } else {
                                                format!("{:.1} MiB", java.size as f64 / 1048576.)
                                            }
                                        ),
                                        this.release_selected == Some(row),
                                    )
                                };
                                crate::ui::button::marked(
                                    // By what it shows: its place changes with the search.
                                    format!("java-row {detail}"),
                                    label.clone(),
                                    this.working || this.removing || this.downloader_open(),
                                    selected,
                                    (p.selection, p.panel),
                                    move |this, _, cx| {
                                        if this.page == Page::Installed {
                                            this.selected = Some(this.visible[row]);
                                        } else {
                                            this.release_selected = Some(row);
                                        }
                                        cx.notify();
                                    },
                                    cx,
                                )
                                .w_full()
                                .h(px(62.))
                                .flex_col()
                                .items_start()
                                .justify_center()
                                .gap_1()
                                .overflow_hidden()
                                .border_0()
                                .border_b_1()
                                .child(
                                    div()
                                        .text_size(crate::ui::typography::xs())
                                        .text_color(rgb(p.muted))
                                        .truncate()
                                        .child(detail),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .with_tracked_scrollbars(&self.scroll)
                .size_full(),
            )
    }
    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let mut footer = div().flex().flex_col().flex_shrink_0().gap_2().pt_3();
        let p = theme::palette(cx);
        if let Some(status) = &self.status {
            footer = footer.child(
                div()
                    .id("java-status")
                    .role(Role::Label)
                    .aria_label(status.clone())
                    // Wraps: removal notes name instances and must be read whole.
                    .min_w_0()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(if self.error { p.danger } else { p.muted }))
                    .child(crate::i18n::shown(cx, &status)),
            );
        }
        if self.working {
            let text = if let Some(progress) = &self.progress {
                let phase = match progress.phase {
                    JavaPhase::Resolving => tr(cx, "Checking package", "Comprobando paquete"),
                    JavaPhase::Downloading => tr(cx, "Downloading", "Descargando"),
                    JavaPhase::Extracting => tr(cx, "Preparing files", "Preparando archivos"),
                    JavaPhase::Installing => tr(cx, "Installing", "Instalando"),
                };
                format!(
                    "{phase} | {:.0}% | {:.1}/{:.1} MiB | {}",
                    progress.fraction() * 100.,
                    progress.downloaded_bytes as f64 / 1048576.,
                    progress.total_bytes as f64 / 1048576.,
                    progress.file
                )
            } else {
                tr(cx, "Preparing download…", "Preparando descarga…").to_string()
            };
            let fraction = self.progress.as_ref().map_or(0., |p| {
                if p.phase == JavaPhase::Installing {
                    1.
                } else {
                    p.fraction()
                }
            });
            let left = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .id("java-progress-label")
                        .role(Role::Label)
                        .aria_label(text.clone())
                        .text_size(crate::ui::typography::sm())
                        .truncate()
                        .child(text),
                )
                .child(crate::ui::progress::bar(
                    "java-progress",
                    Some(fraction),
                    cx,
                ));
            return footer.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(left)
                    .child(button(
                        "java-abort",
                        "Abort",
                        !self
                            .control
                            .as_ref()
                            .is_some_and(DownloadControl::can_abort),
                        |this, _, cx| this.abort(cx),
                        cx,
                    )),
            );
        }
        let actions = if self.page == Page::Download {
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(
                    "java-download-close",
                    tr(cx, "Close", "Cerrar"),
                    false,
                    |this, window, cx| this.request_close(window, cx),
                    cx,
                ))
                .child(button(
                    "java-download",
                    tr(cx, "Download", "Descargar"),
                    self.loading || self.release_selected.is_none(),
                    |this, window, cx| this.start_download(window, cx),
                    cx,
                ))
        } else {
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(button(
                    "java-remove",
                    tr(cx, "Delete", "Eliminar"),
                    self.selected.is_none() || self.removing || self.downloader_open(),
                    |this, window, cx| this.request_remove(window, cx),
                    cx,
                ))
                .child(button(
                    "java-use",
                    tr(cx, "Use selected", "Usar seleccionado"),
                    self.selected.is_none() || self.removing || self.downloader_open(),
                    |this, _, cx| this.use_selected(cx),
                    cx,
                ))
        };
        footer.child(actions)
    }
}
impl Render for JavaManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.page == Page::Installed {
            let weak = cx.entity().downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                weak.update(cx, |this, cx| {
                    if this.downloader_open() {
                        this.focus_download(cx);
                        false
                    } else {
                        true
                    }
                })
                .unwrap_or(true)
            });
        }
        for select in [&self.provider_select, &self.major_select, &self.arch_select] {
            select.update(cx, |select, cx| select.set_disabled(self.working, cx));
        }
        let mut root = div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                this.request_close(window, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.downloader_open() {
                    this.focus_download(cx);
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" {
                    this.request_close(window, cx);
                    cx.stop_propagation();
                }
            }))
            .when(self.page == Page::Installed, |root| {
                root.child(self.toolbar(cx))
            });
        if self.page == Page::Download {
            root = root
                .when(!crate::platform::OWN_TITLEBAR, |root| {
                    root.child(div().text_size(crate::ui::typography::xl()).child(tr(
                        cx,
                        "Download Java",
                        "Descargar Java",
                    )))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(if window.bounds().size.width < px(800.) {
                                    170.
                                } else {
                                    200.
                                }))
                                .child(self.provider_select.clone()),
                        )
                        .child(
                            div()
                                .w(px(if window.bounds().size.width < px(800.) {
                                    110.
                                } else {
                                    140.
                                }))
                                .child(self.major_select.clone()),
                        )
                        .child(
                            div()
                                .w(px(if window.bounds().size.width < px(800.) {
                                    120.
                                } else {
                                    165.
                                }))
                                .child(self.arch_select.clone()),
                        )
                        .child(div().flex_1())
                        .child(self.toolbar(cx)),
                );
        }
        let root = root
            .relative()
            .child(self.rows(cx))
            .child(self.footer(cx))
            .when(self.standalone && self.downloader_open(), |root| {
                root.child(form::modal_blocker(
                    |this: &mut Self, _, cx| this.focus_download(cx),
                    cx,
                ))
            });
        if self.standalone {
            let p = theme::palette(cx);
            crate::platform::window_frame(
                if self.page == Page::Download {
                    tr(cx, "Download Java", "Descargar Java")
                } else {
                    tr(cx, "Java installations", "Instalaciones Java")
                },
                None,
                div()
                    .size_full()
                    .p_5()
                    .bg(rgb(p.background))
                    .text_color(rgb(p.text))
                    .font_family(crate::ui::typography::body(cx))
                    .child(root),
                window,
                cx,
            )
        } else {
            root.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn recovery_downloader_preselects_java8_and_requested_architecture(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            let mut manager = JavaManager::downloader(
                LauncherPaths::new(root.path()),
                NetworkRuntime::new().unwrap(),
                GameLauncher::default(),
                RuntimeRequirement {
                    major: 8,
                    architecture: "x86_64".into(),
                },
                cx,
            );
            manager.catalog_task = None;
            manager.majors_task = None;
            manager
        });
        window
            .update(cx, |this, _, cx| {
                assert!(this.page == Page::Download);
                assert_eq!(this.major, 8);
                assert_eq!(this.architecture, "x86_64");
                assert!(this.standalone);
                this.working = true;
                this.control = Some(DownloadControl::default());
                assert!(!this.prepare_native_close(cx));
                assert!(this.control.as_ref().unwrap().is_aborted());
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
    #[gpui::test]
    fn java_picker_keeps_progress_abort_and_actions_in_short_window(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            JavaManager::new(
                LauncherPaths::new(root.path()),
                NetworkRuntime::new().unwrap(),
                Default::default(),
                21,
                std::env::consts::ARCH.into(),
                cx,
            )
            .standalone()
        });
        cx.run_until_parked();
        window
            .update(cx, |this, _, cx| {
                this.installed = (0..200)
                    .map(|i| InstalledJava {
                        executable: PathBuf::from(format!("/fixture/{i}/bin/java")),
                        version: "21.0.1".into(),
                        major: 21,
                        architecture: "aarch64".into(),
                        vendor: "Fixture".into(),
                        managed_directory: None,
                    })
                    .collect();
                this.filter(cx);
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        window
            .read_with(cx, |this, _| {
                let bounds = this.scroll.0.borrow().base_handle.bounds();
                assert!(bounds.size.height > px(100.));
                assert!(bounds.bottom() < px(410.));
            })
            .unwrap();
        window
            .update(cx, |this, _, cx| {
                this.working = true;
                this.control = Some(DownloadControl::default());
                this.progress = Some(JavaProgress {
                    phase: JavaPhase::Downloading,
                    file: "fixture.tar.gz".into(),
                    downloaded_bytes: 50,
                    total_bytes: 100,
                });
                this.abort(cx);
                assert!(this.control.as_ref().unwrap().is_aborted());
                assert!(this.status.is_some());
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
    #[gpui::test]
    fn installed_search_and_protection_use_paths_without_starting_java(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let manager = cx.new(|cx| {
            JavaManager::new(
                LauncherPaths::new(root.path()),
                NetworkRuntime::new().unwrap(),
                Default::default(),
                21,
                std::env::consts::ARCH.into(),
                cx,
            )
        });
        cx.run_until_parked();
        manager.update(cx, |this, cx| {
            let directory = root.path().join("managed-fixture");
            let executable = directory.join("bin/java");
            this.installed = vec![InstalledJava {
                executable: executable.clone(),
                version: "21.0.1".into(),
                major: 21,
                architecture: "aarch64".into(),
                vendor: "Fixture".into(),
                managed_directory: Some(directory),
            }];
            this.selected = Some(0);
            this.filter(cx);
            assert!(this.can_remove());
            this.protect(Some(executable.clone()));
            assert!(!this.can_remove());
            assert!(this.remove_blocker(cx).is_some());
            this.protect(None);
            let draft = noxmera_core::java::DraftProtection::default();
            draft.set(&executable.to_string_lossy());
            assert!(!this.can_remove());
            assert!(this.remove_blocker(cx).is_some());
            drop(draft);
            assert!(this.can_remove());
            assert!(this.remove_blocker(cx).is_none());
            this.installed[0].managed_directory = None;
            assert!(this.remove_blocker(cx).is_some());
            this.search
                .update(cx, |input, cx| input.set_value("missing", cx));
            this.filter(cx);
            assert!(this.visible.is_empty());
            this.search
                .update(cx, |input, cx| input.set_value("aarch64", cx));
            this.filter(cx);
            assert_eq!(this.visible, [0]);
        });
    }
    #[gpui::test]
    fn downloader_is_unique_blocks_parent_and_refreshes_after_close(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            JavaManager::new(
                LauncherPaths::new(root.path()),
                NetworkRuntime::new().unwrap(),
                Default::default(),
                21,
                std::env::consts::ARCH.into(),
                cx,
            )
            .standalone()
        });
        cx.run_until_parked();
        let child = window
            .update(cx, |this, window, cx| {
                this.search
                    .update(cx, |input, cx| input.set_value("keep this search", cx));
                let child = cx.new(|cx| {
                    JavaManager::new(
                        this.paths.clone(),
                        this.runtime.clone(),
                        this.game.clone(),
                        21,
                        this.architecture.clone(),
                        cx,
                    )
                    .standalone()
                });
                child.update(cx, |this, _| this.page = Page::Download);
                this.show_downloader(child.clone(), window, cx);
                child
            })
            .unwrap();
        // The downloader window opens on the next foreground turn.
        cx.run_until_parked();
        let child = window
            .update(cx, |this, window, cx| {
                let handle = this.download_window.unwrap();
                this.open_download(window, cx);
                assert_eq!(
                    this.download_window.unwrap().window_id(),
                    handle.window_id()
                );
                assert!(this.page == Page::Installed);
                assert!(this.downloader_open());
                let _ = child;
                handle
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "x");
        window
            .read_with(cx, |this, cx| {
                assert_eq!(this.search.read(cx).value(), "keep this search")
            })
            .unwrap();
        cx.update_window(child.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, cx| {
                assert!(!this.downloader_open());
                assert!(this.page == Page::Installed);
                assert_eq!(this.search.read(cx).value(), "keep this search");
            })
            .unwrap();
        // Success uses a separate event, closes the downloader and refreshes the installed list.
        let child = window
            .update(cx, |this, window, cx| {
                let child = cx.new(|cx| {
                    JavaManager::new(
                        this.paths.clone(),
                        this.runtime.clone(),
                        this.game.clone(),
                        21,
                        this.architecture.clone(),
                        cx,
                    )
                    .standalone()
                });
                child.update(cx, |this, _| this.page = Page::Download);
                this.show_downloader(child.clone(), window, cx);
                child
            })
            .unwrap();
        cx.run_until_parked();
        child.update(cx, |_, cx| {
            cx.emit(JavaInstalled("/fixture/new/bin/java".into()))
        });
        cx.run_until_parked();
        window
            .read_with(cx, |this, cx| {
                assert!(!this.downloader_open());
                assert!(this.page == Page::Installed);
                assert!(this.status.is_some());
                assert!(this.search.read(cx).value().is_empty());
            })
            .unwrap();
    }
    #[gpui::test]
    fn idle_close_cancels_catalog_without_waiting_or_rescanning(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            JavaManager::new(
                LauncherPaths::new(root.path()),
                NetworkRuntime::new().unwrap(),
                Default::default(),
                21,
                std::env::consts::ARCH.into(),
                cx,
            )
            .standalone()
        });
        cx.run_until_parked();
        window
            .update(cx, |this, window, cx| {
                this.page = Page::Download;
                this.loading = true;
                this.catalog_task = Some(cx.spawn(async |_, _| std::future::pending::<()>().await));
                this.majors_task = Some(cx.spawn(async |_, _| std::future::pending::<()>().await));
                this.request_close(window, cx);
                assert!(this.catalog_task.is_none());
                assert!(this.majors_task.is_none());
            })
            .unwrap();
        cx.run_until_parked();
        assert!(window.read_with(cx, |_, _| ()).is_err());
    }
    #[gpui::test]
    fn closing_downloader_requests_abort_and_waits_for_operation(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            JavaManager::new(
                LauncherPaths::new(root.path()),
                NetworkRuntime::new().unwrap(),
                Default::default(),
                21,
                std::env::consts::ARCH.into(),
                cx,
            )
            .standalone()
        });
        cx.run_until_parked();
        window
            .update(cx, |this, window, cx| {
                this.page = Page::Download;
                this.working = true;
                this.control = Some(DownloadControl::default());
                this.request_close(window, cx);
                assert!(this.close_after_operation);
                assert!(this.control.as_ref().unwrap().is_aborted());
            })
            .unwrap();
        window.read_with(cx, |_, _| ()).unwrap();
        window
            .update(cx, |this, window, cx| {
                this.working = false;
                this.request_close(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(window.read_with(cx, |_, _| ()).is_err());
    }
}
