//! Keyboard shortcuts of the main window and the Ctrl+K quick search.
use super::*;

impl Launcher {
    pub(super) fn open_spotlight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.spotlight.is_some() || self.dialog.is_some() || self.creation.is_some() {
            return;
        }
        self.menu = None;
        let instances = self
            .page
            .instances
            .iter()
            .map(|i| crate::spotlight::InstanceChoice {
                name: i.name.clone(),
                icon: i.icon.clone(),
                loader: i.loader.clone(),
            })
            .collect();
        let spotlight = cx.new(|cx| crate::spotlight::Spotlight::new(instances, window, cx));
        let subscription = cx.subscribe_in(
            &spotlight,
            window,
            |this, _, event: &crate::spotlight::SpotlightEvent, window, cx| {
                this.spotlight = None;
                this.spotlight_subscription = None;
                this.restore_focus = true;
                if let crate::spotlight::SpotlightEvent::Go(target) = event {
                    this.spotlight_go(target.clone(), window, cx);
                }
                cx.notify();
            },
        );
        self.spotlight = Some(spotlight);
        self.spotlight_subscription = Some(subscription);
        cx.notify();
    }
    /// The instance a shortcut acts on: the one under the mouse, else the most
    /// recent (first in the sidebar list).
    pub(super) fn shortcut_instance(&self) -> Option<String> {
        self.card_cursor_name()
            .or_else(|| self.hovered_instance.clone())
            .filter(|name| self.page.instances.iter().any(|i| &i.name == name))
            .or_else(|| {
                self.library_indices
                    .first()
                    .and_then(|&index| self.page.instances.get(index))
                    .map(|instance| instance.name.clone())
            })
    }
    /// Main-window shortcuts follow the sidebar's rules: nothing happens while a
    /// dialog, the search or instance creation is open, nor while busy.
    pub(super) fn shortcut(
        &mut self,
        shortcut: Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creation.is_some() || self.spotlight.is_some() || self.dialog.is_some() {
            return;
        }
        match shortcut {
            Shortcut::NewInstance if !self.busy => self.open_creation(window, cx),
            Shortcut::Settings => self.open_settings(cx),
            Shortcut::Import => self.open_import(window, cx),
            Shortcut::Reload => self.reload_library(cx),
            Shortcut::Launch if !self.busy => {
                if let Some(name) = self.shortcut_instance() {
                    self.launch(name, cx);
                }
            }
            Shortcut::Edit => {
                if let Some(name) = self.shortcut_instance() {
                    self.open_editor(name, None, cx);
                }
            }
            Shortcut::Instances => self.refresh(cx),
            Shortcut::Skins if !self.busy => self.open_skins(cx),
            Shortcut::Catalog(provider) if !self.busy => self.open_catalog(provider, window, cx),
            Shortcut::Global => self.open_global(cx),
            Shortcut::Sync => self.open_sync(cx),
            _ => {}
        }
    }
    pub(super) fn spotlight_go(
        &mut self,
        target: crate::spotlight::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::spotlight::Target;
        // Same rules as the sidebar buttons: nothing switches while busy or creating.
        if self.creation.is_some() {
            return;
        }
        match target {
            Target::Instances => self.refresh(cx),
            Target::Skins if !self.busy => self.open_skins(cx),
            Target::Global => self.open_global(cx),
            Target::Import => self.open_import(window, cx),
            Target::Sync => self.open_sync(cx),
            Target::Settings(page) => self.open_settings_page(Some(page), cx),
            Target::Instance(name) => self.open_editor(name, None, cx),
            Target::Catalog {
                provider,
                kind,
                query,
            } if !self.busy => {
                self.open_catalog(provider, window, cx);
                if let Some(catalog) = &self.catalog {
                    catalog.update(cx, |catalog, cx| catalog.spotlight_search(kind, &query, cx));
                }
            }
            _ => {}
        }
    }
}

impl Launcher {
    /// Actions of the main window: close, focus, shortcuts and dropped archives.
    pub(super) fn with_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(|_: &crate::CloseWindow, window, cx| {
            window.remove_window();
            cx.stop_propagation();
        })
        .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
        .on_action(|_: &crate::FocusPrevious, window, cx| {
            crate::ui::zone::focus_previous(window, cx)
        })
        .on_action(
            cx.listener(|this, _: &crate::OpenSpotlight, window, cx| {
                this.open_spotlight(window, cx)
            }),
        )
        .key_context("Launcher")
        // An exported instance or modpack dropped anywhere opens Import with it.
        .on_drop(
            cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                if let Some(path) = importable_archive(paths.paths()) {
                    this.open_import(window, cx);
                    if let Some(importer) = &this.importer {
                        importer.update(cx, |panel, cx| panel.import_archive(path, cx));
                    }
                }
            }),
        )
        .on_action(cx.listener(|this, _: &crate::NewInstance, w, cx| {
            this.shortcut(Shortcut::NewInstance, w, cx)
        }))
        .on_action(cx.listener(|this, _: &crate::OpenSettings, w, cx| {
            this.shortcut(Shortcut::Settings, w, cx)
        }))
        .on_action(
            cx.listener(|this, _: &crate::OpenImport, w, cx| {
                this.shortcut(Shortcut::Import, w, cx)
            }),
        )
        .on_action(cx.listener(|this, _: &crate::ReloadLibrary, w, cx| {
            this.shortcut(Shortcut::Reload, w, cx)
        }))
        .on_action(cx.listener(|this, _: &crate::LaunchInstance, w, cx| {
            this.shortcut(Shortcut::Launch, w, cx)
        }))
        .on_action(
            cx.listener(|this, _: &crate::EditInstance, w, cx| {
                this.shortcut(Shortcut::Edit, w, cx)
            }),
        )
        .on_action(cx.listener(|this, _: &crate::GoInstances, w, cx| {
            this.shortcut(Shortcut::Instances, w, cx)
        }))
        .on_action(
            cx.listener(|this, _: &crate::GoSkins, w, cx| this.shortcut(Shortcut::Skins, w, cx)),
        )
        .on_action(cx.listener(|this, _: &crate::GoModrinth, w, cx| {
            this.shortcut(Shortcut::Catalog(Provider::Modrinth), w, cx)
        }))
        .on_action(cx.listener(|this, _: &crate::GoCurseForge, w, cx| {
            this.shortcut(Shortcut::Catalog(Provider::CurseForge), w, cx)
        }))
        .on_action(
            cx.listener(|this, _: &crate::GoGlobal, w, cx| this.shortcut(Shortcut::Global, w, cx)),
        )
        .on_action(
            cx.listener(|this, _: &crate::GoImport, w, cx| this.shortcut(Shortcut::Import, w, cx)),
        )
        .on_action(
            cx.listener(|this, _: &crate::GoSync, w, cx| this.shortcut(Shortcut::Sync, w, cx)),
        )
    }
}
