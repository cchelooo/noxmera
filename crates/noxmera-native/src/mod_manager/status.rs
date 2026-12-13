//! Enable/disable is a rename: keep the existing rows, images and scroll alive.
//! With Minecraft open, file changes are allowed as in Prism: mods ask first
//! (they load at the next start), packs, shaders and data packs reload in game.
use super::*;
use noxmera_core::search::Query;
use std::collections::HashMap;

/// A file change waiting for the "Minecraft is running" confirmation.
pub(super) enum LiveChange {
    Status { names: Vec<String>, enabled: bool },
    Add(Vec<std::path::PathBuf>),
    Remove(Vec<String>),
}
pub(super) struct StatusWarning {
    pub(super) change: LiveChange,
    pub(super) hide: bool,
}
struct Rename {
    from: String,
    to: String,
    visible: bool,
}

impl ModManager {
    pub(super) fn set_enabled_files(
        &mut self,
        names: Vec<String>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.request_change(LiveChange::Status { names, enabled }, cx);
    }

    /// Runs `change`, first asking when Minecraft is open and the change
    /// touches mods. Preparation or another operation still blocks it.
    pub(super) fn request_change(&mut self, change: LiveChange, cx: &mut Context<Self>) {
        if !self.can_change_files() {
            return;
        }
        let running = self.game_running();
        if running && self.warns_live_changes(cx) {
            self.status_warning = Some(StatusWarning {
                change,
                hide: false,
            });
            cx.notify();
            return;
        }
        self.run_change(change, running, false, cx);
    }

    fn run_change(
        &mut self,
        change: LiveChange,
        allow_running: bool,
        hide_warning: bool,
        cx: &mut Context<Self>,
    ) {
        match change {
            LiveChange::Status { names, enabled } => {
                self.apply_enabled_files(names, enabled, allow_running, hide_warning, cx)
            }
            LiveChange::Add(paths) => {
                self.skipped = None;
                self.mutate(
                    move |store| store.add(&paths),
                    |this, added, cx| this.apply_added(added, cx),
                    allow_running,
                    hide_warning,
                    cx,
                )
            }
            LiveChange::Remove(names) => self.mutate(
                move |store| store.remove(&names),
                |_, (), _| {},
                allow_running,
                hide_warning,
                cx,
            ),
        }
    }

    pub(super) fn game_running(&self) -> bool {
        matches!(
            self.game.state(&self.name),
            Some(noxmera_core::game::GameState::Running { .. })
        )
    }

    /// Only mods need the warning: packs, shaders and data packs reload in game.
    pub(super) fn warns_live_changes(&self, cx: &gpui::App) -> bool {
        self.store.kind() == ContentKind::Mod
            && cx
                .try_global::<crate::settings::Preferences>()
                .is_none_or(|prefs| prefs.0.warn_live_file_changes)
    }

    /// Idle or running; never while the instance is being prepared or another
    /// file operation runs.
    pub(super) fn can_change_files(&self) -> bool {
        !self.busy
            && self.status_warning.is_none()
            && matches!(
                self.game.state(&self.name),
                None | Some(noxmera_core::game::GameState::Running { .. })
            )
    }

    pub(super) fn confirm_status_warning(&mut self, cx: &mut Context<Self>) {
        let Some(warning) = self.status_warning.take() else {
            return;
        };
        if self.can_change_files() {
            self.run_change(warning.change, true, warning.hide, cx);
        }
        cx.notify();
    }

    pub(super) fn render_status_warning(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let warning = self.status_warning.as_ref()?;
        let p = theme::palette(cx);
        let removal = match &warning.change {
            LiveChange::Remove(names) => Some(crate::i18n::localized_format!(
                cx,
                "{} file(s) will be moved to the Recycle Bin.",
                "Se moverán {} archivo(s) a la papelera de reciclaje.",
                names.len()
            )),
            _ => None,
        };
        let confirm = if removal.is_some() {
            crate::i18n::text(cx, "Eliminar")
        } else {
            crate::i18n::localized_format!(cx, "Continue", "Continuar").into()
        };
        Some(crate::ui::panels::modal_blocker(|_, _, _| {}, cx)
            .bg(crate::ui::panels::modal_scrim()).flex().items_center().justify_center().p_4()
            .child(div().max_w(px(500.)).w_full().p_4().bg(rgb(p.panel)).border_1().border_color(rgb(p.border))
                .flex().flex_col().gap_3()
                .child(crate::i18n::localized_format!(cx, "Minecraft is running", "Minecraft está abierto"))
                .children(removal)
                .child(crate::i18n::localized_format!(cx,
                    "Changing files while Minecraft is running may cause errors or crashes. Mods already loaded stay active until you restart the game. Continue?",
                    "Cambiar archivos con Minecraft abierto puede causar errores o cierres inesperados. Los mods ya cargados siguen activos hasta reiniciar el juego. ¿Continuar?"))
                .child(crate::ui::button::checkbox("status-warning-hide", crate::i18n::localized_format!(cx, "Don't show again", "No volver a mostrar"), warning.hide, false,
                    |this: &mut Self, _, cx| { if let Some(warning) = &mut this.status_warning { warning.hide = !warning.hide; } cx.notify(); }, cx).debug_selector(|| "status-warning-hide".into()))
                .child(div().flex().justify_end().gap_2()
                    .child(button("status-warning-cancel", crate::i18n::text(cx, "Cancelar"), false, |this: &mut Self, _, cx| { this.status_warning = None; cx.notify(); }, cx).debug_selector(|| "status-warning-cancel".into()))
                    .child(button("status-warning-confirm", confirm, false, |this: &mut Self, _, cx| this.confirm_status_warning(cx), cx).debug_selector(|| "status-warning-confirm".into())))))
    }

