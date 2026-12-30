//! The main window: the instance library and the screens opened from its sidebar.
use crate::editor::InstanceEditor;
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    accounts::Accounts,
    catalog::Catalog,
    create::{CreateInstance, CreationEvent},
    runtime::NetworkRuntime,
    theme,
    ui::button::{button, control},
    ui::input::TextInput,
};
use gpui::{
    Context, Div, FocusHandle, IntoElement, MouseButton, Render, Role, Task,
    UniformListScrollHandle, Window, div, img, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::{InstancePage, InstanceStore, game::GameLauncher, mod_catalog::Provider};
mod instance_actions;
use instance_actions::PlayState;

mod instance_groups;
mod launcher_keys;
mod overlays;
mod shortcuts;
mod sidebar;
#[cfg(test)]
mod tests;
mod windows;
use instance_groups::InstanceGroup;
use launcher_keys::NavItem;
type InstanceTimes = std::collections::HashMap<String, Option<u64>>;
type LibraryPage = (InstancePage, u64, InstanceTimes);
enum Screen {
    Instances,
    Global,
    Import(gpui::Entity<crate::instance_import::ImportPanel>),
    Sync(gpui::Entity<crate::sync::SyncPanel>),
    Catalog(gpui::Entity<Catalog>),
    Skins(gpui::Entity<crate::skins::Skins>),
}

/// What a main-window keyboard shortcut asks for (see `shortcut`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shortcut {
    NewInstance,
    Settings,
    Import,
    Reload,
    Launch,
    Edit,
    Instances,
    Skins,
    Catalog(Provider),
    Global,
    Sync,
}

#[derive(Clone)]
enum InstanceDialog {
    Disconnect(crate::global::Disconnect),
    Rename {
        name: String,
        input: gpui::Entity<TextInput>,
    },
    Delete {
        name: String,
    },
    Group {
        name: String,
        input: gpui::Entity<TextInput>,
        expanded: bool,
    },
}
/// Where an instance's menu was opened, which stays lit while it is open.
#[derive(Clone, Copy, PartialEq)]
enum MenuOn {
    Card,
    Recent,
}
struct ContextMenu {
    name: String,
    on: MenuOn,
    position: crate::ui::list_menu::ListMenu,
}

/// Its dialogs while they fade out.
#[derive(Default)]
struct Leaving {
    dialog: crate::ui::closing::Closing<InstanceDialog>,
    spotlight: crate::ui::closing::Closing<gpui::Entity<crate::spotlight::Spotlight>>,
    exporting: crate::ui::closing::Closing<gpui::Entity<crate::instance_archive::ExportPanel>>,
    creation: crate::ui::closing::Closing<gpui::Entity<CreateInstance>>,
}

