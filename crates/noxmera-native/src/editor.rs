//! Independent instance editor, opening on the console.
mod conflicts;
mod crash_card;
mod java_recovery;
mod last_good;
mod pack_update;
mod review_card;
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    editor_columns::EditorColumns, mod_manager::ModManager, runtime::NetworkRuntime, theme,
    ui::button::button, ui::input::TextInput,
};
use gpui::{
    Context, Div, Entity, Focusable, IntoElement, PathPromptOptions, Render, Role, Task, Window,
    div, prelude::*, px, rgb,
};
use noxmera_core::{
    InstanceDocument, InstanceSettings, InstanceStore,
    game::{GameLauncher, GameState},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Console,
    Mods,
    Resources,
    Shaders,
    Worlds,
    Schematics,
    Servers,
    Global,
    Screenshots,
    Settings,
}
impl Section {
    const ALL: [Self; 10] = [
        Self::Console,
        Self::Mods,
        Self::Resources,
        Self::Shaders,
        Self::Worlds,
        Self::Schematics,
        Self::Servers,
        Self::Global,
        Self::Screenshots,
        Self::Settings,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Console => "Consola",
            Self::Mods => "Mods",
            Self::Resources => "Packs de recursos",
            Self::Shaders => "Packs de shaders",
            Self::Worlds => "Mundos",
            Self::Schematics => "Schematics",
            Self::Servers => "Servidores",
            Self::Global => "Global",
            Self::Screenshots => "Capturas",
            Self::Settings => "Ajustes",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    General,
    Java,
    Optimization,
}
mod footer;
mod java_picker;
mod launch;
mod loader_version;
mod optimization;
mod settings_view;
#[cfg(test)]
mod tests;
struct SettingsDraft {
    document: InstanceDocument,
    draft: InstanceSettings,
    inherited_memory: [u32; 2],
}
pub struct InstanceEditor {
    focus: gpui::FocusHandle,
    /// The sections sidebar is one tab stop (`nav_key`).
    nav_focus: gpui::FocusHandle,
    /// Keyboard zones: Launch / Kill / Close, the settings tabs, their options and their footer.
    game_focus: gpui::FocusHandle,
    settings_tabs_focus: gpui::FocusHandle,
    settings_content_focus: gpui::FocusHandle,
    settings_footer_focus: gpui::FocusHandle,
    nav_cursor: Option<usize>,
    name: String,
    store: InstanceStore,
    section: Section,
    columns: EditorColumns,
    /// Language and launch label the columns were measured for.
    columns_key: Option<(bool, &'static str, (gpui::SharedString, u16))>,
    mods: Entity<ModManager>,
    resources: Option<Entity<ModManager>>,
    shaders: Option<Entity<ModManager>>,
    worlds: Option<Entity<crate::worlds::WorldManager>>,
    schematics: Option<Entity<crate::schematics::SchematicManager>>,
    /// Schematics appears only while an enabled Litematica JAR is installed.
    litematica: bool,
    litematica_task: Option<Task<()>>,
    /// Keeps the list on screen up to date with its folder.
    _folder_watch: Task<()>,
    servers: Option<Entity<crate::servers::Servers>>,
    global: Option<Entity<crate::global::GlobalPanel>>,
    screenshots: Option<Entity<crate::screenshots::Screenshots>>,
    game: GameLauncher,
    accounts: Entity<crate::accounts::Accounts>,
    runtime: NetworkRuntime,
    console: Entity<crate::console::Console>,
    _console_observer: gpui::Subscription,
    _mods_observer: gpui::Subscription,
    _content_observers: Vec<gpui::Subscription>,
    _state_observer: Task<()>,
    editor: Option<SettingsDraft>,
    memory_inputs: [Entity<TextInput>; 2],
    memory_sliders: [crate::ui::memory_slider::MemorySlider; 2],
    _input_observers: Vec<gpui::Subscription>,
    settings_scroll: gpui::ScrollHandle,
    settings_page: SettingsPage,
    optimization: optimization::Optimization,
    loader_versions: loader_version::LoaderVersions,
    pack_update_window: Option<gpui::WindowHandle<pack_update::PackUpdateWindow>>,
    sync_prompt: bool,
    sync_report: Option<String>,
    launch_inputs: [Entity<TextInput>; 5], // Width, height, auto-join, JVM arguments, Java path.
    play_time: u64,
    time_task: Option<Task<()>>,
    java_window: Option<gpui::WindowHandle<crate::java_manager::JavaManager>>,
    java_subscription: Option<gpui::Subscription>,
    /// Launches resumed after a Java download (tests cannot run a real launch).
    #[cfg(test)]
    resumed_launches: usize,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
    launching: bool,
    killing: bool,
    kill_task: Option<Task<()>>,
    crash: crash_card::Crash,
    crash_leaving: crate::ui::closing::Closing<crash_card::Told>,
    /// Instance review of the mods folder (Mods section).
    review: Vec<noxmera_core::mods::review::Finding>,
    review_leaving: crate::ui::closing::Closing<Vec<noxmera_core::mods::review::Finding>>,
    review_fingerprint: Option<Vec<(String, u64)>>,
    review_task: Option<Task<()>>,
    conflicts: conflicts::Conflicts,
    last_good: last_good::LastGood,
}
impl InstanceEditor {
    /// The Resource packs or Shader packs pane, created (and reading its
    /// folder) on first use. `true` when it was created by this call.
    fn content_pane(
        &mut self,
        section: Section,
        cx: &mut Context<Self>,
    ) -> (Entity<ModManager>, bool) {
        let kind = if section == Section::Resources {
            noxmera_core::content::ContentKind::ResourcePack
        } else {
            noxmera_core::content::ContentKind::Shader
        };
        let target = if section == Section::Resources {
            &mut self.resources
        } else {
            &mut self.shaders
        };
        if let Some(manager) = target {
            return (manager.clone(), false);
        }
        let manager = cx.new(|cx| {
            ModManager::for_content(
                self.store.clone(),
                self.name.clone(),
                self.game.clone(),
                self.runtime.clone(),
                kind,
                cx,
            )
            .with_shared_search()
        });
        *target = Some(manager.clone());
        self._content_observers
            .push(cx.observe(&manager, |_, _, cx| cx.notify()));
        (manager, true)
    }
    /// Hovering a pack tab reads its folder in the background, so the click
    /// shows the list at once instead of an empty table that fills in.
    fn prefetch_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if matches!(section, Section::Resources | Section::Shaders) && self.section != section {
            let (manager, created) = self.content_pane(section, cx);
            if created {
                manager.update(cx, |manager, cx| manager.visible(false, cx));
            }
        }
    }
    /// Switch to `section` (sidebar click or keyboard), loading its pane once.
    fn open_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if section == Section::Mods && !self.mods_available() {
            return;
        }
        if self.section == section {
            return;
        }
        // Keep selection/metadata, but not decoded images in hidden tabs.
        match self.section {
            Section::Global => {
                if let Some(panel) = &self.global {
                    panel.update(cx, |panel, cx| panel.visible(false, cx));
                }
            }
            Section::Screenshots => {
                if let Some(pane) = &self.screenshots {
                    pane.update(cx, |pane, cx| pane.visible(false, cx));
                }
            }
            Section::Mods => self
                .mods
                .update(cx, |manager, cx| manager.visible(false, cx)),
            Section::Settings => self.optimization.hide(cx),
            Section::Resources => {
                if let Some(manager) = &self.resources {
                    manager.update(cx, |manager, cx| manager.visible(false, cx));
                }
            }
            Section::Shaders => {
                if let Some(manager) = &self.shaders {
                    manager.update(cx, |manager, cx| manager.visible(false, cx));
                }
            }
            _ => {}
        }
        self.section = section;
        self.check_litematica(cx);
        match section {
            Section::Global => {
                if let Some(panel) = &self.global {
                    panel.update(cx, |panel, cx| panel.visible(true, cx));
                } else {
                    let panel = cx.new(|cx| {
                        crate::global::GlobalPanel::new(
                            self.store.clone(),
                            self.game.clone(),
                            self.runtime.clone(),
                            self.accounts.clone(),
                            Some(self.name.clone()),
                            cx,
                        )
                    });
                    cx.subscribe(&panel, |this, _, _: &crate::global::GlobalEvent, cx| {
                        this.adopt_document(cx)
                    })
                    .detach();
                    self.global = Some(panel);
                }
            }
            Section::Mods => {
                self.mods
                    .update(cx, |manager, cx| manager.visible(true, cx));
                self.schedule_review(cx);
            }
            Section::Settings if self.settings_page == SettingsPage::Optimization => {
                self.open_optimization(cx);
            }
            Section::Settings => self.load_loader_versions(cx),
            Section::Resources | Section::Shaders => {
                let (manager, created) = self.content_pane(section, cx);
                manager.update(cx, |manager, cx| {
                    manager.visible(true, cx);
                    // A pane created now (or by hovering) is already reading.
                    if !created {
                        manager.refresh_current(cx);
                    }
                });
            }
            Section::Screenshots => {
                if let Some(pane) = &self.screenshots {
                    pane.update(cx, |pane, cx| {
                        pane.visible(true, cx);
                        pane.refresh(cx);
                    });
                } else {
                    self.screenshots = Some(cx.new(|cx| {
                        crate::screenshots::Screenshots::new(
                            self.store.clone(),
                            self.name.clone(),
                            cx,
                        )
                        .with_shared_search()
                    }));
                }
            }
            Section::Servers => {
                if let Some(pane) = &self.servers {
                    pane.update(cx, |pane, cx| pane.refresh(cx));
                } else {
                    let pane = cx.new(|cx| {
                        crate::servers::Servers::new(
                            self.store.clone(),
                            self.name.clone(),
                            self.game.clone(),
                            cx,
                        )
                        .with_shared_search()
                    });
                    self._content_observers.push(cx.subscribe(
                        &pane,
                        |this, _, event: &crate::servers::ServerEvent, cx| {
                            let crate::servers::ServerEvent::Join(server) = event;
                            this.launch_target(Some(server.clone()), cx);
                        },
                    ));
                    self.servers = Some(pane);
                }
            }
            Section::Schematics => {
                if let Some(manager) = &self.schematics {
                    manager.update(cx, |manager, cx| manager.refresh(cx));
                } else {
                    self.schematics = Some(cx.new(|cx| {
                        crate::schematics::SchematicManager::new(
                            self.store.clone(),
                            self.name.clone(),
                            cx,
                        )
                        .with_shared_search()
                    }));
                }
            }
            Section::Worlds => {
                if let Some(manager) = &self.worlds {
                    manager.update(cx, |manager, cx| manager.refresh(0, cx));
                } else {
                    self.worlds = Some(cx.new(|cx| {
                        crate::worlds::WorldManager::new(
                            self.store.clone(),
                            self.name.clone(),
                            self.game.clone(),
                            self.runtime.clone(),
                            cx,
                        )
                        .with_shared_search()
                    }));
                }
            }
            _ => {}
        }
        self.console.update(cx, |console, cx| {
            console.visible(section == Section::Console, cx)
        });
        let list_focus = match section {
            Section::Mods => Some(self.mods.read(cx).focus_handle(cx)),
            Section::Resources => self
                .resources
                .as_ref()
                .map(|pane| pane.read(cx).focus_handle(cx)),
            Section::Shaders => self
                .shaders
                .as_ref()
                .map(|pane| pane.read(cx).focus_handle(cx)),
            Section::Worlds => self
                .worlds
                .as_ref()
                .map(|pane| pane.read(cx).focus_handle(cx)),
            Section::Schematics => self
                .schematics
                .as_ref()
                .map(|pane| pane.read(cx).focus_handle(cx)),
            Section::Servers => self
                .servers
                .as_ref()
                .map(|pane| pane.read(cx).focus_handle(cx)),
            Section::Screenshots => self
                .screenshots
                .as_ref()
                .map(|pane| pane.read(cx).focus_handle(cx)),
            _ => None,
        };
        if let Some(focus) = list_focus {
            focus.focus(window, cx);
        }
        cx.notify();
    }
    /// Sections shown in the sidebar, in order (Schematics only with Litematica).
    fn nav_sections(&self) -> Vec<Section> {
        Section::ALL
            .into_iter()
            .filter(|section| {
                *section != Section::Schematics || self.litematica || self.section == *section
            })
            .collect()
    }
    /// The sidebar is one tab stop: ↑↓ (k/j) move the cursor, Enter/Space open.
    fn nav_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::ui::list_keys::{ListKey, list_key, step};
        if !self.nav_focus.is_focused(window) {
            return;
        }
        let Some((key, _)) = list_key(event) else {
            return;
        };
        let sections = self.nav_sections();
        let current = self
            .nav_cursor
            .or_else(|| sections.iter().position(|s| *s == self.section));
        let Some(index) = step(current, sections.len(), key) else {
            return;
        };
        self.nav_cursor = Some(index);
        if matches!(key, ListKey::Open | ListKey::Toggle) {
            self.open_section(sections[index], window, cx);
            // Opening moves the focus to the pane; keep it on the sidebar.
            self.nav_focus.focus(window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }
    /// Keyboard ring on a sidebar entry.
    fn nav_ring(&self, section: Section, window: &Window) -> bool {
        if !crate::ui::keyboard_focused(&self.nav_focus, window) {
            return false;
        }
        let sections = self.nav_sections();
        let cursor = self
            .nav_cursor
            .or_else(|| sections.iter().position(|s| *s == self.section));
        cursor.and_then(|index| sections.get(index)).copied() == Some(section)
    }
    pub fn new(
        name: String,
        store: InstanceStore,
        game: GameLauncher,
        runtime: NetworkRuntime,
        accounts: Entity<crate::accounts::Accounts>,
        cx: &mut Context<Self>,
    ) -> Self {
        let console = cx.new(|cx| {
            crate::console::Console::new(
                store.clone(),
                name.clone(),
                game.clone(),
                runtime.clone(),
                cx,
            )
        });
        let console_observer = cx.observe(&console, |_, _, cx| cx.notify());
        let mods = cx.new(|cx| {
            ModManager::new(
                store.clone(),
                name.clone(),
                game.clone(),
                runtime.clone(),
                cx,
            )
            .with_shared_search()
        });
        let observer = cx.observe(&mods, |this: &mut Self, _, cx| {
            // The review reruns only if the mods folder really changed.
            if this.section == Section::Mods || this.crash.is_told() {
                this.schedule_review(cx);
            }
            cx.notify();
        });
        mods.update(cx, |manager, cx| manager.visible(false, cx));
        let mut changes = game.subscribe();
        let state_observer = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                if this
                    .update(cx, |this, cx| {
                        this.refresh_play_time(cx);
                        if let Some(servers) = &this.servers {
                            servers.update(cx, |_, cx| cx.notify());
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let memory_inputs = ["Initial memory (MiB)", "Maximum memory (MiB)"]
            .map(|label| cx.new(|cx| TextInput::new(crate::i18n::text(cx, label), 10, cx)));
        let memory_sliders = memory_inputs
            .each_ref()
            .map(|input| crate::ui::memory_slider::MemorySlider::new(input.clone(), cx));
        let launch_inputs = [
            "Width (pixels)",
            "Height (pixels)",
            "Auto-join target",
            "Java arguments",
            "Java executable",
        ]
        .map(|label| {
            cx.new(|cx| {
                TextInput::new(
                    crate::i18n::text(cx, label),
                    if label == "Java arguments" {
                        8192
                    } else if label == "Java executable" {
                        4096
                    } else {
                        1024
                    },
                    cx,
                )
            })
        });
        launch_inputs[4].update(cx, |input, _| {
            let protection = noxmera_core::java::DraftProtection::default();
            input.observe_value(move |value| protection.set(value));
        });
        let mut input_observers: Vec<_> = memory_inputs
            .iter()
            .chain(launch_inputs.iter())
            .map(|input| {
                cx.observe(input, |this, _, cx| {
                    this.message = None;
                    cx.notify();
                })
            })
            .collect();
        input_observers.push(
            cx.observe_global::<crate::settings::Preferences>(|this, cx| this.refresh_defaults(cx)),
        );
        // Launch waits for / offers the library's Global check.
        input_observers
            .push(cx.observe_global::<crate::global::launch_gate::LaunchGate>(|_, cx| cx.notify()));
        cx.on_release(|this, cx| {
            this.optimization.hide(cx);
            this.forget_crash(cx);
        })
        .detach();
        let mut this = Self {
            focus: cx.focus_handle(),
            nav_focus: cx.focus_handle().tab_stop(true),
            game_focus: cx.focus_handle(),
            settings_tabs_focus: cx.focus_handle().tab_stop(true),
            settings_content_focus: cx.focus_handle(),
            settings_footer_focus: cx.focus_handle(),
            nav_cursor: None,
            name: name.clone(),
            store,
            section: Section::Console,
            columns: EditorColumns::default(),
            columns_key: None,
            mods,
            resources: None,
            shaders: None,
            worlds: None,
            schematics: None,
            litematica: false,
            litematica_task: None,
            _folder_watch: crate::folder_watch::watch(
                cx,
                Self::watched_folder,
                Self::folder_changed,
            ),
            servers: None,
            global: None,
            screenshots: None,
            game,
            accounts,
            runtime,
            console,
            _console_observer: console_observer,
            _mods_observer: observer,
            _content_observers: Vec::new(),
            _state_observer: state_observer,
            editor: None,
            memory_inputs,
            memory_sliders,
            _input_observers: input_observers,
            settings_scroll: gpui::ScrollHandle::new(),
            settings_page: SettingsPage::General,
            optimization: optimization::Optimization::default(),
            loader_versions: loader_version::LoaderVersions::new(cx),
            pack_update_window: None,
            sync_prompt: false,
            sync_report: None,
            launch_inputs,
            play_time: 0,
            time_task: None,
            java_window: None,
            java_subscription: None,
            #[cfg(test)]
            resumed_launches: 0,
            busy: false,
            message: None,
            task: None,
            launching: false,
            killing: false,
            kill_task: None,
            crash: Default::default(),
            crash_leaving: Default::default(),
            review: Vec::new(),
            review_leaving: Default::default(),
            review_fingerprint: None,
            review_task: None,
            conflicts: Default::default(),
            last_good: Default::default(),
        };
        this.reload(name, cx);
        this.check_litematica(cx);
        this.refresh_play_time(cx);
        this
    }
    /// The folder of the section on screen, if it is a list of files.
    fn watched_folder(&self, cx: &gpui::App) -> Option<crate::folder_watch::Locate> {
        match self.section {
            Section::Mods => Some(self.mods.read(cx).watched_folder()),
            // The notice of a crash follows the mods too.
            Section::Console if self.crash.is_told() => Some(self.mods.read(cx).watched_folder()),
            Section::Resources => Some(self.resources.as_ref()?.read(cx).watched_folder()),
            Section::Shaders => Some(self.shaders.as_ref()?.read(cx).watched_folder()),
            Section::Worlds => Some(self.worlds.as_ref()?.read(cx).watched_folder()),
            Section::Schematics => Some(self.schematics.as_ref()?.read(cx).watched_folder()),
            Section::Screenshots => Some(self.screenshots.as_ref()?.read(cx).watched_folder()),
            _ => None,
        }
    }
    fn folder_changed(&mut self, cx: &mut Context<Self>) -> bool {
        match self.section {
            Section::Mods => {
                let done = self.mods.update(cx, |pane, cx| pane.folder_changed(cx));
                if done {
                    self.schedule_review(cx);
                    self.check_litematica(cx);
                }
                done
            }
            Section::Console => {
                if self.crash.is_told() {
                    self.schedule_review(cx);
                }
                true
            }
            Section::Resources => Self::pane_changed(&self.resources, cx),
            Section::Shaders => Self::pane_changed(&self.shaders, cx),
            Section::Worlds => self
                .worlds
                .as_ref()
                .is_none_or(|pane| pane.update(cx, |pane, cx| pane.folder_changed(cx))),
            Section::Schematics => self
                .schematics
                .as_ref()
                .is_none_or(|pane| pane.update(cx, |pane, cx| pane.folder_changed(cx))),
            Section::Screenshots => self
                .screenshots
                .as_ref()
                .is_none_or(|pane| pane.update(cx, |pane, cx| pane.folder_changed(cx))),
            _ => true,
        }
    }
    fn pane_changed(pane: &Option<Entity<ModManager>>, cx: &mut Context<Self>) -> bool {
        pane.as_ref()
            .is_none_or(|pane| pane.update(cx, |pane, cx| pane.folder_changed(cx)))
    }
    /// Off the UI thread; only JARs named like Litematica are opened, so this
    /// stays cheap enough to repeat on every tab change (mods may have changed).
    fn check_litematica(&mut self, cx: &mut Context<Self>) {
        if self.litematica_task.is_some() {
            return;
        }
        let store =
            noxmera_core::schematics::SchematicStore::new(self.store.clone(), self.name.clone());
        let check = cx
            .background_executor()
            .spawn(async move { store.litematica_installed().unwrap_or(false) });
        self.litematica_task = Some(cx.spawn(async move |this, cx| {
            let installed = check.await;
            let _ = this.update(cx, |this, cx| {
                this.litematica_task = None;
                if this.litematica != installed {
                    this.litematica = installed;
                    cx.notify();
                }
            });
        }));
    }
    pub(crate) fn instance_name(&self) -> &str {
        &self.name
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
                    Ok(result) => apply(this, result, cx),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn reload(&mut self, name: String, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.job(
            move || store.load(&name).map_err(|error| error.to_string()),
            |this, document, cx| {
                this.set_document(document, cx);
                if this.section == Section::Mods && !this.mods_available() {
                    this.show_console(false, cx);
                }
            },
            cx,
        );
    }

    /// A Global update may change the loader version under an open editor. Take the
    /// new file without touching the draft, unless the settings it edits changed too.
    fn adopt_document(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let name = self.name.clone();
        let read = cx
            .background_executor()
            .spawn(async move { store.load(&name).ok() });
        cx.spawn(async move |this, cx| {
            let Some(document) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                let Some(editor) = &mut this.editor else {
                    return;
                };
                let old = InstanceSettings::from(&editor.document.instance);
                let mut new = InstanceSettings::from(&document.instance);
                let version =
                    std::mem::replace(&mut new.loader_version, old.loader_version.clone());
                if editor.document.revision() == document.revision() || old != new {
                    return;
                }
                // A version being chosen in the form stays; otherwise show the new one.
                if editor.draft.loader_version == old.loader_version {
                    editor.draft.loader_version = version;
                }
                editor.document = document;
                this.show_loader_version(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let name = editor.document.instance.name.clone();
        let revision = editor.document.revision().to_vec();
        let loader_version = editor.document.instance.loader_version.clone();
        let of_java = |instance: &noxmera_core::Instance| {
            let settings = &instance.launch_settings;
            (
                (instance.java_distro.clone(), instance.java_bin.clone()),
                (instance.min_memory, instance.max_memory),
                settings.java_arguments.clone(),
            )
        };
        let java = of_java(&editor.document.instance);
        let settings = match self.collected_settings(cx) {
            Ok(settings) => settings,
            Err(error) => {
                self.message = Some(crate::i18n::message(cx, &error));
                cx.notify();
                return;
            }
        };
        let store = self.store.clone();
        self.job(
            move || {
                store
                    .save_settings(&name, &settings, Some(&revision))
                    .map_err(|error| error.to_string())
            },
            move |this, document, cx| {
                // The Global tab lists the loader among its changes: reload it next time.
                if document.instance.loader_version != loader_version
                    && let Some(panel) = &this.global
                {
                    panel.update(cx, |panel, _| panel.invalidate_catalog());
                }
                this.crash_settings_saved(of_java(&document.instance) != java, cx);
                this.set_document(document, cx);
                this.message = Some("Configuración guardada".into());
            },
            cx,
        );
    }

    fn set_document(&mut self, document: InstanceDocument, cx: &mut Context<Self>) {
        let draft = InstanceSettings::from(&document.instance);
        self.launch_inputs[4].update(cx, |input, _| {
            input.enable_value_observer(draft.java_bin.is_some())
        });
        let defaults = cx.global::<crate::settings::Preferences>().0.clone();
        let effective = defaults.resolve_launch(&draft.launch_settings);
        for (input, value) in self.memory_inputs.iter().zip([
            draft.min_memory.unwrap_or(defaults.java.minimum_memory),
            draft.max_memory.unwrap_or(defaults.java.maximum_memory),
        ]) {
            input.update(cx, |input, cx| input.set_value(&value.to_string(), cx));
        }
        let window = effective.window();
        let join = match &draft.launch_settings.auto_join {
            Some(
                noxmera_core::instance_options::AutoJoin::Server(value)
                | noxmera_core::instance_options::AutoJoin::World(value),
            ) => value.clone(),
            None => String::new(),
        };
        for (input, value) in self.launch_inputs.iter().zip([
            window.width.to_string(),
            window.height.to_string(),
            join,
            effective.java_arguments.clone(),
            draft.java_bin.clone().unwrap_or_default(),
        ]) {
            input.update(cx, |input, cx| input.set_value(&value, cx));
        }
        let inherited_memory = [defaults.java.minimum_memory, defaults.java.maximum_memory];
        self.editor = Some(SettingsDraft {
            document,
            draft,
            inherited_memory,
        });
        self.show_loader_version(cx);
        self.load_loader_versions(cx);
    }

    fn refresh_defaults(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let defaults = &cx.global::<crate::settings::Preferences>().0;
        let memory = [defaults.java.minimum_memory, defaults.java.maximum_memory];
        let effective = defaults.resolve_launch(&editor.draft.launch_settings);
        let args_inherit = !editor.draft.launch_settings.override_java_arguments
            && editor.draft.launch_settings.java_arguments.is_empty();
        let window_inherit = editor.draft.launch_settings.game_window.is_none();
        for (index, custom) in [editor.draft.min_memory, editor.draft.max_memory]
            .into_iter()
            .enumerate()
        {
            if custom.is_none()
                && self.memory_inputs[index].read(cx).value()
                    == editor.inherited_memory[index].to_string()
            {
                self.memory_inputs[index].update(cx, |input, cx| {
                    input.set_value(&memory[index].to_string(), cx)
                });
            }
        }
        editor.inherited_memory = memory;
        if window_inherit {
            let window = effective.window();
            for (input, value) in self.launch_inputs[..2]
                .iter()
                .zip([window.width, window.height])
            {
                input.update(cx, |input, cx| input.set_value(&value.to_string(), cx));
            }
        }
        if args_inherit {
            self.launch_inputs[3].update(cx, |input, cx| {
                input.set_value(&effective.java_arguments, cx)
            });
        }
        cx.notify();
    }

    fn mods_available(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            noxmera_core::mod_catalog::Compatibility::from_instance(&editor.document.instance)
                .can_install()
        })
    }

    fn collected_settings(&self, cx: &gpui::App) -> Result<InstanceSettings, String> {
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.draft.java_bin.is_some())
            && self.launch_inputs[4].read(cx).was_truncated()
        {
            return Err(crate::i18n::localized_format!(
                cx,
                "Invalid Java executable path (maximum 4096 bytes).",
                "Ruta Java inválida (máximo 4096 bytes)."
            ));
        }
        let editor = self.editor.as_ref().ok_or("Cargando instancia…")?;
        let read = |index: usize| {
            self.memory_inputs[index]
                .read(cx)
                .value()
                .trim()
                .parse::<u64>()
                .map(|value| {
                    // The inherited value stays as it is; a typed one goes onto the steps.
                    let inherited = editor.inherited_memory[index];
                    if value == u64::from(inherited) {
                        inherited
                    } else {
                        crate::ui::memory_slider::normalize(value)
                    }
                })
                .map_err(|_| {
                    crate::i18n::localized_format!(
                        cx,
                        "Enter memory in MiB using whole numbers.",
                        "Introduce la memoria en MiB con números enteros."
                    )
                })
        };
        let min = read(0)?;
        let max = read(1)?;
        noxmera_core::memory::arguments(Some(min), Some(max))?;
        let mut settings = editor.draft.clone();
        // Preserve automatic/default values if the user has not changed them.
        if min != settings.min_memory.unwrap_or(editor.inherited_memory[0]) {
            settings.min_memory = Some(min);
        }
        if max != settings.max_memory.unwrap_or(editor.inherited_memory[1]) {
            settings.max_memory = Some(max);
        }
        if let Some(window) = &mut settings.launch_settings.game_window {
            window.width = self.launch_inputs[0]
                .read(cx)
                .value()
                .trim()
                .parse()
                .map_err(|_| "Ancho de ventana inválido")?;
            window.height = self.launch_inputs[1]
                .read(cx)
                .value()
                .trim()
                .parse()
                .map_err(|_| "Alto de ventana inválido")?;
        }
        if let Some(join) = &mut settings.launch_settings.auto_join {
            let value = self.launch_inputs[2].read(cx).value().trim().to_owned();
            match join {
                noxmera_core::instance_options::AutoJoin::Server(target)
                | noxmera_core::instance_options::AutoJoin::World(target) => *target = value,
            }
        }
        if settings.launch_settings.override_java_arguments
            || !settings.launch_settings.java_arguments.is_empty()
        {
            settings.launch_settings.java_arguments = self.launch_inputs[3].read(cx).value();
            settings.launch_settings.override_java_arguments = true;
        }
        if settings.java_bin.is_some() {
            let path = self.launch_inputs[4].read(cx).value().trim().to_owned();
            if path.is_empty() {
                return Err("Elige un ejecutable Java o activa la selección automática".into());
            }
            settings.java_bin = Some(path);
        }
        settings.launch_settings.validate()?;
        Ok(settings)
    }

    fn adjust_memory(&mut self, minimum: bool, up: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let index = usize::from(!minimum);
        let current = self.memory_inputs[index]
            .read(cx)
            .value()
            .parse::<u32>()
            .unwrap_or(if minimum { 512 } else { 2048 });
        let value = crate::ui::memory_slider::stepped(current, up);
        self.memory_inputs[index].update(cx, |input, cx| input.set_value(&value.to_string(), cx));
    }

    fn settings_dirty(&self, cx: &gpui::App) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            self.collected_settings(cx).map_or(true, |draft| {
                draft != InstanceSettings::from(&editor.document.instance)
            })
        })
    }

    fn render_settings_footer(&self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        crate::ui::zone::zone(div(), &self.settings_footer_focus)
            .flex()
            .justify_end()
            .gap_2()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(p.border))
            .pt_3()
            .child(button(
                "reload-settings",
                crate::i18n::text(cx, "Recargar"),
                self.busy,
                |this, _, cx| this.reload(this.name.clone(), cx),
                cx,
            ))
            .child(crate::ui::button::action_button(
                "save-settings",
                crate::i18n::text(cx, "Guardar cambios"),
                self.busy || !self.settings_dirty(cx),
                !self.busy && self.settings_dirty(cx),
                |this, _, cx| this.save(cx),
                cx,
            ))
    }
}

impl gpui::Focusable for InstanceEditor {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl Render for InstanceEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let english = crate::i18n::is_english(cx);
        let launch = crate::global::launch_gate::launch_label(&self.name, cx);
        let key = (english, launch, crate::ui::typography::text_style(cx));
        if self.columns_key.as_ref() != Some(&key) {
            self.columns = EditorColumns::measure(
                _window,
                cx,
                Section::ALL
                    .into_iter()
                    .map(|section| crate::i18n::text(cx, section.label())),
                launch,
            );
            self.columns_key = Some(key);
        }
        let columns = self.columns;
        match self.section {
            Section::Mods => self
                .mods
                .update(cx, |manager, cx| manager.set_columns(columns, cx)),
            Section::Resources => {
                if let Some(view) = &self.resources {
                    view.update(cx, |manager, cx| manager.set_columns(columns, cx));
                }
            }
            Section::Shaders => {
                if let Some(view) = &self.shaders {
                    view.update(cx, |manager, cx| manager.set_columns(columns, cx));
                }
            }
            Section::Worlds => {
                if let Some(view) = &self.worlds {
                    view.update(cx, |manager, cx| manager.set_columns(columns, cx));
                }
            }
            Section::Schematics => {
                if let Some(view) = &self.schematics {
                    view.update(cx, |manager, cx| manager.set_columns(columns, cx));
                }
            }
            _ => {}
        }
        let palette = theme::palette(cx);
        let mut sidebar = div()
            .id("editor-navigation-scroll")
            .track_focus(&self.nav_focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.nav_key(event, window, cx)
            }))
            .min_h_0()
            .overflow_y_scroll()
            .with_scrollbars()
            .w(px(self.columns.navigation))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .bg(rgb(palette.panel))
            .border_r_1()
            .border_color(rgb(palette.border))
            .when(!crate::platform::OWN_TITLEBAR, |view| {
                view.child(
                    div()
                        .text_size(crate::ui::typography::sm())
                        .font_weight(gpui::FontWeight::BOLD)
                        .py_3()
                        .child(crate::i18n::text(cx, "Editor de Instancia")),
                )
            });
        for (index, section) in Section::ALL.into_iter().enumerate() {
            if section == Section::Schematics && !self.litematica && self.section != section {
                continue;
            }
            sidebar = sidebar.child(
                crate::ui::button::menu_entry(
                    ("editor-section", index),
                    crate::i18n::text(cx, section.label()),
                    section == Section::Mods && !self.mods_available(),
                    self.section == section,
                    move |this, window, cx| this.open_section(section, window, cx),
                    cx,
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.prefetch_section(section, cx);
                    }
                }))
                .when(
                    section == Section::Mods && !self.mods_available(),
                    |button| {
                        button.aria_description(crate::i18n::text(cx, "Mods require a modloader."))
                    },
                )
                .w_full()
                .flex_shrink_0()
                .py_2()
                .tab_stop(false)
                .border_color(rgb(if self.section == section {
                    palette.focus
                } else {
                    palette.panel
                }))
                .when(self.nav_ring(section, _window), |entry| {
                    entry.border_2().border_color(rgb(palette.focus))
                }),
            );
        }
        let mut content = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_3();
        content = match self.section {
            Section::Console => content
                .children(self.crash_notice(_window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(self.console.clone()),
                )
                .child(
                    self.console
                        .update(cx, |console, cx| console.render_controls(cx))
                        .flex_shrink_0(),
                ),
            Section::Mods => content
                .children(self.conflicts_notice(_window, cx))
                .child(self.mods.clone()),
            Section::Resources => content.children(self.resources.clone()),
            Section::Shaders => content.children(self.shaders.clone()),
            Section::Worlds => content.children(self.worlds.clone()),
            Section::Schematics => content.children(self.schematics.clone()),
            Section::Servers => content.children(self.servers.clone()),
            Section::Global => content.children(self.global.clone()),
            Section::Screenshots => content.children(self.screenshots.clone()),
            Section::Settings => content.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_settings_tabs(_window, cx))
                    .child(
                        // The options are one zone; Esc goes back to the tabs.
                        crate::ui::zone::back_to(
                            crate::ui::zone::scrolling(
                                crate::ui::panels::tab_panel(cx),
                                &self.settings_content_focus,
                                &self.settings_scroll,
                            ),
                            &self.settings_tabs_focus,
                        )
                        .id("editor-settings-scroll")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .with_tracked_scrollbars(&self.settings_scroll)
                        .p_4()
                        .child({
                            let page = self.render_editor(cx);
                            crate::ui::motion::page(
                                ("tab-opening", self.settings_page as usize),
                                rgb(palette.panel),
                                page,
                                cx,
                            )
                        }),
                    )
                    .child(self.render_settings_footer(cx)),
            ),
        };
        let content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .p_4()
            .when(self.footer_search(cx).is_some(), |view| view.pb_2())
            .flex()
            .flex_col()
            .gap_3()
            .child(crate::ui::motion::page(
                ("section-opening", self.section as usize),
                rgb(palette.background),
                content,
                cx,
            ))
            .when(self.footer_search(cx).is_some(), |view| {
                view.when_some(self.message.as_ref(), |view, message| {
                    view.child(crate::ui::motion::notice(
                        message,
                        div()
                            .id("editor-list-status")
                            .flex_shrink_0()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(palette.muted))
                            .truncate()
                            .child(crate::i18n::text(cx, message)),
                        cx,
                    ))
                })
            });
        div()
            .track_focus(&self.focus)
            .when(self.footer_search(cx).is_some(), |view| {
                view.key_context("EditorList")
                    .on_action(cx.listener(Self::focus_footer_search))
                    .on_action(cx.listener(Self::select_list_all))
                    .on_action(cx.listener(Self::delete_list_selection))
                    .on_action(cx.listener(
                        |this, _: &crate::ui::list_search::CopySelection, window, cx| {
                            this.list_action(crate::ui::list_menu::ListAction::Copy, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |this, _: &crate::ui::list_search::PasteFiles, window, cx| {
                            this.list_action(crate::ui::list_menu::ListAction::Paste, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |this, _: &crate::ui::list_search::RenameSelection, window, cx| {
                            this.list_action(crate::ui::list_menu::ListAction::Rename, window, cx)
                        },
                    ))
            })
            .tab_group()
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.text))
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(sidebar)
                    .child(content),
            )
            .child(self.render_game_footer(cx))
            .children(crate::ui::list_menu::closing(cx))
            .map(|body| {
                crate::platform::window_frame(
                    crate::i18n::text(cx, self.section.label()),
                    Some((
                        format!("Editor: {}", self.name).into(),
                        self.columns.navigation,
                    )),
                    body,
                    _window,
                    cx,
                )
            })
    }
}
