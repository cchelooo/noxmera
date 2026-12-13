//! Mod actions share the existing mutation paths and retain no extra metadata/images.
use super::*;
use crate::ui::list_menu::{Available, Entry, ListAction, ListMenu};
use gpui::{Deferred, Pixels, Point};

#[cfg(test)]
mod tests;

pub(super) struct ModMenu {
    pub(super) list: ListMenu,
    homepage: Option<String>,
}

fn homepage(value: Option<&str>) -> Option<String> {
    let value = value?;
    if value.len() > 2048 || value.chars().any(char::is_control) {
        return None;
    }
    let url = gpui::http_client::Url::parse(value.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

impl ModManager {
    pub(super) fn open_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.status_warning.is_some() {
            return;
        }
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let homepage = homepage(row.entry.homepage.as_deref());
        if !self.selected.contains(&row.entry.file_name) {
            self.select(index, gpui::Modifiers::default(), cx);
        }
        self.menu_homepage = homepage.clone();
        self.menu = Some(ModMenu {
            list: ListMenu::on_list(position, &self.scroll),
            homepage,
        });
        self.menu_focus.focus(window, cx);
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn export_list(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let store = self.store.clone();
        self.job(
            move || store.folder(false),
            |this, folder, cx| {
                let chooser = cx.prompt_for_new_path(&folder, Some("mods.txt"));
                this.busy = true;
                this.task = Some(cx.spawn(async move |this, cx| {
                    let result = chooser.await;
                    let _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok(Ok(Some(target))) => {
                                let store = this.store.clone();
                                this.job(
                                    move || store.export_list(&target),
                                    |this, count, cx| {
                                        this.message = Some(crate::i18n::localized_format!(
                                            cx,
                                            "Exported {count} mods.",
                                            "Se exportaron {count} mods.",
                                            count = count
                                        ));
                                    },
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

    /// Shared actions first (`ui::list_menu`), then enable/disable and export;
    /// mods add their page and the list export.
    pub(crate) fn list_available(&self) -> Available {
        let files = self.can_change_files();
        let some = !self.selected.is_empty();
        Available {
            open: false,
            open_folder: !self.busy,
            // Renaming mods and packs can break an instance; not offered.
            rename: false,
            copy: !self.busy && some,
            paste: files,
            delete: files && some,
        }
    }
    /// The side panel's actions, in its order (as Prism does), plus Copy/Paste.
    fn list_entries(&self) -> Vec<Entry> {
        let files = self.can_change_files();
        let some = !self.selected.is_empty();
        let kind = self.store.kind();
        let mods = kind == ContentKind::Mod;
        let mut entries = Vec::new();
        if kind != ContentKind::DataPack {
            entries.push(Entry::item(
                "list-menu-download",
                ListAction::Extra(5),
                "Descargar",
                !self.busy,
            ));
        }
        entries.extend([
            Entry::item("list-menu-add", ListAction::Extra(6), "Añadir", files),
            Entry::delete(files && some),
            Entry::item(
                "list-menu-enable",
                ListAction::Extra(0),
                "Activar",
                files && self.selected.iter().any(|f| !is_enabled(f)),
            ),
            Entry::item(
                "list-menu-disable",
                ListAction::Extra(1),
                "Desactivar",
                files && self.selected.iter().any(|f| is_enabled(f)),
            ),
            Entry::item(
                "list-menu-export",
                ListAction::Extra(2),
                "Exportar",
                !self.busy && self.selected.len() == 1,
            ),
            Entry::Separator,
            Entry::copy(!self.busy && some),
            Entry::paste(files),
            Entry::Separator,
        ]);
        if mods {
            let homepage = self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.homepage.is_some());
            entries.push(Entry::item(
                "list-menu-homepage",
                ListAction::Extra(3),
                "View homepage",
                !self.busy && homepage,
            ));
            entries.push(Entry::item(
                "list-menu-export-list",
                ListAction::Extra(4),
                "Export list",
                !self.busy,
            ));
            entries.push(Entry::Separator);
        }
        entries.push(Entry::open_folder(!self.busy));
        if mods {
            entries.push(Entry::item(
                "list-menu-configs",
                ListAction::Extra(7),
                "Configs",
                !self.busy,
            ));
        }
        entries
    }
    pub(crate) fn run_list_action(
        &mut self,
        action: ListAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.list_available().allows(action) {
            return;
        }
        match action {
            ListAction::OpenFolder => self.open_folder(false, cx),
            ListAction::Copy => self.copy_files(cx),
            ListAction::Paste => self.paste_files(cx),
            ListAction::Delete => self.delete(window, cx),
            ListAction::Extra(0) => self.toggle(true, cx),
            ListAction::Extra(1) => self.toggle(false, cx),
            ListAction::Extra(2) => self.export(cx),
            ListAction::Extra(3) => {
                if let Some(url) = self.menu_homepage.take() {
                    cx.open_url(&url);
                }
            }
            ListAction::Extra(4) => self.export_list(cx),
            ListAction::Extra(5) => self.open_download(window, cx),
            ListAction::Extra(6) => self.add(cx),
            ListAction::Extra(7) => self.open_folder(true, cx),
            _ => {}
        }
    }
    /// The selected files on the system clipboard, to paste in another
    /// instance or in Explorer.
    fn copy_files(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = self.selected.iter().cloned().collect();
        let store = self.store.clone();
        self.job(
            move || {
                let folder = store.folder(false)?;
                Ok(names
                    .iter()
                    .map(|name| folder.join(name))
                    .collect::<Vec<_>>())
            },
            |this, paths, cx| {
                let count = paths.len();
                match crate::file_clipboard::write_paths(paths, cx) {
                    Ok(()) => {
                        this.message = Some(crate::i18n::localized_format!(
                            cx,
                            "Copied: {count}",
                            "Copiado: {count}",
                            count = count
                        ))
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
            },
            cx,
        );
    }
    fn paste_files(&mut self, cx: &mut Context<Self>) {
        let paths = crate::file_clipboard::read_paths(cx);
        self.add_external(paths, cx);
    }
    /// Files pasted or dropped from Explorer are added like "Add" (same
    /// checks, same warning with Minecraft open).
    pub(super) fn add_external(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let kind = self.store.kind();
        // A ZIP may hold mods too. The rest goes along to be named as left out.
        let useful = paths.iter().any(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    kind.accepts(name) || name.to_ascii_lowercase().ends_with(".zip")
                })
        });
        if !useful {
            self.message = Some("No hay archivos que se puedan añadir aquí".into());
            cx.notify();
            return;
        }
        self.request_change(status::LiveChange::Add(paths), cx);
    }

    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let menu = self.menu.as_ref()?;
        crate::ui::list_menu::render(
            menu.list.clone(),
            &self.menu_focus,
            self.list_entries(),
            crate::i18n::text(cx, "Mod actions"),
            |this: &mut Self, action, window, cx| {
                this.close_menu(window, cx);
                this.run_list_action(action, window, cx)
            },
            |this: &mut Self, window, cx| this.close_menu(window, cx),
            cx,
        )
    }
}
