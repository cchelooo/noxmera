//! Settings → Appearance: editing, naming, importing and exporting color themes.
use super::*;
use theme::{
    NamedTheme, Palette,
    custom::{self, SaveResult},
};

#[derive(Clone)]
pub(super) enum ThemeDialog {
    Name(Box<NameDialog>),
}

#[cfg(test)]
impl ThemeDialog {
    fn name(&self) -> Option<&NameDialog> {
        let Self::Name(dialog) = self;
        Some(dialog)
    }
}

#[derive(Clone)]
enum NameAction {
    Save,
    Import,
    Rename(NamedTheme),
}

#[derive(Clone)]
pub(super) struct NameDialog {
    action: NameAction,
    palette: Palette,
    input: Entity<TextInput>,
    focus: FocusHandle,
    existing: Option<NamedTheme>,
    /// Opened by Apply with Dark or Light edited: apply once saved (`true` closes).
    apply_after: Option<bool>,
    _subscription: std::rc::Rc<Subscription>,
}
impl Settings {
    pub(super) fn ensure_theme_editor(&mut self, cx: &mut Context<Self>) {
        if self.custom_editor.is_some() {
            return;
        }
        let palette = self
            .custom
            .as_ref()
            .map_or_else(|| theme::colors(self.mode), |theme| theme.palette);
        let root = self.root.clone();
        let editor = cx.new(|cx| custom_theme_editor::Editor::new(root, palette, cx));
        self._subscriptions.push(cx.subscribe(
            &editor,
            |this, _, event: &custom_theme_editor::Event, cx| match event {
                custom_theme_editor::Event::Loaded(themes) => {
                    this.custom_themes = themes.clone();
                    this.refresh_theme_select(cx);
                    cx.notify();
                }
                custom_theme_editor::Event::Save(palette) => this.name_custom_theme(*palette, cx),
                custom_theme_editor::Event::Changed(palette) => {
                    this.edit_theme_colors(*palette, cx)
                }
                custom_theme_editor::Event::Defaults => this.default_theme_colors(cx),
            },
        ));
        self.custom_editor = Some(editor);
    }
    /// Edited colors are a draft of the selected theme: Apply saves a custom theme
    /// in place; Dark and Light keep theirs and ask for a name.
    fn edit_theme_colors(&mut self, palette: Option<Palette>, cx: &mut Context<Self>) {
        let before = (
            self.custom.clone(),
            self.unsaved_palette,
            self.theme_invalid,
        );
        self.theme_invalid = palette.is_none();
        if let Some(palette) = palette {
            if let Some(custom) = &mut self.custom {
                custom.palette = palette;
                self.unsaved_palette = None;
            } else {
                self.unsaved_palette = (palette != theme::colors(self.mode)).then_some(palette);
            }
        }
        // Echoes of set_palette must not clear "Theme saved" or similar messages.
        if before
            != (
                self.custom.clone(),
                self.unsaved_palette,
                self.theme_invalid,
            )
        {
            self.changed(cx);
        }
    }
    fn default_theme_colors(&mut self, cx: &mut Context<Self>) {
        let palette = theme::colors(self.mode);
        if let Some(editor) = &self.custom_editor {
            editor.update(cx, |editor, cx| editor.set_palette(palette, cx));
        }
    }
    /// The selected custom theme and the library entry it replaces, when its
    /// colors differ from what the library holds.
    pub(super) fn library_update(&self) -> Option<(NamedTheme, Option<NamedTheme>)> {
        let custom = self.custom.as_ref()?;
        // An explicit import may have updated the library while the old
        // snapshot remains active. Saving unrelated settings keeps that import.
        if self.saved_custom.as_ref() == Some(custom) {
            return None;
        }
        let existing = self
            .custom_themes
            .iter()
            .find(|saved| saved.name.to_lowercase() == custom.name.to_lowercase());
        (existing != Some(custom)).then(|| (custom.clone(), existing.cloned()))
    }
    pub(super) fn name_theme_then_apply(
        &mut self,
        palette: Palette,
        close: bool,
        cx: &mut Context<Self>,
    ) {
        self.name_custom_theme(palette, cx);
        if let Some(ThemeDialog::Name(dialog)) = &mut self.theme_dialog {
            dialog.apply_after = Some(close);
        }
    }
    pub(super) fn sync_theme_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.custom_editor {
            let palette = self
                .custom
                .as_ref()
                .map_or_else(|| theme::colors(self.mode), |theme| theme.palette);
            editor.update(cx, |editor, cx| editor.set_palette(palette, cx));
        }
    }
    pub(super) fn refresh_theme_select(&mut self, cx: &mut Context<Self>) {
        let mut items = vec![
            OptionItem::new("dark".into(), tr(cx, "Dark", "Oscuro").to_string()),
            OptionItem::new("light".into(), tr(cx, "Light", "Claro").to_string()),
        ];
        let mut themes = self.custom_themes.clone();
        if let Some(selected) = &self.custom
            && !themes.iter().any(|theme| theme.key() == selected.key())
        {
            themes.push(selected.clone());
        }
        themes.sort_by_cached_key(|theme| theme.name.to_lowercase());
        items.extend(themes.iter().map(|theme| {
            OptionItem::new(
                theme.key(),
                format!("{} ({})", theme.name, tr(cx, "Custom", "Personalizado")),
            )
        }));
        let selected = self.custom.as_ref().map_or_else(
            || {
                if self.mode == ThemeMode::Dark {
                    "dark"
                } else {
                    "light"
                }
                .into()
            },
            NamedTheme::key,
        );
        self.theme_select
            .update(cx, |select, cx| select.set_items(items, Some(selected), cx));
    }
    fn selected_theme_to_manage(&self) -> Option<&NamedTheme> {
        let selected = self.custom.as_ref()?;
        self.custom_themes
            .iter()
            .chain(self.saved_custom.iter())
            .find(|theme| theme.name == selected.name)
    }

    pub(super) fn theme_actions(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy || self.theme_dialog.is_some();
        let ready = self
            .custom_editor
            .as_ref()
            .is_some_and(|editor| editor.read(cx).library_ready());
        let can_edit = !busy && ready && self.selected_theme_to_manage().is_some();
        div()
            .debug_selector(|| "theme-actions".into())
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(
                button(
                    "theme-import",
                    tr(cx, "Import theme", "Importar tema"),
                    busy || !ready,
                    |this: &mut Self, _, cx| this.choose_theme_to_import(cx),
                    cx,
                )
                .debug_selector(|| "theme-import".into()),
            )
            .child(
                button(
                    "theme-export",
                    tr(cx, "Export", "Exportar"),
                    busy || self.custom.is_none() || self.theme_invalid,
                    |this: &mut Self, _, cx| this.choose_theme_export_path(cx),
                    cx,
                )
                .debug_selector(|| "theme-export".into()),
            )
            .child(
                button(
                    "theme-rename",
                    tr(cx, "Rename", "Renombrar"),
                    !can_edit,
                    |this: &mut Self, _, cx| this.rename_selected_theme(cx),
                    cx,
                )
                .debug_selector(|| "theme-rename".into()),
            )
            .child(
                button(
                    "theme-delete",
                    tr(cx, "Delete", "Eliminar"),
                    !can_edit,
                    |this: &mut Self, window, cx| this.confirm_delete_theme(window, cx),
                    cx,
                )
                .debug_selector(|| "theme-delete".into()),
            )
    }

    fn choose_theme_to_import(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.theme_dialog.is_some() {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(cx, "Import theme", "Importar tema")),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = match chooser.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => cx
                        .background_executor()
                        .spawn(async move { custom::import_theme(&path) })
                        .await
                        .map(Some),
                    None => Ok(None),
                },
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not open the file picker.".into()),
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Some(theme)) => {
                        this.open_theme_name(theme.name, theme.palette, NameAction::Import, cx)
                    }
                    Ok(None) => {}
                    Err(error) => this.report_theme_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_theme_export_path(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.theme_dialog.is_some() || self.theme_invalid {
            return;
        }
        let Some(theme) = self.custom.clone() else {
            return;
        };
        let chooser = cx.prompt_for_new_path(&self.root, Some("Noxmera-theme.json"));
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = match chooser.await {
                Ok(Ok(Some(path))) => cx
                    .background_executor()
                    .spawn(async move { custom::export_theme(&path, theme) })
                    .await
                    .map(|()| true),
                Ok(Ok(None)) => Ok(false),
                _ => Err("Could not open the file picker.".into()),
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(true) => {
                        this.message = Some(tr(cx, "Theme exported.", "Tema exportado."));
                        this.error = false;
                    }
                    Ok(false) => {}
                    Err(error) => this.report_theme_error(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rename_selected_theme(&mut self, cx: &mut Context<Self>) {
        if let Some(theme) = self.selected_theme_to_manage().cloned() {
            self.open_theme_name(
                theme.name.clone(),
                theme.palette,
                NameAction::Rename(theme),
                cx,
            );
        }
    }

    /// The system confirmation, like every Delete; the theme goes to the Recycle Bin as a
    /// theme file, so it can be restored and imported again.
    fn confirm_delete_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.theme_dialog.is_some() {
            return;
        }
        let Some(original) = self.selected_theme_to_manage().cloned() else {
            return;
        };
        self.theme_select.update(cx, |select, cx| select.close(cx));
        let prompt = crate::ui::delete_prompt::confirm(window, Some(&original.name), 1, cx);
        cx.spawn_in(window, async move |this, cx| {
            if prompt.await == Ok(crate::ui::delete_prompt::DELETE) {
                let _ = this.update_in(cx, |this, window, cx| {
                    if !this.busy {
                        this.edit_theme_library(original, None, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn edit_theme_library(
        &mut self,
        original: NamedTheme,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.root.clone();
        self.busy = true;
        self.changed(cx);
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let old_name = original.name.clone();
            let new_name = name.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let edit = custom::edit(&root, &original, new_name.as_deref())?;
                    if new_name.is_none() {
                        trash_theme(&root, original);
                    }
                    Ok::<_, String>(edit)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(edit) => {
                        this.custom_themes = edit.themes;
                        if let Some(active) = edit.active {
                            this.saved_custom = active.custom.clone();
                            cx.set_global(active);
                            cx.refresh_windows();
                        }
                        if let Some(selected) = this.custom.as_mut().filter(|t| t.name == old_name)
                        {
                            if let Some(name) = &name {
                                selected.name.clone_from(name);
                            } else {
                                this.custom = this.saved_custom.clone();
                                this.unsaved_palette = None;
                                this.theme_invalid = false;
                                this.sync_theme_editor(cx);
                            }
                        }
                        this.theme_dialog = None;
                        this.refresh_theme_select(cx);
                        this.focus.focus(window, cx);
                        this.message = Some(if name.is_some() {
                            tr(cx, "Theme renamed.", "Tema renombrado.")
                        } else {
                            tr(cx, "Theme deleted.", "Tema eliminado.")
                        });
                    }
                    Err(error) => this.report_theme_error(&error, cx),
                }
                cx.notify();
            });
        }));
    }

    fn report_theme_error(&mut self, error: &str, cx: &mut Context<Self>) {
        self.message = Some(theme_error(cx, error));
        self.error = true;
    }

    fn name_custom_theme(&mut self, palette: Palette, cx: &mut Context<Self>) {
        let name = self
            .custom
            .as_ref()
            .map_or_else(String::new, |theme| theme.name.clone());
        self.open_theme_name(name, palette, NameAction::Save, cx);
    }

    fn open_theme_name(
        &mut self,
        name: String,
        palette: Palette,
        action: NameAction,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.theme_dialog.is_some() {
            return;
        }
        self.theme_select.update(cx, |select, cx| select.close(cx));
        let input = cx.new(|cx| {
            let mut input = TextInput::new(tr(cx, "Theme name", "Nombre del tema"), 512, cx);
            input.set_value(&name, cx);
            input
        });
        let subscription = cx.observe(&input, |this, _, cx| this.changed(cx));
        self.theme_dialog = Some(ThemeDialog::Name(Box::new(NameDialog {
            action,
            palette,
            input,
            focus: cx.focus_handle(),
            existing: None,
            apply_after: None,
            _subscription: subscription.into(),
        })));
        self.message = None;
        self.error = false;
        cx.notify();
    }
    pub(super) fn cancel_theme_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.theme_dialog = None;
        self.focus.focus(window, cx);
        self.changed(cx);
    }
    fn save_custom_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(dialog) = &self.theme_dialog else {
            return;
        };
        let ThemeDialog::Name(dialog) = dialog;
        let named = NamedTheme {
            name: dialog.input.read(cx).value().trim().into(),
            palette: dialog.palette,
        };
        if let Err(error) = named.validate() {
            self.message = Some(theme_error(cx, &error));
            self.error = true;
            cx.notify();
            return;
        }
        if let NameAction::Rename(original) = &dialog.action {
            self.edit_theme_library(original.clone(), Some(named.name), window, cx);
            return;
        }
        let overwrite = dialog.existing.clone();
        let apply_after = dialog.apply_after;
        let imported = matches!(dialog.action, NameAction::Import);
        let saved = named.clone();
        let root = self.root.clone();
        let work = cx
            .background_executor()
            .spawn(async move { custom::save(&root, saved, overwrite) });
        self.busy = true;
        self.message = None;
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(SaveResult::Saved(themes)) => {
                        this.custom_themes = themes;
                        this.custom = Some(named);
                        this.theme_dialog = None;
                        this.refresh_theme_select(cx);
                        this.sync_theme_editor(cx);
                        this.focus.focus(window, cx);
                        this.unsaved_palette = None;
                        this.message = Some(if imported {
                            tr(
                                cx,
                                "Theme imported. Apply to use it.",
                                "Tema importado. Pulsa Aplicar para usarlo.",
                            )
                        } else {
                            tr(
                                cx,
                                "Theme saved. Apply to use it.",
                                "Tema guardado. Pulsa Aplicar para usarlo.",
                            )
                        });
                        this.error = false;
                        if let Some(close) = apply_after {
                            this.apply(close, window, cx);
                        }
                    }
                    Ok(SaveResult::Exists(existing)) => {
                        if let Some(ThemeDialog::Name(dialog)) = &mut this.theme_dialog {
                            dialog.existing = Some(existing);
                            dialog.focus.focus(window, cx);
                        }
                        this.error = false;
                    }
                    Err(error) => {
                        this.message = Some(theme_error(cx, &error));
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn theme_name_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Deferred> {
        let dialog = self.theme_dialog.as_ref()?;
        let p = theme::palette(cx);
        let (title, confirm, focus) = match dialog {
            ThemeDialog::Name(dialog) => {
                let (title, confirm) = match &dialog.action {
                    NameAction::Save => (
                        tr(cx, "Save custom theme", "Guardar tema personalizado"),
                        tr(cx, "Save", "Guardar"),
                    ),
                    NameAction::Import => (
                        tr(cx, "Import theme", "Importar tema"),
                        tr(cx, "Import", "Importar"),
                    ),
                    NameAction::Rename(_) => (
                        tr(cx, "Rename theme", "Renombrar tema"),
                        tr(cx, "Rename", "Renombrar"),
                    ),
                };
                let confirm = if dialog.existing.is_some() {
                    tr(cx, "Overwrite", "Sobrescribir")
                } else {
                    confirm
                };
                (title, confirm, &dialog.focus)
            }
        };
        // Focus enters the dialog on its first rendered frame. Tab stays in its group.
        if !crate::ui::closing::closing() && !focus.contains_focused(window, cx) {
            if let ThemeDialog::Name(name) = dialog
                && name.existing.is_none()
            {
                name.input.focus_handle(cx).focus(window, cx);
            } else {
                focus.focus(window, cx);
            }
        }
        let mut panel = div()
            .id("custom-theme-name-dialog")
            .role(gpui::Role::Dialog)
            .aria_label(title.clone())
            .w(px(420.))
            .max_w_full()
            .max_h(gpui::relative(0.9))
            .overflow_y_scroll()
            .with_scrollbars()
            .p_5()
            .border_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.panel))
            .flex()
            .flex_col()
            .gap_4()
            .tab_group()
            .track_focus(focus)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(div().text_size(crate::ui::typography::lg()).child(title));
        match dialog {
            ThemeDialog::Name(dialog) => {
                if let Some(existing) = &dialog.existing {
                    panel = panel.child(crate::i18n::localized_format!(
                        cx,
                        "A theme named “{name}” already exists. Overwrite it?",
                        "Ya existe un tema llamado «{name}». ¿Sobrescribirlo?",
                        name = existing.name
                    ));
                } else {
                    if dialog.apply_after.is_some() {
                        panel = panel.child(div().text_color(rgb(p.muted)).child(tr(
                            cx,
                            "Your colors will be saved and applied as a new theme.",
                            "Tus colores se guardarán y aplicarán como un tema nuevo.",
                        )));
                    }
                    panel = panel
                        .child(tr(cx, "Theme name", "Nombre del tema"))
                        .child(dialog.input.clone());
                }
            }
        }
        if self.error {
            panel = panel.children(self.message.clone().map(|message| {
                crate::ui::motion::notice(
                    &message,
                    div()
                        .text_color(rgb(p.danger))
                        .child(crate::i18n::shown(cx, &message)),
                    cx,
                )
            }));
        }
        panel = panel.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    button(
                        "custom-theme-name-cancel",
                        tr(cx, "Cancel", "Cancelar"),
                        self.busy,
                        |this: &mut Self, window, cx| this.cancel_theme_name(window, cx),
                        cx,
                    )
                    .debug_selector(|| "custom-theme-name-cancel".into()),
                )
                .child(
                    button(
                        "custom-theme-name-confirm",
                        confirm,
                        self.busy,
                        |this: &mut Self, window, cx| this.save_custom_theme(window, cx),
                        cx,
                    )
                    .debug_selector(|| "custom-theme-name-confirm".into()),
                ),
        );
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
                    .p_4()
                    .child(crate::ui::motion::dialog(panel, cx))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation()),
            )
            .priority(4),
        )
    }
}
fn theme_error(cx: &gpui::App, error: &str) -> SharedString {
    let es = match error {
        "Choose a theme name of 1–64 characters." => "Elige un nombre de 1 a 64 caracteres.",
        "Use RGB colors in #RRGGBB format." => "Usa colores RGB con formato #RRGGBB.",
        "You can save up to 64 custom themes." => "Puedes guardar hasta 64 temas personalizados.",
        "Invalid custom theme library." => "La biblioteca de temas personalizados no es válida.",
        "A theme already uses that name." => "Ya hay un tema con ese nombre.",
        "Could not open the file picker." => "No se pudo abrir el selector de archivos.",
        "Could not read the theme file." => "No se pudo leer el archivo del tema.",
        "The theme file exceeds 8 KiB." => "El archivo del tema supera los 8 KiB.",
        "Invalid Noxmera theme file." => "El archivo de tema de Noxmera no es válido.",
        "Unsupported Noxmera theme file." => "El formato del tema de Noxmera no es compatible.",
        "Missing theme export folder." => "Falta la carpeta de destino del tema.",
        "A file already exists at the export path." => {
            "Ya existe un archivo con ese nombre. Elige otro para exportar."
        }
        "Could not export the theme." => "No se pudo exportar el tema.",
        _ => return crate::i18n::message(cx, error).into(),
    };
    tr(cx, error, es)
}

