//! Windows and pages opened from the main window: catalog, settings, Sync, import, editor,
//! creation, account, skins and Global.
use super::*;

/// Something to do in an editor window once it exists.
pub(super) type EditorAction =
    Box<dyn FnOnce(&mut InstanceEditor, &mut Window, &mut Context<InstanceEditor>)>;

impl Launcher {
    pub(super) fn open_skins(&mut self, cx: &mut Context<Self>) {
        if matches!(self.screen, Screen::Skins(_)) {
            return;
        }
        let skins = if let Some(skins) = &self.skins {
            skins.clone()
        } else {
            let paths = self.store.paths();
            let store = noxmera_core::skins::SkinStore::new(paths);
            let account = noxmera_core::accounts::AccountStore::new(paths.clone());
            let runtime = self.runtime.clone();
            let accounts = self.accounts.clone();
            let skins =
                cx.new(|cx| crate::skins::Skins::new(store, account, accounts, runtime, cx));
            self.skins = Some(skins.clone());
            skins
        };
        self.screen = Screen::Skins(skins);
        self.message = None;
        cx.notify();
    }
    pub(super) fn open_global(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Global;
        self.global.update(cx, |panel, cx| panel.visible(true, cx));
        self.message = None;
        cx.notify();
    }
    pub(super) fn open_catalog(
        &mut self,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let catalog = if let Some(catalog) = &self.catalog {
            catalog.update(cx, |catalog, cx| catalog.resume_catalog(provider, cx));
            catalog.clone()
        } else {
            let runtime = self.runtime.clone();
            let store = self.store.clone();
            let game = self.game.clone();
            let catalog =
                cx.new(|cx| Catalog::new_catalog(store, game, runtime, provider, window, cx));
            self.retain_catalog(catalog.clone(), cx);
            catalog
        };
        self.screen = Screen::Catalog(catalog);
        self.message = None;
        cx.notify();
    }