pub struct Launcher {
    focus: FocusHandle,
    runtime: NetworkRuntime,
    screen: Screen,
    sync: Option<gpui::Entity<crate::sync::SyncPanel>>,
    importer: Option<gpui::Entity<crate::instance_import::ImportPanel>>,
    import_subscription: Option<gpui::Subscription>,
    modpack_file_subscription: Option<gpui::Subscription>,
    catalog: Option<gpui::Entity<Catalog>>,
    /// Kept after the first visit so entering Skins does not rebuild (and flash) it.
    skins: Option<gpui::Entity<crate::skins::Skins>>,
    catalog_subscription: Option<gpui::Subscription>,
    exporting: Option<gpui::Entity<crate::instance_archive::ExportPanel>>,
    export_subscription: Option<gpui::Subscription>,
    creation: Option<gpui::Entity<CreateInstance>>,
    restore_focus: bool,
    creation_subscription: Option<gpui::Subscription>,
    store: InstanceStore,
    page: InstancePage,
    total_play_time: u64,
    instance_times: InstanceTimes,
    hovered_instance: Option<String>,
    /// Keyboard zones (see `launcher_keys`): the sidebar and the instance cards.
    nav_focus: FocusHandle,
    nav_cursor: usize,
    cards_focus: FocusHandle,
    card_cursor: Option<String>,
    /// Card size, layout, details and order (Settings → Appearance), and the
    /// window width the vertical rows were measured for.
    library: noxmera_core::launcher_settings::LibraryView,
    library_width: f32,
    cat_background: crate::cat_background::CatBackground,
    library_dirty: bool,
    /// The first library read shows "Loading instances"; later ones run quietly.
    library_loaded: bool,
    library_task: Option<Task<()>>,
    editors: std::collections::HashMap<String, gpui::WindowHandle<InstanceEditor>>,
    /// Editors asked for that do not exist yet, with what to do in them then.
    opening_editors: std::collections::HashMap<String, Vec<windows::EditorAction>>,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    cards_scroll: gpui::ListState,
    groups: Vec<InstanceGroup>,
    library_indices: Vec<usize>,
    collapsed_groups: std::collections::HashSet<String>,
    /// How open each group is on its way, and now (0–1).
    group_folds: std::collections::HashMap<String, (crate::ui::motion::Stretch, f32)>,
    settings: Option<gpui::WindowHandle<crate::settings::Settings>>,
    icon_window: Option<gpui::WindowHandle<crate::icon_picker::IconPicker>>,
    group_scroll: std::collections::HashMap<String, gpui::ScrollHandle>,
    accounts: gpui::Entity<Accounts>,
    _account_observer: gpui::Subscription,
    game: GameLauncher,
    global: gpui::Entity<crate::global::GlobalPanel>,
    _global_observer: gpui::Subscription,
    _global_subscription: gpui::Subscription,
    launching: Option<String>,
    /// Preparation progress (0–1) of `launching`, shown on its card and row.
    launch_fraction: f32,
    launch_task: Option<Task<()>>,
    menu: Option<ContextMenu>,
    menu_focus: FocusHandle,
    dialog: Option<InstanceDialog>,
    leaving: Leaving,
    dialog_focus: FocusHandle,
    /// Sidebar navigation scroll, to hint at options hidden below in small windows.
    nav_scroll: gpui::ScrollHandle,
    /// Ctrl+K quick search while open.
    spotlight: Option<gpui::Entity<crate::spotlight::Spotlight>>,
    spotlight_subscription: Option<gpui::Subscription>,
}

/// Bring the main launcher window to the front; false when it is not open.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn focus_main_window(cx: &mut gpui::App) -> bool {
    cx.windows()
        .into_iter()
        .find_map(|window| window.downcast::<Launcher>())
        .is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        })
}

/// Shows a share link (opened from a browser or Discord) in Import → «Importar
/// desde enlace»; false when the main window is not open.
pub(crate) fn open_share(link: String, cx: &mut gpui::App) -> bool {
    cx.windows()
        .into_iter()
        .find_map(|window| window.downcast::<Launcher>())
        .is_some_and(|handle| {
            handle
                .update(cx, |launcher, window, cx| {
                    window.activate_window();
                    launcher.open_import(window, cx);
                    if let Some(importer) = &launcher.importer {
                        importer.update(cx, |panel, cx| panel.open_link(&link, cx));
                    }
                })
                .is_ok()
        })
}