/// A deleted theme goes to the Recycle Bin as its own theme file, which Import reads.
/// Best effort: the theme is already gone from the library.
fn trash_theme(root: &std::path::Path, theme: NamedTheme) {
    let Ok(folder) = tempfile::Builder::new()
        .prefix(".noxmera-theme-delete-")
        .tempdir_in(root.join("themes"))
    else {
        return;
    };
    let name: String = theme
        .name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let file = folder.path().join(format!("{}.json", name.trim()));
    if custom::export_theme(&file, theme).is_ok() {
        let _ = noxmera_core::trash::move_one_to_trash(&file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn appearance_imports_exports_renames_and_deletes_the_selected_theme(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let imported = root.path().join("import.json");
        let exported = root.path().join("export.json");
        let mut theme = NamedTheme {
            name: "Night".into(),
            palette: theme::colors(ThemeMode::Dark),
        };
        theme.palette.action = 0x123456;
        custom::export_theme(&imported, theme.clone()).unwrap();
        cx.update(|cx| {
            cx.set_global(Theme::default_at(root.path()));
            cx.set_global(Preferences(LauncherSettings::default()));
            crate::ui::input::init(cx);
        });
        let view = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            Settings::new(
                root.path().into(),
                Folders::default(),
                crate::runtime::NetworkRuntime::new().unwrap(),
                Default::default(),
                cx,
            )
        });
        view.update(cx, |this, window, cx| {
            this.show_page(Page::Appearance, window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        assert_eq!(
            visual.debug_bounds("theme-delete").unwrap().right(),
            visual.debug_bounds("theme-actions").unwrap().right()
        );
        let click = |cx: &mut gpui::TestAppContext, selector| {
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
            let bounds = visual.debug_bounds(selector).unwrap();
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(640.));
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(440.));
            visual.simulate_click(bounds.center(), Default::default());
            cx.run_until_parked();
        };

        click(cx, "theme-export");
        assert!(!cx.did_prompt_for_new_path());
        click(cx, "theme-rename");
        click(cx, "theme-delete");
        assert!(
            view.read_with(cx, |this, _| this.theme_dialog.is_none())
                .unwrap()
        );

        click(cx, "theme-import");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| Some(vec![imported.clone()]));
        cx.run_until_parked();
        click(cx, "custom-theme-name-confirm");
        assert_eq!(custom::load(root.path()).unwrap(), vec![theme.clone()]);
        assert!(Theme::load(root.path()).unwrap().custom.is_none());

        click(cx, "theme-export");
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| Some(exported.clone()));
        cx.run_until_parked();
        assert_eq!(custom::import_theme(&exported).unwrap(), theme);

        view.update(cx, |this, window, cx| this.apply(false, window, cx))
            .unwrap();
        cx.run_until_parked();
        click(cx, "theme-rename");
        view.update(cx, |this, _, cx| {
            this.theme_dialog
                .as_ref()
                .and_then(ThemeDialog::name)
                .unwrap()
                .input
                .update(cx, |input, cx| input.set_value("Midnight", cx));
        })
        .unwrap();
        click(cx, "custom-theme-name-confirm");
        theme.name = "Midnight".into();
        assert_eq!(custom::load(root.path()).unwrap(), vec![theme.clone()]);
        assert_eq!(
            Theme::load(root.path()).unwrap().custom,
            Some(theme.clone())
        );

        let (cancel, delete) = cx.update(|cx| {
            (
                crate::i18n::text(cx, "Cancelar").to_string(),
                crate::i18n::text(cx, "Eliminar").to_string(),
            )
        });
        click(cx, "theme-delete");
        cx.simulate_prompt_answer(&cancel);
        cx.run_until_parked();
        assert_eq!(custom::load(root.path()).unwrap(), vec![theme]);
        click(cx, "theme-delete");
        cx.simulate_prompt_answer(&delete);
        cx.run_until_parked();
        assert!(custom::load(root.path()).unwrap().is_empty());
        assert!(Theme::load(root.path()).unwrap().custom.is_none());
        view.read_with(cx, |this, cx| {
            assert!(this.custom.is_none());
            assert_eq!(theme::palette(cx), theme::colors(ThemeMode::Dark));
        })
        .unwrap();
    }

    #[gpui::test]
    fn save_name_cancel_overwrite_and_apply_preserve_the_active_theme(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(Theme::default_at(root.path()));
            cx.set_global(Preferences(LauncherSettings::default()));
            crate::ui::input::init(cx);
        });
        let view = cx.open_window(gpui::size(px(760.), px(620.)), |_, cx| {
            Settings::new(
                root.path().into(),
                Folders::default(),
                crate::runtime::NetworkRuntime::new().unwrap(),
                Default::default(),
                cx,
            )
        });
        view.update(cx, |this, window, cx| {
            assert!(this.custom_editor.is_none());
            this.show_page(Page::Appearance, window, cx);
            assert!(this.custom_editor.is_some());
            let mut palette = theme::colors(ThemeMode::Dark);
            palette.action = 0x123456;
            this.name_custom_theme(palette, cx);
            this.theme_dialog
                .as_ref()
                .and_then(ThemeDialog::name)
                .unwrap()
                .input
                .update(cx, |input, cx| input.set_value("Night", cx));
            this.cancel_theme_name(window, cx);
            assert!(!root.path().join("themes/custom-themes.json").exists());
            this.name_custom_theme(palette, cx);
            this.theme_dialog
                .as_ref()
                .and_then(ThemeDialog::name)
                .unwrap()
                .input
                .update(cx, |input, cx| input.set_value("Night", cx));
            this.save_custom_theme(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert!(this.theme_dialog.is_none());
            assert_eq!(this.custom.as_ref().unwrap().palette.action, 0x123456);
            assert!(cx.global::<Theme>().custom.is_none());
            assert!(this.has_changes(cx));
            this.apply(false, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            Theme::load(root.path())
                .unwrap()
                .custom
                .unwrap()
                .palette
                .action,
            0x123456
        );
        let before = std::fs::read(root.path().join("themes/custom-themes.json")).unwrap();
        view.update(cx, |this, _, cx| {
            assert_eq!(theme::palette(cx).action, 0x123456);
            assert!(!this.has_changes(cx));
            let mut palette = theme::colors(ThemeMode::Dark);
            palette.action = 0xabcdef;
            this.name_custom_theme(palette, cx);
        })
        .unwrap();
        for overwrite in [false, true] {
            view.update(cx, |this, window, cx| this.save_custom_theme(window, cx))
                .unwrap();
            cx.run_until_parked();
            view.update(cx, |this, window, cx| {
                let dialog = this
                    .theme_dialog
                    .as_ref()
                    .and_then(ThemeDialog::name)
                    .unwrap();
                assert!(dialog.existing.is_some());
                assert_eq!(
                    std::fs::read(root.path().join("themes/custom-themes.json")).unwrap(),
                    before
                );
                assert_eq!(theme::palette(cx).action, 0x123456);
                if overwrite {
                    this.save_custom_theme(window, cx);
                } else {
                    let palette = dialog.palette;
                    this.cancel_theme_name(window, cx);
                    this.name_custom_theme(palette, cx);
                }
            })
            .unwrap();
        }
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(
                custom::load(root.path()).unwrap()[0].palette.action,
                0xabcdef
            );
            assert_eq!(theme::palette(cx).action, 0x123456);
            let draft = std::mem::replace(&mut this.custom, this.saved_custom.clone());
            assert!(
                this.library_update().is_none(),
                "the active snapshot must not undo a library overwrite"
            );
            this.custom = draft;
            this.apply(false, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert_eq!(theme::palette(cx).action, 0xabcdef);
            this.custom = None;
            this.mode = ThemeMode::Light;
            this.apply(false, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(theme::palette(cx), theme::colors(ThemeMode::Light)));
        assert!(Theme::load(root.path()).unwrap().custom.is_none());
        assert_eq!(custom::load(root.path()).unwrap().len(), 1);
    }

    /// Editing colors enables Apply: Dark asks for a name and applies the new theme;
    /// a custom theme is then updated in place; Defaults puts back the built-in colors.
    #[gpui::test]
    fn apply_saves_edited_colors_into_the_selected_theme(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(Theme::default_at(root.path()));
            cx.set_global(Preferences(LauncherSettings::default()));
            crate::ui::input::init(cx);
        });
        let view = cx.open_window(gpui::size(px(760.), px(620.)), |_, cx| {
            Settings::new(
                root.path().into(),
                Folders::default(),
                crate::runtime::NetworkRuntime::new().unwrap(),
                Default::default(),
                cx,
            )
        });
        let edit = |cx: &mut gpui::TestAppContext, index: usize, value: &'static str| {
            view.update(cx, |this, _, cx| {
                let editor = this.custom_editor.clone().unwrap();
                editor.update(cx, |editor, cx| editor.set_field(index, value, cx));
            })
            .unwrap();
            cx.run_until_parked();
        };
        view.update(cx, |this, window, cx| {
            this.show_page(Page::Appearance, window, cx);
            assert!(!this.has_changes(cx));
        })
        .unwrap();
        cx.run_until_parked();
        // Dark selected: an invalid field blocks Apply, a valid edit enables it.
        edit(cx, 0, "#12");
        view.update(cx, |this, window, cx| {
            assert!(this.has_changes(cx));
            this.apply(false, window, cx);
            assert!(this.error && this.theme_dialog.is_none());
        })
        .unwrap();
        edit(cx, 0, "#123456");
        view.update(cx, |this, window, cx| {
            assert_eq!(this.unsaved_palette.unwrap().values()[0], 0x123456);
            assert!(this.custom.is_none());
            this.apply(false, window, cx);
            let dialog = this
                .theme_dialog
                .as_ref()
                .and_then(ThemeDialog::name)
                .unwrap();
            assert_eq!(dialog.apply_after, Some(false));
            dialog
                .input
                .update(cx, |input, cx| input.set_value("Mine", cx));
            this.save_custom_theme(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        let active = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| cx.global::<Theme>().custom.clone().unwrap())
        };
        assert_eq!(active(cx).name, "Mine");
        assert_eq!(active(cx).palette.values()[0], 0x123456);
        assert_ne!(theme::colors(ThemeMode::Dark).values()[0], 0x123456);
        view.read_with(cx, |this, cx| {
            assert!(this.theme_dialog.is_none() && this.unsaved_palette.is_none());
            assert!(!this.has_changes(cx));
        })
        .unwrap();
        // Custom theme selected: the next edit goes into "Mine" without a dialog.
        edit(cx, 1, "#654321");
        view.update(cx, |this, window, cx| {
            assert!(this.has_changes(cx));
            this.apply(false, window, cx);
            assert!(this.theme_dialog.is_none());
        })
        .unwrap();
        cx.run_until_parked();
        let library = custom::load(root.path()).unwrap();
        assert_eq!(library.len(), 1);
        assert_eq!(library[0].palette.values()[..2], [0x123456, 0x654321]);
        assert_eq!(active(cx).palette, library[0].palette);
        // Defaults: the built-in colors, saved into the same theme on Apply.
        view.update(cx, |this, _, cx| this.default_theme_colors(cx))
            .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert!(this.has_changes(cx));
            this.apply(false, window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        let library = custom::load(root.path()).unwrap();
        assert_eq!(library.len(), 1);
        assert_eq!(library[0].name, "Mine");
        assert_eq!(library[0].palette, theme::colors(ThemeMode::Dark));
        assert_eq!(active(cx).palette, theme::colors(ThemeMode::Dark));
    }
}