    /// Persists "Don't show again" from the background job of the change.
    pub(super) fn hide_live_warning(
        root: &std::path::Path,
        hide: bool,
    ) -> Option<Result<(), String>> {
        hide.then(|| {
            let mut settings = noxmera_core::launcher_settings::LauncherSettings::load(root)?;
            settings.warn_live_file_changes = false;
            settings.save(root)
        })
    }
    /// Applies the persisted choice to the running app, or reports its error.
    pub(super) fn apply_hidden_warning(
        &mut self,
        preference: Option<Result<(), String>>,
        cx: &mut Context<Self>,
    ) {
        match preference {
            Some(Ok(())) => {
                if let Some(prefs) = cx.try_global::<crate::settings::Preferences>() {
                    let mut prefs = prefs.clone();
                    prefs.0.warn_live_file_changes = false;
                    cx.set_global(prefs);
                }
            }
            Some(Err(error)) => self.message = Some(crate::i18n::message(cx, &error)),
            None => {}
        }
    }

    fn apply_enabled_files(
        &mut self,
        names: Vec<String>,
        enabled: bool,
        allow_running: bool,
        hide_warning: bool,
        cx: &mut Context<Self>,
    ) {
        let names: BTreeSet<_> = names
            .into_iter()
            .filter(|name| is_enabled(name) != enabled)
            .collect();
        if names.is_empty() {
            return;
        }
        let loaded: HashMap<_, _> = self
            .rows
            .iter()
            .filter(|row| names.contains(&row.entry.file_name))
            .map(|row| (row.entry.file_name.clone(), row.entry.clone()))
            .collect();
        let store = self.store.clone();
        let game = self.game.clone();
        let instance = self.name.clone();
        let root = self.instances.paths().root().to_owned();
        let query = Query::new(&self.search.query);
        self.job(
            move || {
                let _reservation = game.reserve_file_change(&instance, allow_running)?;
                let mut changes = Vec::with_capacity(names.len());
                for from in &names {
                    let to = if enabled {
                        from[..from.len() - 9].to_owned()
                    } else {
                        format!("{from}.disabled")
                    };
                    let visible = if query.matches(&[&to]) {
                        true
                    } else {
                        // Only an affected, unloaded row with a metadata query
                        // needs a read. Resolve it before committing any rename.
                        let entry = match loaded.get(from) {
                            Some(entry) => entry.clone(),
                            None => store
                                .list_named_page(std::slice::from_ref(from), 0)?
                                .entries
                                .into_iter()
                                .next()
                                .ok_or("El archivo ya no existe")?,
                        };
                        query.matches(&[&to, &entry.name, &entry.authors, &entry.version])
                    };
                    changes.push(Rename {
                        from: from.clone(),
                        to,
                        visible,
                    });
                }
                store.set_enabled(&names.into_iter().collect::<Vec<_>>(), enabled)?;
                let preference = Self::hide_live_warning(&root, hide_warning);
                Ok((changes, preference))
            },
            move |this, (changes, preference), cx| {
                this.apply_status(changes, enabled, cx);
                this.apply_hidden_warning(preference, cx);
            },
            cx,
        );
    }

    fn apply_status(&mut self, changes: Vec<Rename>, enabled: bool, cx: &mut Context<Self>) {
        let changes: HashMap<_, _> = changes
            .into_iter()
            .map(|change| (change.from.clone(), change))
            .collect();
        let anchor = self
            .anchor
            .and_then(|index| self.rows.get(index))
            .map(|row| {
                changes
                    .get(&row.entry.file_name)
                    .map_or_else(|| row.entry.file_name.clone(), |change| change.to.clone())
            });
        self.cancel_icons();
        for change in changes.values() {
            if let Some(cached) = self
                .icon_cache
                .remove(&change.from)
                .filter(|cached| cached.image.is_some())
            {
                self.icon_cache.insert(change.to.clone(), cached);
            }
            if self.selected.remove(&change.from) && change.visible {
                self.selected.insert(change.to.clone());
            }
            if self.detail_file.as_ref() == Some(&change.from) {
                if self.detail_icon.is_some() {
                    self.detail_file = Some(change.to.clone());
                } else {
                    self.clear_detail(cx);
                }
            }
        }
        Arc::make_mut(&mut self.search.names).retain_mut(|name| {
            if let Some(change) = changes.get(name) {
                *name = change.to.clone();
                change.visible
            } else {
                true
            }
        });
        self.rows.retain_mut(|row| {
            let Some(change) = changes.get(&row.entry.file_name) else {
                return true;
            };
            if !change.visible {
                if let Some(image) = row.image.take() {
                    images::release(image, cx);
                }
                return false;
            }
            row.entry.file_name = change.to.clone();
            row.entry.enabled = enabled;
            true
        });
        self.total = self.search.names.len();
        self.anchor =
            anchor.and_then(|name| self.rows.iter().position(|row| row.entry.file_name == name));
        self.update_detail(cx);
        // Retain decoded icons; restart only missing thumbnails so pending
        // results using the old names/indices cannot attach to another row.
        self.load_icons(self.icon_range.clone(), cx);
        if self.rows.is_empty() && self.total > 0 && !self.search.pending {
            // A filename filter may hide every loaded row while matching rows
            // remain on a later page. Read that page without rescanning names or
            // resetting the user's selection and scroll handle.
            let store = self.store.clone();
            let names = self.search.names.clone();
            self.job(
                move || store.list_named_page(&names, 0),
                |this, page, cx| {
                    this.rows.extend(
                        page.entries
                            .into_iter()
                            .map(|entry| Row { entry, image: None }),
                    );
                    this.icon_range = 0..0;
                    this.update_detail(cx);
                },
                cx,
            );
        }
    }
}