impl Launcher {
    pub fn new(store: InstanceStore, runtime: NetworkRuntime, cx: &mut Context<Self>) -> Self {
        let account_store = noxmera_core::accounts::AccountStore::new(store.paths().clone());
        let accounts = cx.new(|cx| Accounts::new(account_store, runtime.clone(), cx));
        Self::with_accounts(store, runtime, accounts, cx)
    }
    fn with_accounts(
        store: InstanceStore,
        runtime: NetworkRuntime,
        accounts: gpui::Entity<Accounts>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.set_global(crate::launch_ui::LauncherRoot(cx.entity().downgrade()));
        let observer = cx.observe(&accounts, |_, _, cx| cx.notify());
        // A reopened window keeps tracking the games the closed one started.
        let game = cx
            .try_global::<crate::launch_ui::GameProcesses>()
            .map(|games| games.0.clone())
            .unwrap_or_default();
        let global = cx.new(|cx| {
            #[cfg(not(test))]
            let create = crate::global::GlobalPanel::new;
            #[cfg(test)]
            let create = crate::global::GlobalPanel::fixture;
            create(
                store.clone(),
                game.clone(),
                runtime.clone(),
                accounts.clone(),
                None,
                cx,
            )
        });
        let global_observer = cx.observe(&global, |_, _, cx| cx.notify());
        let global_subscription = cx.subscribe(
            &global,
            |this: &mut Self, _, _: &crate::global::GlobalEvent, cx| this.reload_library(cx),
        );
        let mut this = Self {
            focus: cx.focus_handle(),
            runtime,
            screen: Screen::Instances,
            sync: None,
            importer: None,
            import_subscription: None,
            modpack_file_subscription: None,
            catalog: None,
            skins: None,
            catalog_subscription: None,
            exporting: None,
            export_subscription: None,
            creation: None,
            restore_focus: false,
            creation_subscription: None,
            store,
            page: InstancePage::default(),
            total_play_time: 0,
            instance_times: Default::default(),
            hovered_instance: None,
            nav_focus: cx.focus_handle().tab_stop(true),
            nav_cursor: 0,
            cards_focus: cx.focus_handle().tab_stop(true),
            card_cursor: None,
            library: Default::default(),
            library_width: 0.,
            cat_background: Default::default(),
            library_dirty: false,
            library_loaded: false,
            library_task: None,
            editors: std::collections::HashMap::new(),
            opening_editors: Default::default(),
            busy: false,
            message: None,
            task: None,
            scroll: UniformListScrollHandle::new(),
            cards_scroll: gpui::ListState::new(0, gpui::ListAlignment::Top, px(196.)),
            groups: Vec::new(),
            library_indices: Vec::new(),
            collapsed_groups: Default::default(),
            group_folds: Default::default(),
            settings: None,
            icon_window: None,
            group_scroll: Default::default(),
            accounts,
            _account_observer: observer,
            game,
            global,
            _global_observer: global_observer,
            _global_subscription: global_subscription,
            launching: None,
            launch_fraction: 0.,
            launch_task: None,
            menu: None,
            menu_focus: cx.focus_handle(),
            dialog: None,
            leaving: Leaving::default(),
            dialog_focus: cx.focus_handle(),
            spotlight: None,
            spotlight_subscription: None,
            nav_scroll: gpui::ScrollHandle::new(),
        };
        cx.set_global(crate::launch_ui::GameProcesses(this.game.clone()));
        // This subscription outlives the windows, including a close arriving
        // immediately after Java starts and before a view receives StartedGame.
        let mut processes = this.game.subscribe();
        cx.spawn(async move |_, cx| {
            while processes.changed().await.is_ok() {
                cx.update(crate::launch_ui::quit_if_idle);
            }
        })
        .detach();
        this.refresh(cx);
        this
    }