    pub(super) fn retain_catalog(
        &mut self,
        catalog: gpui::Entity<Catalog>,
        cx: &mut Context<Self>,
    ) {
        self.catalog_subscription = Some(cx.subscribe(
            &catalog,
            |this, _, event: &crate::mod_browser::BrowserEvent, cx| {
                if let crate::mod_browser::BrowserEvent::Installed(..) = event {
                    this.reload_library(cx);
                }
            },
        ));
        self.catalog = Some(catalog);
    }
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_page(None, cx);
    }
    pub(super) fn open_settings_page(
        &mut self,
        page: Option<crate::settings::Page>,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.settings
            && handle
                .update(cx, |settings, window, cx| {
                    if let Some(page) = page {
                        settings.show_page(page, window, cx);
                    }
                    window.activate_window();
                })
                .is_ok()
        {
            return;
        }
        let root = self.store.paths().root().to_owned();
        let active_folders = self.store.paths().folders().clone();
        let title = crate::i18n::text(cx, "Ajustes");
        let runtime = self.runtime.clone();
        let game = self.game.clone();
        let bounds = gpui::Bounds::centered(None, gpui::size(px(900.), px(700.)), cx);
        let accounts = self.accounts.clone();
        crate::window_state::open_in(
            "settings",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(640.), px(440.))),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    title: Some(title),
                    ..Default::default()
                }),
                app_id: Some("com.noxmera.native".into()),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let view = cx.new(|cx| {
                    let mut settings =
                        crate::settings::Settings::new(root, active_folders, runtime, game, cx);
                    settings.use_accounts(accounts, cx);
                    if let Some(page) = page {
                        settings.show_page(page, window, cx);
                    }
                    settings
                });
                gpui::Focusable::focus_handle(view.read(cx), cx).focus(window, cx);
                view
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.settings = Some(handle),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }
    pub(super) fn open_sync(&mut self, cx: &mut Context<Self>) {
        if matches!(self.screen, Screen::Sync(_)) {
            return;
        }
        let paths = self.store.paths().clone();
        let game = self.game.clone();
        let panel = self
            .sync
            .get_or_insert_with(|| cx.new(|cx| crate::sync::SyncPanel::new(paths, game, cx)));
        self.screen = Screen::Sync(panel.clone());
        self.message = None;
        cx.notify();
    }

    pub(super) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importer.is_none() {
            let store = self.store.clone();
            let runtime = self.runtime.clone();
            let panel = cx.new(|cx| {
                crate::instance_import::ImportPanel::new(store, cx).with_runtime(runtime)
            });
            self.import_subscription = Some(cx.subscribe(
                &panel,
                |this, _, _: &crate::instance_import::Imported, cx| this.reload_library(cx),
            ));
            self.modpack_file_subscription = Some(cx.subscribe_in(
                &panel,
                window,
                |this, _, event: &crate::instance_import::ModpackFile, window, cx| {
                    this.install_modpack_file(event.0.clone(), event.1, window, cx)
                },
            ));
            self.importer = Some(panel);
        } else if let Some(panel) = &self.importer {
            panel.update(cx, |panel, cx| panel.recheck_imported(cx));
        }
        self.screen = Screen::Import(self.importer.as_ref().unwrap().clone());
        self.message = None;
        cx.notify();
    }
    pub(crate) fn open_editor(
        &mut self,
        name: String,
        console: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if self.opening_editors.contains_key(&name) {
            self.with_editor(&name, cx, move |editor, _, cx| {
                editor.show_console(console.unwrap_or(false), cx)
            });
            return;
        }
        if let Some(handle) = self.editors.get(&name)
            && handle
                .update(cx, |editor, window, cx| {
                    editor.show_console(console.unwrap_or(false), cx);
                    window.activate_window();
                })
                .is_ok()
        {
            return;
        }
        self.editors.retain(|_, handle| handle.read(cx).is_ok());
        self.editors.remove(&name);
        self.opening_editors.insert(name.clone(), Vec::new());
        let store = self.store.clone();
        let game = self.game.clone();
        let runtime = self.runtime.clone();
        let title =
            crate::i18n::localized_format!(cx, "Editor: {name}", "Editor: {name}", name = name);
        let bounds = gpui::Bounds::centered(None, gpui::size(px(1100.0), px(740.0)), cx);
        let editor_name = name.clone();
        let accounts = self.accounts.clone();
        crate::window_state::open_in(
            "editor",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(720.0), px(440.0))),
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
                let view = cx.new(|cx| {
                    let mut editor =
                        InstanceEditor::new(editor_name, store, game, runtime, accounts, cx);
                    editor.show_console(console.unwrap_or(false), cx);
                    editor
                });
                let focus = gpui::Focusable::focus_handle(view.read(cx), cx);
                focus.focus(window, cx);
                view
            },
            move |this, result, cx| {
                let waiting = this.opening_editors.remove(&name).unwrap_or_default();
                match result {
                    Ok(handle) => {
                        this.editors.insert(name, handle);
                        for action in waiting {
                            let _ = handle.update(cx, action);
                        }
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }
    /// Runs `action` in an instance's editor: now if it is open, or as soon as it
    /// exists if `open_editor` just asked for it. Nothing without an editor.
    pub(super) fn with_editor(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut InstanceEditor, &mut Window, &mut Context<InstanceEditor>) + 'static,
    ) {
        if let Some(waiting) = self.opening_editors.get_mut(name) {
            waiting.push(Box::new(action));
        } else if let Some(handle) = self.editors.get(name) {
            let _ = handle.update(cx, action);
        }
    }
    /// Whether an instance's editor is open or about to be.
    pub(super) fn has_editor(&self, name: &str, cx: &Context<Self>) -> bool {
        self.opening_editors.contains_key(name)
            || self
                .editors
                .get(name)
                .is_some_and(|handle| handle.read(cx).is_ok())
    }

    pub(super) fn open_creation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creation.is_some() {
            return;
        }
        let store = self.store.clone();
        let runtime = self.runtime.clone();
        let view = cx.new(|cx| CreateInstance::new(store, runtime, cx));
        self.creation_subscription =
            Some(cx.subscribe(&view, |this, _, event: &CreationEvent, cx| {
                this.creation = None;
                this.restore_focus = true;
                match event {
                    CreationEvent::Created(name) => {
                        this.refresh(cx);
                        this.message = Some(crate::i18n::localized_format!(
                            cx,
                            "Instance {name} created",
                            "Instancia {name} creada",
                            name = name
                        ));
                    }
                    CreationEvent::Cancelled => cx.notify(),
                }
            }));
        let name_focus = view.read(cx).name_focus(cx);
        name_focus.focus(window, cx);
        self.creation = Some(view);
        self.menu = None;
        self.message = None;
        cx.notify();
    }
    /// Accounts settings; signs in right away when there is no account.
    pub(super) fn open_account(&mut self, cx: &mut Context<Self>) {
        self.open_settings_page(Some(crate::settings::Page::Accounts), cx);
        if self.accounts.read(cx).name().is_none() {
            self.accounts.update(cx, |accounts, cx| accounts.login(cx));
        }
        self.message = None;
        cx.notify();
    }
}