    /// One filesystem job at a time; the UI thread never waits on disk or a lock.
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
        let operation = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = operation.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(result) => {
                        apply(this, result, cx);
                        let names = this
                            .page
                            .instances
                            .iter()
                            .map(|instance| instance.name.clone())
                            .collect();
                        this.global
                            .update(cx, |panel, cx| panel.reload_bindings(names, cx));
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                if this.library_dirty && !this.busy {
                    this.reload_library(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn library_page(store: &InstanceStore) -> Result<LibraryPage, String> {
        let mut page = store.list_summaries().map_err(|error| error.to_string())?;
        let mut total = 0u64;
        let mut times = InstanceTimes::new();
        let mut recent = Vec::with_capacity(page.instances.len());
        for instance in std::mem::take(&mut page.instances) {
            let seconds = match store.play_time(&instance.name) {
                Ok(time) => {
                    total = total.saturating_add(time.total_seconds);
                    Some(time.total_seconds)
                }
                Err(error) => {
                    if page.warnings.len() < 20 {
                        page.warnings.push(format!("{}: {error}", instance.name));
                    }
                    None
                }
            };
            times.insert(instance.name.clone(), seconds);
            let activity = match store.activity(&instance.name) {
                Ok(activity) => activity.latest(),
                Err(error) => {
                    if page.warnings.len() < 20 {
                        page.warnings.push(format!("{}: {error}", instance.name));
                    }
                    0
                }
            };
            recent.push((instance, activity));
        }
        recent.sort_unstable_by(|(a, at), (b, bt)| bt.cmp(at).then_with(|| a.name.cmp(&b.name)));
        page.instances = recent.into_iter().map(|(instance, _)| instance).collect();
        Ok((page, total, times))
    }

    /// A modpack file chosen in Import installs through its provider's catalog.
    fn install_modpack_file(
        &mut self,
        path: std::path::PathBuf,
        kind: noxmera_core::mod_catalog::modpack::LocalModpack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let provider = match kind {
            noxmera_core::mod_catalog::modpack::LocalModpack::Modrinth => Provider::Modrinth,
            noxmera_core::mod_catalog::modpack::LocalModpack::CurseForge => Provider::CurseForge,
        };
        self.open_catalog(provider, window, cx);
        if let Some(catalog) = &self.catalog {
            catalog.update(cx, |catalog, cx| {
                catalog.install_local_modpack(path, kind, cx)
            });
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.hovered_instance = None;
        self.screen = Screen::Instances;
        self.menu = None;
        self.reload_library(cx);
    }

    pub(crate) fn reload_library(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.library_dirty = true;
            return;
        }
        self.library_dirty = false;
        #[cfg(not(test))]
        self.global
            .update(cx, |panel, cx| panel.refresh_if_stale(cx));
        let store = self.store.clone();
        if self.library_loaded {
            // Coming back to Instances re-reads in the background: no busy
            // cards, and an unchanged library is left exactly as it is.
            let task = cx
                .background_executor()
                .spawn(async move { Self::library_page(&store) });
            self.library_task = Some(cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.busy {
                        // A job owns the library now; it reloads when done.
                        this.library_dirty = true;
                        return;
                    }
                    match result {
                        Ok((page, total, times)) => {
                            this.total_play_time = total;
                            this.instance_times = times;
                            if page != this.page {
                                this.set_page(page);
                            }
                            // Global links change without the library changing
                            // (publishing, following, stopping): always re-read them,
                            // or the menu misses "Stop sharing" until a restart.
                            let names = this
                                .page
                                .instances
                                .iter()
                                .map(|instance| instance.name.clone())
                                .collect();
                            this.global
                                .update(cx, |panel, cx| panel.reload_bindings(names, cx));
                        }
                        Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                    }
                    cx.notify();
                });
            }));
            return;
        }
        self.library_loaded = true;
        self.job(
            move || Self::library_page(&store),
            |this, (page, total, times), _| {
                this.total_play_time = total;
                this.instance_times = times;
                this.set_page(page);
            },
            cx,
        );
    }
    pub(crate) fn icons_changed(&mut self, cx: &mut Context<Self>) {
        self.reload_library(cx);
    }
    pub(crate) fn global_changed(&mut self, cx: &mut Context<Self>) {
        self.global
            .update(cx, |panel, _| panel.invalidate_catalog());
        self.reload_library(cx);
    }

    fn select(&mut self, name: String, cx: &mut Context<Self>) {
        self.open_editor(name, None, cx);
    }

    /// Follow Settings → Appearance: re-sort and re-measure the groups when the
    /// view changes, and when the window width changes the vertical rows.
    fn sync_library_view(&mut self, window: &Window, cx: &mut Context<Self>) {
        use noxmera_core::launcher_settings::LibraryLayout;
        let view = cx
            .try_global::<crate::settings::Preferences>()
            .map(|preferences| preferences.0.library)
            .unwrap_or_default();
        let width = f32::from(window.viewport_size().width);
        let resized = (width - self.library_width).abs() > 0.5;
        self.library_width = width;
        if view != self.library {
            let resort = view.sort != self.library.sort;
            self.library = view;
            if resort {
                self.sort_groups();
            }
            self.cards_scroll.reset(self.groups.len());
        } else if resized && view.layout == LibraryLayout::Vertical {
            self.cards_scroll.remeasure_items(0..self.groups.len());
        }
    }
}

/// The first dropped file Import can read: an exported instance ZIP or a
/// modpack (.mrpack, CurseForge ZIP).
pub(crate) fn importable_archive(paths: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    paths
        .iter()
        .find(|path| {
            path.is_file()
                && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("mrpack")
                })
        })
        .cloned()
}
impl Launcher {
    /// The page on the right of the sidebar, with the status lines.
    fn render_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let palette = theme::palette(cx);
        let mut content = div()
            .id("main-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_6()
            // Instances: the first group title lines up with the sidebar's MINECRAFT.
            // Without the launcher's title bar, the sidebar starts with the app's name
            // and the label sits 16 px lower.
            .when(matches!(self.screen, Screen::Instances), |content| {
                content.pt(px(if crate::platform::OWN_TITLEBAR {
                    12.
                } else {
                    28.
                }))
            })
            // Skins: its scroll bar goes by the window edge, not 24 px inside it.
            .when(matches!(self.screen, Screen::Skins(_)), |content| {
                content.pr(px(24. - crate::skins::RIGHT_BLEED))
            })
            .gap_5();
        if matches!(self.screen, Screen::Instances) && !crate::platform::OWN_TITLEBAR {
            content = content.child(
                div()
                    .map(crate::ui::typography::title(
                        crate::ui::typography::DISPLAY_LABEL,
                        0.,
                        cx,
                    ))
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(cx, "INSTANCIAS")),
            );
        }
        if !matches!(self.screen, Screen::Instances) {
            self.cat_background.clear(window, cx);
        }
        self.follow_folds(window, cx);
        content = match &self.screen {
            Screen::Global => content.child(div().flex_1().min_h_0().child(self.global.clone())),
            Screen::Import(panel) => content.child(div().flex_1().min_h_0().child(panel.clone())),
            Screen::Sync(sync) => content.child(div().flex_1().min_h_0().child(sync.clone())),
            Screen::Skins(skins) => content.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .size_full()
                    .overflow_hidden()
                    .child(skins.clone()),
            ),
            Screen::Catalog(catalog) => {
                content.child(div().flex_1().min_h_0().child(catalog.clone()))
            }
            Screen::Instances => {
                let settings = cx.global::<crate::settings::Preferences>().0.cat.clone();
                let background = self.cat_background.render(&settings, window, cx);
                content.child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .children(background)
                        .child(self.render_instances(window, cx)),
                )
            }
        };
        if crate::updater::available(cx) {
            content = content.child(button(
                "launcher-update",
                crate::updater::action_label(cx),
                false,
                |this: &mut Self, _, cx| {
                    this.open_settings_page(Some(crate::settings::Page::General), cx)
                },
                cx,
            ));
        }
        if let Some(message) = &self.message {
            content = content.child(crate::ui::motion::notice(
                message,
                div()
                    .id("launcher-status")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, message.as_str()))
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(cx, message.as_str())),
                cx,
            ));
        }
        for warning in &self.page.warnings {
            content = content.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.warning))
                    .child(crate::i18n::shown(cx, warning)),
            );
        }
        if matches!(self.screen, Screen::Instances) {
            content = content.child(self.library_footer(cx));
        }
        content
    }

    /// Bottom bar of the library: count, time played and New instance.
    fn library_footer(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let count = self.page.instances.len();
        let mut label = if count == 1 {
            crate::i18n::localized_format!(cx, "{} instance", "{} instancia", count)
        } else {
            crate::i18n::localized_format!(cx, "{} instances", "{} instancias", count)
        };
        if crate::global::launch_gate::checking(cx) {
            label.push_str(&crate::i18n::localized_format!(
                cx,
                " | Looking for updates",
                " | Buscando actualizaciones"
            ));
        }
        let time = &cx.global::<crate::settings::Preferences>().0.minecraft;
        if let Some(name) = &self.hovered_instance {
            let played = match self.instance_times.get(name).copied().flatten() {
                Some(seconds) => crate::ui::panels::format_duration(seconds, time.always_hours),
                None => crate::i18n::localized_format!(cx, "Unavailable", "No disponible"),
            };
            label.push_str(&crate::i18n::localized_format!(
                cx,
                " | Time played: {}",
                " | Tiempo jugado: {}",
                played
            ));
        } else if time.show_total_time {
            label.push_str(&crate::i18n::localized_format!(
                cx,
                " | Total played: {}",
                " | Tiempo total: {}",
                crate::ui::panels::format_duration(self.total_play_time, time.always_hours)
            ));
        }
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(palette.border))
            .pt_3()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(label),
            )
            .child(
                crate::ui::button::accent_button(
                    "new-instance",
                    crate::i18n::text(cx, "+ Nueva instancia"),
                    self.busy || self.creation.is_some(),
                    |this, window, cx| this.open_creation(window, cx),
                    cx,
                )
                .flex_shrink_0(),
            )
    }
}
impl Render for Launcher {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| &menu.position);
        let palette = theme::palette(cx);
        if let Some(catalog) = &self.catalog {
            let visible = matches!(self.screen, Screen::Catalog(_));
            catalog.update(cx, |panel, cx| panel.visible(visible, cx));
        }
        if let Some(importer) = &self.importer {
            let visible = matches!(self.screen, Screen::Import(_));
            importer.update(cx, |panel, cx| panel.visible(visible, cx));
        }
        if let Some(skins) = &self.skins {
            let visible = matches!(self.screen, Screen::Skins(_));
            skins.update(cx, |page, cx| page.visible(visible, cx));
        }
        self.global.update(cx, |panel, cx| {
            panel.visible(matches!(self.screen, Screen::Global), cx)
        });
        // Removing a menu must not leave keyboard actions aimed at its detached focus node.
        let stale_overlay = (self.menu.is_none() && self.menu_focus.is_focused(_window))
            || (self.dialog.is_none() && self.dialog_focus.is_focused(_window));
        if self.restore_focus || _window.focused(cx).is_none() || stale_overlay {
            self.focus.focus(_window, cx);
            self.restore_focus = false;
        }

        self.sync_library_view(_window, cx);
        let sidebar = self.render_sidebar(_window, cx);
        let page = match &self.screen {
            Screen::Instances => "instances-page",
            Screen::Global => "global-page",
            Screen::Import(_) => "import-page",
            Screen::Sync(_) => "sync-page",
            Screen::Skins(_) => "skins-page",
            Screen::Catalog(catalog) => catalog.read(cx).catalog_provider().label(),
        };
        let content = self.render_content(_window, cx);
        let content =
            crate::ui::motion::page(page, rgb(theme::palette(cx).background), content, cx);
        let root = div()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.text))
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::BODY_SIZE,
            ));
        self.with_actions(root, cx)
            .map(|root| {
                #[cfg(any(target_os = "windows", target_os = "macos"))]
                {
                    let title = match &self.screen {
                        Screen::Instances => crate::i18n::text(cx, "Instancias"),
                        Screen::Global => "Global".into(),
                        Screen::Import(_) => crate::i18n::text(cx, "Import"),
                        Screen::Skins(_) => crate::i18n::text(cx, "Skins"),
                        Screen::Sync(_) => crate::i18n::text(cx, "Sync"),
                        Screen::Catalog(catalog) => {
                            catalog.read(cx).catalog_provider().label().into()
                        }
                    };
                    root.child(crate::ui::titlebar::render(title, _window, cx))
                }
                #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                {
                    root
                }
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(sidebar)
                    .child(content),
            )
            .children(self.render_menu(cx))
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(dialog, leaving.dialog),
                cx,
                |this, cx| this.render_dialog(cx),
            ))
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(spotlight, leaving.spotlight),
                cx,
                |this, cx| this.spotlight_overlay(cx),
            ))
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(exporting, leaving.exporting),
                cx,
                |this, cx| this.export_overlay(cx),
            ))
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(creation, leaving.creation),
                cx,
                |this, cx| this.creation_overlay(_window, cx),
            ))
            .children(crate::ui::list_menu::closing(cx))
    }
}

/// Shared loader defaults for library rows, cards and drag previews.
fn instance_icon(reference: Option<&str>, loader: Option<&str>, edge: f32, cx: &gpui::App) -> Div {
    crate::instance_icons::render(reference, loader, edge, cx)
}

/// A library icon, grey while its Global copy waits for the opening check.
fn library_icon(instance: &noxmera_core::Instance, edge: f32, cx: &gpui::App) -> Div {
    crate::instance_icons::render_with(
        instance.icon.as_deref(),
        instance.loader.as_deref(),
        edge,
        crate::global::launch_gate::waiting(&instance.name, cx),
        cx,
    )
}
