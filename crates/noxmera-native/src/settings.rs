//! Independent settings window. Drafts are committed explicitly off the UI thread.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    assets::IconPack,
    theme::{self, Language, LogoMode, Theme, ThemeMode},
    ui::button::{button, checkbox},
    ui::input::TextInput,
    ui::select::{OptionItem, Select, Selection},
};
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, Global, Render, ScrollHandle, SharedString,
    Subscription, Task, Window, div, prelude::*, px, rgb,
};
use noxmera_core::launcher_settings::{CatPack, CatScale, Folders, LauncherSettings};
use std::{collections::BTreeSet, path::PathBuf};
mod appearance;
mod custom_theme;
mod custom_theme_editor;
mod game;
mod global_connection;
mod storage;
use appearance::*;
#[cfg(test)]
mod tests;

#[derive(Clone)]
pub struct Preferences(pub LauncherSettings);
impl Global for Preferences {}

/// Settings → Advanced → Catalog: animated icons (GIF and WebP) keep their frames.
pub fn animated_icons(cx: &gpui::App) -> bool {
    cx.try_global::<Preferences>()
        .is_some_and(|preferences| preferences.0.animated_icons)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Page {
    General,
    Appearance,
    Minecraft,
    Java,
    Imports,
    Accounts,
    /// Folders, storage, console, logs and the Global connection.
    Advanced,
}
#[derive(Clone, Copy, PartialEq)]
enum JavaPage {
    General,
    Installations,
}
impl Page {
    fn label(self, cx: &gpui::App) -> SharedString {
        match self {
            Self::General => "General".into(),
            Self::Appearance => tr(cx, "Appearance", "Apariencia"),
            Self::Minecraft => "Minecraft".into(),
            Self::Java => "Java".into(),
            Self::Imports => tr(cx, "Imports", "Importaciones"),
            Self::Accounts => tr(cx, "Accounts", "Cuentas"),
            Self::Advanced => tr(cx, "Advanced", "Avanzado"),
        }
    }
}
use crate::i18n::tr_shared as tr;
fn section(cx: &gpui::App, title: SharedString) -> Div {
    let p = theme::palette(cx);
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap_3()
        .p_4()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.panel))
        .child(div().font_weight(gpui::FontWeight::BOLD).child(title))
}
fn note(cx: &gpui::App, english: &str, spanish: &str) -> Div {
    div()
        .text_size(crate::ui::typography::xs())
        .text_color(rgb(theme::palette(cx).muted))
        .child(tr(cx, english, spanish))
}
/// Warnings with "Don't show again", which General → Warnings can turn back on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Warning {
    LiveFileChanges,
    DefenderImport,
    LowMemory,
}
impl Warning {
    const ALL: [Self; 3] = [Self::LiveFileChanges, Self::DefenderImport, Self::LowMemory];
    fn get(self, settings: &LauncherSettings) -> bool {
        match self {
            Self::LiveFileChanges => settings.warn_live_file_changes,
            Self::DefenderImport => settings.warn_defender_import,
            Self::LowMemory => settings.warn_low_memory,
        }
    }
    fn set(self, settings: &mut LauncherSettings, value: bool) {
        match self {
            Self::LiveFileChanges => settings.warn_live_file_changes = value,
            Self::DefenderImport => settings.warn_defender_import = value,
            Self::LowMemory => settings.warn_low_memory = value,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::LiveFileChanges => "settings-warn-live-files",
            Self::DefenderImport => "settings-warn-defender",
            Self::LowMemory => "settings-warn-memory",
        }
    }
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::LiveFileChanges => (
                "Warn before changing mods while Minecraft is running",
                "Avisar antes de cambiar mods con Minecraft abierto",
            ),
            Self::DefenderImport => (
                "Suggest speeding up imports when Microsoft Defender is active",
                "Sugerir acelerar las importaciones si Microsoft Defender está activo",
            ),
            Self::LowMemory => (
                "Warn when there is little free memory to open an instance",
                "Avisar si queda poca RAM libre para abrir una instancia",
            ),
        }
    }
}
pub struct Settings {
    global_connection: Option<Entity<global_connection::Connection>>,
    root: PathBuf,
    active_folders: Folders,
    focus: FocusHandle,
    page: Page,
    /// The page list is one tab stop: ↑↓ move `page_cursor`, Enter opens.
    page_focus: FocusHandle,
    /// Keyboard zones: the page's options, OK / Cancel / Apply and the Java tabs.
    content_focus: FocusHandle,
    footer_focus: FocusHandle,
    java_tabs_focus: FocusHandle,
    page_cursor: Option<usize>,
    scroll: ScrollHandle,
    draft: LauncherSettings,
    saved: LauncherSettings,
    /// Warning checkboxes changed in this window (see `warning`).
    warnings_touched: BTreeSet<Warning>,
    saved_appearance: (ThemeMode, Language, IconPack, LogoMode),
    saved_custom: Option<theme::NamedTheme>,
    custom: Option<theme::NamedTheme>,
    custom_themes: Vec<theme::NamedTheme>,
    custom_editor: Option<Entity<custom_theme_editor::Editor>>,
    theme_dialog: Option<custom_theme::ThemeDialog>,
    theme_leaving: crate::ui::closing::Closing<custom_theme::ThemeDialog>,
    /// Edited colors with Dark or Light selected: Apply asks for a name first.
    unsaved_palette: Option<theme::Palette>,
    /// A color field is not a valid #RRGGBB.
    theme_invalid: bool,
    mode: ThemeMode,
    language: Language,
    icon_pack: IconPack,
    logo: LogoMode,
    theme_select: Entity<Select>,
    icon_select: Entity<Select>,
    logo_select: Entity<Select>,
    language_select: Entity<Select>,
    font_select: Entity<Select>,
    /// Interface fonts: text and titles.
    interface_fonts: [Entity<Select>; 2],
    cat_select: Entity<Select>,
    cat_scale_select: Entity<Select>,
    /// Instance library: card size, view, card text and order.
    library_selects: [Entity<Select>; 4],
    /// Advanced → Drawing: who draws and the frame cap.
    drawing_selects: [Entity<Select>; 3],
    cat_opacity_focus: FocusHandle,
    cat_opacity_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    history: Entity<TextInput>,
    font_size: Entity<TextInput>,
    game_inputs: [Entity<TextInput>; 6],
    memory_sliders: [crate::ui::memory_slider::MemorySlider; 2],
    java_page: JavaPage,
    java_manager: Entity<crate::java_manager::JavaManager>,
    busy: bool,
    message: Option<SharedString>,
    error: bool,
    task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    accounts: Option<Entity<crate::accounts::Accounts>>,
    account_runtime: crate::runtime::NetworkRuntime,
    /// Download cache size (None while measuring) and its own task.
    cache_usage: Option<noxmera_core::cache::Usage>,
    cache_busy: bool,
    cache_task: Option<Task<()>>,
    /// Size of each instance, largest first (None while measuring).
    instance_usage: Option<Vec<noxmera_core::disk_usage::InstanceUsage>>,
    /// Paths with the active instance folder, for measuring and opening instances.
    paths: noxmera_core::LauncherPaths,
}
impl Focusable for Settings {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Settings {
    pub fn new(
        root: PathBuf,
        active_folders: Folders,
        runtime: crate::runtime::NetworkRuntime,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = cx.global::<Preferences>().0.clone();
        let mode = cx.global::<Theme>().mode;
        let language = cx.global::<Theme>().language;
        let icon_pack = cx.global::<Theme>().icon_pack.clone();
        let logo = cx.global::<Theme>().logo;
        let custom = cx.global::<Theme>().custom.clone();
        let icon_select = cx.new(|cx| Select::without_search("Icons", cx));
        icon_select.update(cx, |select, cx| {
            select.set_items(icon_items(cx, &icon_pack), Some(icon_pack.key()), cx);
        });
        let logo_select = cx.new(|cx| Select::without_search("Logo", cx));
        logo_select.update(cx, |select, cx| {
            select.set_items(logo_items(cx), Some(logo.key().into()), cx);
        });
        let theme_select = cx.new(|cx| Select::without_search("Tema", cx));
        theme_select.update(cx, |select, cx| {
            select.set_items(
                theme_items(cx),
                Some(custom.as_ref().map_or_else(
                    || {
                        if mode == ThemeMode::Dark {
                            "dark"
                        } else {
                            "light"
                        }
                        .into()
                    },
                    theme::NamedTheme::key,
                )),
                cx,
            )
        });
        let language_select = cx.new(|cx| Select::without_search("Idioma", cx));
        language_select.update(cx, |select, cx| {
            select.set_items(language_items(cx), Some(language.key().into()), cx)
        });
        let font_select =
            cx.new(|cx| Select::with_search("Fuente de consola", "Buscar fuente…", cx));
        let cat_select = cx.new(|cx| Select::without_search("Cat Pack", cx));
        cat_select.update(cx, |select, cx| {
            select.set_items(
                cat_items(cx, &draft.cat.pack),
                Some(draft.cat.pack.key()),
                cx,
            );
        });
        let cat_scale_select = cx.new(|cx| Select::without_search("Cat scaling", cx));
        cat_scale_select.update(cx, |select, cx| {
            select.set_items(
                cat_scale_items(cx),
                Some(cat_scale_key(draft.cat.scale).into()),
                cx,
            );
        });
        let drawing_selects = std::array::from_fn(|index| {
            let select = cx.new(|cx| Select::without_search(DRAWING_OPTIONS[index], cx));
            select.update(cx, |select, cx| {
                select.set_items(
                    drawing_items(index, cx),
                    Some(drawing_key(index, &draft)),
                    cx,
                );
            });
            select
        });
        let library_selects = std::array::from_fn(|index| {
            let select = cx.new(|cx| Select::without_search(LIBRARY_OPTIONS[index], cx));
            select.update(cx, |select, cx| {
                select.set_items(
                    library_items(index, cx),
                    Some(library_key(index, &draft.library).into()),
                    cx,
                );
            });
            select
        });
        let mut fonts = cx.text_system().all_font_names();
        let interface_fonts = std::array::from_fn(|index| {
            let title = ["Fuente del texto", "Fuente de los títulos"][index];
            let select = cx.new(|cx| Select::with_search(title, "Buscar fuente…", cx));
            let chosen = interface_font(&mut draft.fonts.clone(), index).clone();
            let items = interface_font_items(index, &chosen, &fonts, cx);
            select.update(cx, |select, cx| {
                select.set_items(items, Some(chosen.unwrap_or_default()), cx)
            });
            select
        });
        fonts.push(draft.console.font_family.clone());
        fonts.sort_unstable();
        fonts.dedup();
        font_select.update(cx, |select, cx| {
            select.set_items(
                fonts
                    .into_iter()
                    .filter(|font| font.len() <= 128)
                    .map(|font| OptionItem::new(font.clone(), font))
                    .collect(),
                Some(draft.console.font_family.clone()),
                cx,
            )
        });
        let history = cx.new(|cx| {
            let mut input = TextInput::new("Log history limit", 7, cx);
            input.set_value(&draft.console.history_limit.to_string(), cx);
            input
        });
        let font_size = cx.new(|cx| {
            let mut input = TextInput::new("Console font size", 2, cx);
            input.set_value(&draft.console.font_size.to_string(), cx);
            input
        });
        let game_inputs = game::inputs(&draft, cx);
        let memory_sliders = [2, 3].map(|index| {
            crate::ui::memory_slider::MemorySlider::new(game_inputs[index].clone(), cx)
        });
        let paths =
            noxmera_core::LauncherPaths::new(root.clone()).with_folders(active_folders.clone());
        let instance_paths = paths.clone();
        let java_manager = cx.new(|cx| {
            crate::java_manager::JavaManager::new(
                paths,
                runtime.clone(),
                game,
                25,
                std::env::consts::ARCH.into(),
                cx,
            )
        });
        let mut subscriptions = vec![
            cx.subscribe(&cat_select, |this, _, event: &Selection, cx| {
                if let Some(pack) = CatPack::ALL
                    .into_iter()
                    .find(|pack| pack.key() == event.0)
                    .or_else(|| {
                        event
                            .0
                            .strip_prefix("custom:")
                            .map(|name| CatPack::Custom(name.into()))
                    })
                {
                    this.draft.cat.pack = pack;
                    this.changed(cx);
                }
            }),
            cx.subscribe(&cat_scale_select, |this, _, event: &Selection, cx| {
                this.draft.cat.scale = match event.0.as_str() {
                    "fill" => CatScale::Fill,
                    "stretch" => CatScale::Stretch,
                    _ => CatScale::Fit,
                };
                this.changed(cx);
            }),
            cx.subscribe(&logo_select, |this, _, event: &Selection, cx| {
                this.logo = if event.0 == "monochrome" {
                    crate::logo::preview(cx);
                    LogoMode::Monochrome
                } else {
                    LogoMode::Color
                };
                this.changed(cx);
            }),
            cx.subscribe(&icon_select, |this, _, event: &Selection, cx| {
                this.icon_pack = if let Some(name) = event.0.strip_prefix("custom:") {
                    IconPack::Custom(name.into())
                } else if event.0 == "phosphor_bold" {
                    IconPack::PhosphorBold
                } else {
                    IconPack::Lucide
                };
                this.changed(cx);
            }),
            cx.subscribe(&theme_select, |this, _, event: &Selection, cx| {
                this.custom = this
                    .custom_themes
                    .iter()
                    .chain(this.custom.iter())
                    .find(|theme| theme.key() == event.0)
                    .cloned();
                if this.custom.is_none() {
                    this.mode = if event.0 == "light" {
                        ThemeMode::Light
                    } else {
                        ThemeMode::Dark
                    };
                }
                this.sync_theme_editor(cx);
                this.changed(cx);
            }),
            cx.subscribe(&language_select, |this, _, event: &Selection, cx| {
                this.language = match event.0.as_str() {
                    "spanish" => Language::Spanish,
                    "english" => Language::English,
                    _ => Language::System,
                };
                this.changed(cx);
            }),
            cx.subscribe(&font_select, |this, _, event: &Selection, cx| {
                this.draft.console.font_family = event.0.clone();
                this.changed(cx);
            }),
        ];
        subscriptions.push(cx.observe(&java_manager, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe(
            &java_manager,
            |this, _, selected: &crate::java_manager::JavaSelected, cx| {
                let path = selected.0.to_string_lossy().into_owned();
                this.draft.java.executable = Some(path.clone());
                this.game_inputs[5].update(cx, |input, cx| {
                    input.enable_value_observer(true);
                    input.set_value(&path, cx)
                });
                this.java_page = JavaPage::General;
                this.changed(cx);
            },
        ));
        for input in [&history, &font_size].into_iter().chain(game_inputs.iter()) {
            subscriptions.push(cx.observe(input, |this, _, cx| this.changed(cx)));
        }
        for (index, select) in interface_fonts.iter().enumerate() {
            subscriptions.push(cx.subscribe(select, move |this, _, event: &Selection, cx| {
                *interface_font(&mut this.draft.fonts, index) =
                    Some(event.0.clone()).filter(|name| !name.is_empty());
                this.changed(cx);
            }));
        }
        for (index, select) in drawing_selects.iter().enumerate() {
            subscriptions.push(cx.subscribe(select, move |this, _, event: &Selection, cx| {
                set_drawing(&mut this.draft, index, &event.0);
                this.changed(cx);
            }));
        }
        for (index, select) in library_selects.iter().enumerate() {
            subscriptions.push(cx.subscribe(select, move |this, _, event: &Selection, cx| {
                set_library(&mut this.draft.library, index, &event.0);
                this.changed(cx);
            }));
        }
        let mut this = Self {
            global_connection: None,
            root,
            active_folders,
            focus: cx.focus_handle(),
            page: Page::General,
            page_focus: cx.focus_handle().tab_stop(true),
            content_focus: cx.focus_handle(),
            footer_focus: cx.focus_handle(),
            java_tabs_focus: cx.focus_handle().tab_stop(true),
            page_cursor: None,
            scroll: ScrollHandle::new(),
            saved: draft.clone(),
            warnings_touched: BTreeSet::new(),
            saved_appearance: (mode, language, icon_pack.clone(), logo),
            saved_custom: custom.clone(),
            custom,
            custom_themes: Vec::new(),
            custom_editor: None,
            theme_dialog: None,
            theme_leaving: Default::default(),
            unsaved_palette: None,
            theme_invalid: false,
            draft,
            mode,
            language,
            icon_pack,
            logo,
            theme_select,
            icon_select,
            logo_select,
            language_select,
            font_select,
            interface_fonts,
            cat_select,
            cat_scale_select,
            library_selects,
            drawing_selects,
            cat_opacity_focus: cx.focus_handle(),
            cat_opacity_bounds: Default::default(),
            history,
            font_size,
            game_inputs,
            memory_sliders,
            java_page: JavaPage::General,
            java_manager,
            busy: false,
            message: None,
            error: false,
            task: None,
            _subscriptions: subscriptions,
            accounts: None,
            account_runtime: runtime,
            cache_usage: None,
            cache_busy: false,
            cache_task: None,
            instance_usage: None,
            paths: instance_paths,
        };
        this.refresh_cache(cx);
        this
    }
    pub(crate) fn use_accounts(
        &mut self,
        accounts: Entity<crate::accounts::Accounts>,
        cx: &mut Context<Self>,
    ) {
        self._subscriptions
            .push(cx.observe(&accounts, |_, _, cx| cx.notify()));
        self.accounts = Some(accounts);
    }
    const PAGES: [Page; 7] = [
        Page::General,
        Page::Appearance,
        Page::Minecraft,
        Page::Java,
        Page::Imports,
        Page::Accounts,
        Page::Advanced,
    ];
    fn page_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_keys::{ListKey, list_key, step};
        if !self.page_focus.is_focused(window) || self.busy {
            return;
        }
        let Some((key, _)) = list_key(event) else {
            return;
        };
        let current = self
            .page_cursor
            .or_else(|| Self::PAGES.iter().position(|page| *page == self.page));
        let Some(index) = step(current, Self::PAGES.len(), key) else {
            return;
        };
        self.page_cursor = Some(index);
        if matches!(key, ListKey::Open | ListKey::Toggle) {
            self.show_page(Self::PAGES[index], window, cx);
            self.page_focus.focus(window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn page_ring(&self, page: Page, window: &Window) -> bool {
        crate::ui::keyboard_focused(&self.page_focus, window)
            && self
                .page_cursor
                .or_else(|| Self::PAGES.iter().position(|p| *p == self.page))
                .map(|index| Self::PAGES[index])
                == Some(page)
    }
    pub(crate) fn show_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_dialog.is_some() {
            return;
        }
        if page == Page::Appearance {
            self.ensure_theme_editor(cx);
        }
        self.java_manager
            .update(cx, |manager, cx| manager.close_selectors(cx));
        self.page = page;
        self.scroll = ScrollHandle::new();
        for select in [
            &self.theme_select,
            &self.icon_select,
            &self.language_select,
            &self.font_select,
            &self.cat_select,
            &self.cat_scale_select,
        ]
        .into_iter()
        .chain(&self.library_selects)
        .chain(&self.drawing_selects)
        .chain(&self.interface_fonts)
        {
            select.update(cx, |select, cx| select.close(cx));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.message = None;
        self.error = false;
        cx.notify();
    }
    fn collect(&self, cx: &gpui::App) -> Result<LauncherSettings, SharedString> {
        let mut draft = self.draft.clone();
        // Warnings can also be hidden from their own dialogs while this window
        // is open: those answers win unless the checkbox was changed here.
        for warning in Warning::ALL {
            warning.set(&mut draft, self.warning(warning, cx));
        }
        // The editor lists save their order while this window is open.
        if let Some(preferences) = cx.try_global::<Preferences>() {
            draft.content_order = preferences.0.content_order;
        }
        draft.console.history_limit = self
            .history
            .read(cx)
            .value()
            .trim()
            .parse()
            .ok()
            .filter(|value| (1..=1_000_000).contains(value))
            .ok_or_else(|| {
                tr(
                    cx,
                    "History limit must be between 1 and 1000000 lines.",
                    "El historial debe contener entre 1 y 1000000 líneas.",
                )
            })?;
        draft.console.font_size = self
            .font_size
            .read(cx)
            .value()
            .trim()
            .parse()
            .ok()
            .filter(|value| (6..=48).contains(value))
            .ok_or_else(|| {
                tr(
                    cx,
                    "Font size must be between 6 and 48.",
                    "El tamaño de fuente debe estar entre 6 y 48.",
                )
            })?;
        self.collect_game(&mut draft, cx)?;
        draft
            .validate()
            .map_err(|error| crate::i18n::text(cx, error))?;
        Ok(draft)
    }
    fn has_changes(&self, cx: &gpui::App) -> bool {
        (self.mode, self.language, self.icon_pack.clone(), self.logo) != self.saved_appearance
            || self.custom != self.saved_custom
            || self.unsaved_palette.is_some()
            || self.theme_invalid
            || match self.collect(cx) {
                Ok(draft) => draft != self.saved_with_live_warnings(cx),
                Err(_) => true,
            }
    }
    /// The effective value of a warning checkbox: changed here, or else
    /// whatever its dialog last saved.
    fn warning(&self, warning: Warning, cx: &gpui::App) -> bool {
        if self.warnings_touched.contains(&warning) {
            warning.get(&self.draft)
        } else {
            warning.get(&cx.global::<Preferences>().0)
        }
    }
    /// `saved`, with the warnings their dialogs changed since this window opened.
    fn saved_with_live_warnings(&self, cx: &gpui::App) -> LauncherSettings {
        let mut saved = self.saved.clone();
        for warning in Warning::ALL {
            warning.set(&mut saved, warning.get(&cx.global::<Preferences>().0));
        }
        saved.content_order = cx.global::<Preferences>().0.content_order;
        saved
    }
    fn toggle_warning(&mut self, warning: Warning, cx: &mut Context<Self>) {
        let next = !self.warning(warning, cx);
        warning.set(&mut self.draft, next);
        self.warnings_touched.insert(warning);
        self.changed(cx);
    }
    fn warnings(&self, cx: &mut Context<Self>) -> Div {
        let mut warnings = section(cx, tr(cx, "Warnings", "Avisos")).child(note(
            cx,
            "Turn a warning back on if you hid it with “Don't show again”.",
            "Vuelve a activar un aviso si lo ocultaste con «No volver a mostrar».",
        ));
        for warning in Warning::ALL {
            if warning != Warning::LiveFileChanges && !cfg!(target_os = "windows") {
                continue;
            }
            let (en, es) = warning.label();
            warnings = warnings.child(
                checkbox(
                    warning.id(),
                    tr(cx, en, es),
                    self.warning(warning, cx),
                    self.busy,
                    move |this, _, cx| this.toggle_warning(warning, cx),
                    cx,
                )
                .debug_selector(move || warning.id().into()),
            );
        }
        warnings
    }
    fn apply(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_dialog.is_some() {
            return;
        }
        if self.java_manager.read(cx).downloader_open() {
            self.java_manager
                .update(cx, |manager, cx| manager.focus_download(cx));
            return;
        }
        if self.busy {
            return;
        }
        if self.theme_invalid {
            self.message = Some(tr(
                cx,
                "Every theme color must contain exactly six hexadecimal digits.",
                "Cada color del tema debe tener seis dígitos hexadecimales.",
            ));
            self.error = true;
            cx.notify();
            return;
        }
        // Dark and Light stay as they are: edited colors become a new named theme.
        if let Some(palette) = self.unsaved_palette {
            self.name_theme_then_apply(palette, close, cx);
            return;
        }
        if !self.has_changes(cx) {
            if close {
                window.remove_window();
            }
            return;
        }
        let draft = match self.collect(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.message = Some(crate::i18n::message(cx, &error).into());
                self.error = true;
                cx.notify();
                return;
            }
        };
        let root = self.root.clone();
        let mut theme = cx.global::<Theme>().clone();
        let custom = self.custom.clone();
        // Edited colors of a custom theme are saved into that same theme.
        let library = self.library_update();
        theme.custom = custom.clone();
        theme.logo = self.logo;
        let old = cx.global::<Preferences>().0.clone();
        let restart = draft.folders != self.active_folders;
        let redraw = drawing_pending(&draft);
        let mode = self.mode;
        let language = self.language;
        let logo = self.logo;
        let icon_pack = self.icon_pack.clone();
        let saved_icon_pack = icon_pack.clone();
        let saved = draft.clone();
        let work = cx.background_executor().spawn(async move {
            let themes = match library {
                Some((edited, existing)) => match theme::custom::save(&root, edited, existing)? {
                    theme::custom::SaveResult::Saved(themes) => Some(themes),
                    theme::custom::SaveResult::Exists(_) => {
                        return Err(
                            "El tema cambió en otra ventana. Vuelve a abrir Ajustes".to_owned()
                        );
                    }
                },
                None => None,
            };
            saved.save(&root)?;
            if let Err(error) = theme.save(mode, language, saved_icon_pack) {
                return Err(match old.save(&root) {
                    Ok(()) => error,
                    Err(rollback) => format!("{error}; {rollback}"),
                });
            }
            Ok::<_, String>(themes)
        });
        self.busy = true;
        self.message = None;
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(themes) => {
                        if let Some(themes) = themes {
                            this.custom_themes = themes;
                        }
                        this.draft = draft.clone();
                        this.saved = draft.clone();
                        this.warnings_touched.clear();
                        this.saved_appearance = (mode, language, icon_pack.clone(), logo);
                        this.saved_custom = custom.clone();
                        crate::ui::typography::apply(&draft.fonts, cx);
                        cx.set_global(Preferences(draft));
                        crate::ui::motion::refresh(cx);
                        let mut theme = cx.global::<Theme>().clone();
                        theme.mode = mode;
                        theme.language = language;
                        theme.icon_pack = icon_pack.clone();
                        theme.logo = logo;
                        theme.custom = custom.clone();
                        cx.set_global(theme);
                        cx.set_global(icon_pack);
                        this.logo_select.update(cx, |select, cx| {
                            select.set_items(logo_items(cx), Some(logo.key().into()), cx);
                        });
                        this.language_select.update(cx, |select, cx| {
                            select.set_items(language_items(cx), Some(language.key().into()), cx);
                        });
                        this.cat_scale_select.update(cx, |select, cx| {
                            select.set_items(
                                cat_scale_items(cx),
                                Some(cat_scale_key(this.draft.cat.scale).into()),
                                cx,
                            );
                        });
                        for (index, select) in this.drawing_selects.iter().enumerate() {
                            let key = drawing_key(index, &this.draft);
                            select.update(cx, |select, cx| {
                                select.set_items(drawing_items(index, cx), Some(key), cx);
                            });
                        }
                        for (index, select) in this.library_selects.iter().enumerate() {
                            let key = library_key(index, &this.draft.library);
                            select.update(cx, |select, cx| {
                                select.set_items(library_items(index, cx), Some(key.into()), cx);
                            });
                        }
                        // "(default)" and "(not installed)" follow the language.
                        let fonts = cx.text_system().all_font_names();
                        for index in 0..2 {
                            let chosen = interface_font(&mut this.draft.fonts, index).clone();
                            let items = interface_font_items(index, &chosen, &fonts, cx);
                            this.interface_fonts[index].update(cx, |select, cx| {
                                select.set_items(items, Some(chosen.unwrap_or_default()), cx)
                            });
                        }
                        window.set_window_title(&tr(cx, "Settings", "Ajustes"));
                        this.error = false;
                        this.message = Some(if restart {
                            tr(
                                cx,
                                "Saved. Restart the launcher to use the new folders.",
                                "Guardado. Reinicia el launcher para usar las nuevas carpetas.",
                            )
                        } else if redraw {
                            tr(
                                cx,
                                "Saved. Restart the launcher to change how windows are drawn.",
                                "Guardado. Reinicia el launcher para cambiar el dibujo de las ventanas.",
                            )
                        } else {
                            tr(cx, "Settings saved.", "Ajustes guardados.")
                        });
                        this.refresh_theme_select(cx);
                        cx.refresh_windows();
                        if close {
                            window.remove_window();
                        }
                    }
                    Err(error) => {
                        this.message = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn browse(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr(cx, "Select folder", "Selecciona una carpeta")),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            this.draft.folders.set(index, path.clone());
                            this.changed(cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.message = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                    Err(error) => {
                        this.message = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn browse_import(
        &mut self,
        source: noxmera_core::instance_import::Source,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                format!(
                    "{} — {}",
                    source.label(),
                    tr(cx, "Choose folder", "Elegir carpeta")
                )
                .into(),
            ),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.draft.imports.set(source, Some(path));
                            this.changed(cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.error = true;
                        this.message = Some(crate::i18n::message(cx, &error).into());
                    }
                    Err(error) => {
                        this.error = true;
                        this.message = Some(crate::i18n::message(cx, &error).into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn imports(&self, cx: &mut Context<Self>) -> Div {
        use noxmera_core::instance_import::{Source, default_roots};
        let p = theme::palette(cx);
        let defaults = default_roots();
        let mut panel = section(cx, tr(cx, "Launcher folders", "Carpetas de los launchers"))
            .child(note(cx, "Prism, CurseForge and Modrinth App use their default locations automatically. Choose the MultiMC installation folder here. Apply to use changes immediately.", "Prism, CurseForge y Modrinth App usan sus ubicaciones predeterminadas automáticamente. Elige aquí la carpeta de instalación de MultiMC. Aplica para usar los cambios inmediatamente."));
        for (index, source) in Source::ALL.into_iter().enumerate() {
            let configured = self.draft.imports.get(source);
            let default = defaults
                .iter()
                .find(|(kind, _)| *kind == source)
                .map(|(_, path)| path.as_path());
            let path = configured.or(default);
            let label = path
                .map(crate::ui::path_display::display)
                .unwrap_or_else(|| {
                    tr(cx, "No folder selected", "Ninguna carpeta seleccionada").to_string()
                });
            let row = div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .id(("import-location", index))
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .bg(rgb(p.elevated))
                        .border_1()
                        .border_color(rgb(p.border))
                        .text_size(crate::ui::typography::sm())
                        .truncate()
                        .aria_label(label.clone())
                        .child(label),
                )
                .child(
                    button(
                        ("settings-import-browse", index),
                        if path.is_some() {
                            tr(cx, "Change folder", "Cambiar carpeta")
                        } else {
                            tr(cx, "Choose folder", "Elegir carpeta")
                        },
                        self.busy,
                        move |this, _, cx| this.browse_import(source, cx),
                        cx,
                    )
                    .flex_shrink_0(),
                );
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .child(source.label()),
                    )
                    .child(row)
                    .when(configured.is_none() && default.is_some(), |item| {
                        item.child(note(
                            cx,
                            "Automatic detection (default locations)",
                            "Detección automática (ubicaciones predeterminadas)",
                        ))
                    })
                    .when(configured.is_some(), |item| {
                        item.child(
                            button(
                                ("import-location-reset", index),
                                tr(cx, "Reset", "Restablecer"),
                                self.busy,
                                move |this, _, cx| {
                                    this.draft.imports.set(source, None);
                                    this.changed(cx);
                                },
                                cx,
                            )
                            .text_size(crate::ui::typography::xs()),
                        )
                    }),
            );
        }
        panel
    }
    fn numeric(&self, font: bool, cx: &mut Context<Self>) -> Div {
        let input = if font {
            self.font_size.clone()
        } else {
            self.history.clone()
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .child(
                crate::ui::panels::step_button(
                    if font { "font-less" } else { "history-less" },
                    "−",
                    self.busy,
                    move |this, _, cx| this.step(font, -1, cx),
                    cx,
                )
                .debug_selector(move || if font { "font-less" } else { "history-less" }.to_owned()),
            )
            .child(
                div()
                    .debug_selector(move || {
                        if font { "font-value" } else { "history-value" }.to_owned()
                    })
                    .w(px(if font { 64. } else { 128. }))
                    .child(input),
            )
            .child(
                crate::ui::panels::step_button(
                    if font { "font-more" } else { "history-more" },
                    "+",
                    self.busy,
                    move |this, _, cx| this.step(font, 1, cx),
                    cx,
                )
                .debug_selector(move || if font { "font-more" } else { "history-more" }.to_owned()),
            )
    }
    fn step(&mut self, font: bool, direction: i32, cx: &mut Context<Self>) {
        let input = if font { &self.font_size } else { &self.history };
        let current: i32 =
            input
                .read(cx)
                .value()
                .parse()
                .unwrap_or(if font { 12 } else { 100_000 });
        let value = current
            .saturating_add(direction * if font { 1 } else { 1000 })
            .clamp(if font { 6 } else { 1 }, if font { 48 } else { 1_000_000 });
        input.update(cx, |input, cx| input.set_value(&value.to_string(), cx));
    }
    fn export_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let consent = window.prompt(
            gpui::PromptLevel::Info,
            &tr(cx, "Include hardware in the report?", "¿Incluir tus componentes en el informe?"),
            Some(&tr(cx,
                "You can include the CPU, graphics adapter names and total RAM. Either option saves a local report.",
                "Puedes incluir la CPU, los nombres de las GPU y la RAM total. Ambas opciones guardan un informe local.",
            )),
            &[
                tr(cx, "Export without hardware", "Exportar sin hardware").as_ref(),
                tr(cx, "Include hardware", "Incluir hardware").as_ref(),
                tr(cx, "Cancel", "Cancelar").as_ref(),
            ],
            cx,
        );
        let root = self.root.clone();
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = async {
                let include_hardware = match consent.await {
                    Ok(0) => false,
                    Ok(1) => true,
                    _ => return Ok(false),
                };
                let chooser = this
                    .update(cx, |_, cx| {
                        cx.prompt_for_new_path(&root, Some("Noxmera-diagnostics.txt"))
                    })
                    .map_err(|error| error.to_string())?;
                match chooser.await {
                    Ok(Ok(Some(path))) => {
                        cx.background_executor()
                            .spawn(async move {
                                crate::diagnostics::export(&root, &path, include_hardware)
                            })
                            .await
                            .map(|()| true)
                    }
                    Ok(Ok(None)) => Ok(false),
                    Ok(Err(error)) => Err(error.to_string()),
                    Err(error) => Err(error.to_string()),
                }
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(true) => {
                        this.error = false;
                        this.message = Some(tr(
                            cx,
                            "Diagnostic report exported",
                            "Informe de diagnóstico exportado",
                        ));
                    }
                    Ok(false) => {}
                    Err(error) => {
                        this.error = true;
                        this.message = Some(crate::i18n::message(cx, &error).into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn toggle_global_connection(&mut self, cx: &mut Context<Self>) {
        if self.global_connection.is_some() {
            self.global_connection = None;
        } else {
            let root = self.root.clone();
            self.global_connection =
                Some(cx.new(|cx| global_connection::Connection::new(root, cx)));
        }
        cx.notify();
    }
    /// Settings → General: what people change, the rest is in Advanced.
    fn general(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_4()
            .child(if cfg!(target_os = "windows") {
                section(cx, tr(cx, "Updater", "Actualizador"))
                    .child(checkbox("settings-updates", tr(cx, "Check for updates", "Buscar actualizaciones"), self.draft.check_updates, self.busy,
                        |this, _, cx| { this.draft.check_updates = !this.draft.check_updates; this.changed(cx); }, cx))
                    .child(crate::updater::panel(cx))
            } else {
                // Only Windows updates itself; elsewhere a new version is downloaded by hand.
                let version = noxmera_core::updater::CURRENT_VERSION;
                section(cx, tr(cx, "Updates", "Actualizaciones"))
                    .child(note(
                        cx,
                        &format!("Noxmera {version}. New versions are downloaded by hand from GitHub."),
                        &format!("Noxmera {version}. Las versiones nuevas se descargan a mano desde GitHub."),
                    ))
                    .child(button("settings-downloads", tr(cx, "Open downloads", "Abrir descargas"), false,
                        |_: &mut Self, _, cx| cx.open_url(noxmera_core::updater::RELEASES_URL), cx))
            })
            .child(section(cx, tr(cx, "Language", "Idioma")).child(self.language_select.clone()))
            .child(section(cx, tr(cx, "Keyboard shortcuts", "Atajos de teclado"))
                .child({
                    // The real key: Cmd on macOS, and it can be changed.
                    let english = crate::i18n::is_english(cx);
                    let key = crate::shortcuts::shown("show_shortcuts", english, cx)
                        .unwrap_or_default();
                    note(
                        cx,
                        &format!("See and change the shortcuts. {key} opens this list from anywhere."),
                        &format!("Mira y cambia los atajos. {key} abre esta lista desde cualquier lugar."),
                    )
                })
                .child(button("settings-shortcuts", tr(cx, "Keyboard shortcuts", "Atajos de teclado"), false,
                    |_: &mut Self, _, cx| crate::shortcuts_window::open(cx), cx)))
            .child(self.warnings(cx))
    }
    /// Settings → Advanced: folders, console, catalog, storage, logs and, last, Global.
    fn advanced(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let mut folders = section(cx, tr(cx, "Folders", "Carpetas"));
        let values = self.draft.folders.values();
        let names: Vec<_> = (0..values.len())
            .map(|index| folder_label(index, cx))
            .collect();
        let column =
            crate::ui::typography::label_column(cx, names.iter().map(|l| l.as_ref()), 140.);
        for (index, path) in values.into_iter().enumerate() {
            let path = crate::ui::path_display::display(&Folders::resolve(&self.root, path));
            folders = folders.child(
                div()
                    .flex()
                    .gap_2()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(div().w(column).flex_shrink_0().child(names[index].clone()))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id(("settings-folder-path", index))
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(crate::ui::input::FIELD_HEIGHT))
                                    .px(px(crate::ui::input::FIELD_PADDING))
                                    .flex()
                                    .items_center()
                                    .border_1()
                                    .border_color(rgb(p.border))
                                    .bg(rgb(p.elevated))
                                    .aria_label(path.clone())
                                    .child(div().min_w_0().truncate().child(path)),
                            )
                            .child(
                                button(
                                    ("browse-settings-folder", index),
                                    tr(cx, "Browse", "Explorar"),
                                    self.busy,
                                    move |this, _, cx| this.browse(index, cx),
                                    cx,
                                )
                                .aria_label(format!(
                                    "{}: {}",
                                    tr(cx, "Browse", "Explorar"),
                                    folder_label(index, cx)
                                ))
                                .flex_shrink_0(),
                            ),
                    ),
            );
        }
        let folders = folders
            .child(note(
                cx,
                "Choose folders with Browse. Changes require a restart. Existing files are not moved.",
                "Elige las carpetas con Explorar. Los cambios requieren reiniciar. Los archivos existentes no se mueven.",
            ))
            .child(note(
                cx,
                "Mods is reserved for a shared library; installed mods stay in each instance. Your custom instance images are saved in Icons.",
                "Mods se reserva para una biblioteca compartida; los mods instalados permanecen en cada instancia. Tus imágenes personalizadas de instancias se guardan en Icons.",
            ));
        let console_note = note(
            cx,
            "Applies to the console viewer, with a 32 MiB memory cap. The full game log remains on disk.",
            "Se aplica al visor de consola, con un límite de memoria de 32 MiB. El registro completo del juego se conserva en disco.",
        );
        let console = section(cx, tr(cx, "Console", "Consola"))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(tr(cx, "Log history limit", "Límite del historial"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.numeric(false, cx))
                            .child(tr(cx, "lines", "líneas")),
                    ),
            )
            .child(checkbox(
                "settings-overflow",
                tr(
                    cx,
                    "Stop logging when log overflows",
                    "Detener el historial cuando se llene",
                ),
                self.draft.console.stop_on_overflow,
                self.busy,
                |this, _, cx| {
                    this.draft.console.stop_on_overflow = !this.draft.console.stop_on_overflow;
                    this.changed(cx);
                },
                cx,
            ))
            .child(console_note);
        let icons_note = note(
            cx,
            "Some CurseForge icons are animated GIF or WebP images. Animating them downloads each one whole and keeps all its frames, so the catalog uses more RAM and data. Off, they show their first frame. Applies to icons loaded from now on.",
            "Algunos iconos de CurseForge son imágenes GIF o WebP animadas. Animarlos descarga cada uno entero y guarda todos sus fotogramas, así que el catálogo usa más RAM y datos. Desactivado, se muestra su primer fotograma. Se aplica a los iconos que se carguen desde ahora.",
        );
        let catalog = section(cx, tr(cx, "Catalog", "Catálogo"))
            .child(
                checkbox(
                    "settings-animated-icons",
                    tr(cx, "Animate icons", "Animar los iconos"),
                    self.draft.animated_icons,
                    self.busy,
                    |this, _, cx| {
                        this.draft.animated_icons = !this.draft.animated_icons;
                        this.changed(cx);
                    },
                    cx,
                )
                .debug_selector(|| "settings-animated-icons".into()),
            )
            .child(icons_note);
        let logs_note = note(
            cx,
            "Export a local report to share when something fails. Accounts, tokens and game logs are excluded.",
            "Exporta un informe local para compartir si algo falla. No incluye cuentas, tokens ni logs del juego.",
        );
        let logs = section(cx, tr(cx, "Launcher logs", "Logs del launcher"))
            .child(logs_note)
            .child(button(
                "settings-export-logs",
                tr(cx, "Export diagnostic report", "Exportar diagnóstico"),
                self.busy,
                |this: &mut Self, window, cx| this.export_logs(window, cx),
                cx,
            ));
        let connecting = self
            .global_connection
            .as_ref()
            .is_some_and(|panel| panel.read(cx).busy());
        let global = section(cx, "Global".into())
            .child(button(
                "settings-global-advanced",
                tr(cx, "Advanced connection settings", "Conexión avanzada"),
                self.busy || connecting,
                |this: &mut Self, _, cx| this.toggle_global_connection(cx),
                cx,
            ))
            .children(self.global_connection.clone());
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(folders)
            .child(console)
            .child(catalog)
            .child(self.renderer_options(compact, cx))
            .child(self.storage(compact, cx))
            .child(logs)
            .child(global)
    }
}

impl Settings {
    /// Settings → Advanced → Drawing: who draws and how many frames, in the
    /// same label + dropdown rows as the instance library.
    fn renderer_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let mut drawing = section(cx, tr(cx, "Drawing", "Dibujo de las ventanas"));
        let labels = [
            tr(cx, "Draw with", "Dibujar con"),
            tr(cx, "Frames", "Fotogramas"),
            tr(cx, "Animations", "Animaciones"),
        ];
        let column =
            crate::ui::typography::label_column(cx, labels.iter().map(|l| l.as_ref()), 100.);
        for (index, select) in self.drawing_selects.iter().enumerate() {
            let label = labels[index].clone();
            drawing = drawing.child(
                div()
                    .flex()
                    .gap_2()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(div().w(column).flex_shrink_0().child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(move || format!("drawing-select-{index}"))
                            .child(select.clone()),
                    ),
            );
        }
        if drawing_pending(&self.draft) {
            drawing = drawing.child(
                div()
                    .debug_selector(|| "drawing-restart".into())
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(theme::palette(cx).warning))
                    .child(tr(
                        cx,
                        "Restart the launcher to use this choice.",
                        "Reinicia el launcher para usar esta elección.",
                    )),
            );
        }
        drawing.child(note(cx,
            "Automatic uses the graphics card, or the processor when the card is integrated (those take their memory from RAM). Processor uses about 40 MiB less memory and more CPU while something moves; fewer frames per second reduce that. Both apply when the launcher starts again. Automatic animations are off when the processor draws or when the system has its animation effects off; loading bars keep moving.",
            "Automático usa la tarjeta gráfica, o el procesador si es integrada (esas toman su memoria de la RAM). Procesador usa unos 40 MiB menos de memoria y más CPU cuando algo se mueve; menos fotogramas lo reducen. Ambos se aplican al volver a abrir el launcher. Las animaciones en Automático se desactivan cuando dibuja el procesador o si el sistema tiene desactivados sus efectos de animación; las barras de carga siguen moviéndose."))
    }
}

fn folder_label(index: usize, cx: &gpui::App) -> SharedString {
    match index {
        0 => tr(cx, "Instances", "Instancias"),
        1 => "Mods".into(),
        2 => tr(cx, "Icons", "Iconos"),
        3 => tr(cx, "Automatic Java download", "Descarga automática Java"),
        4 => "Skins".into(),
        _ => tr(cx, "Downloads", "Descargas"),
    }
}
impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        if self.page == Page::Accounts && self.accounts.is_none() {
            let store = noxmera_core::accounts::AccountStore::new(
                noxmera_core::LauncherPaths::new(self.root.clone()),
            );
            let runtime = self.account_runtime.clone();
            let accounts = cx.new(|cx| crate::accounts::Accounts::new(store, runtime, cx));
            self.use_accounts(accounts, cx);
        }
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let locked = self.java_manager.read(cx).downloader_open() || self.theme_dialog.is_some();
        if let Some(editor) = &self.custom_editor {
            editor.update(cx, |editor, cx| {
                editor.set_disabled(self.busy || locked, cx)
            });
        }
        let compact = window.bounds().size.width < px(800.);
        for select in [
            &self.theme_select,
            &self.icon_select,
            &self.logo_select,
            &self.language_select,
            &self.font_select,
            &self.cat_select,
        ]
        .into_iter()
        .chain(&self.library_selects)
        .chain(&self.drawing_selects)
        .chain(&self.interface_fonts)
        {
            select.update(cx, |select, cx| select.set_disabled(self.busy, cx));
        }
        self.cat_scale_select.update(cx, |select, cx| {
            select.set_disabled(self.busy || !self.draft.cat.enabled, cx)
        });
        let mut sidebar = div()
            .id("settings-pages")
            .track_focus(&self.page_focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.page_key(event, window, cx)
            }))
            .w(px(crate::ui::typography::grow(164.)))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .bg(rgb(p.panel))
            .border_r_1()
            .border_color(rgb(p.border))
            .when(!crate::platform::OWN_TITLEBAR, |sidebar| {
                sidebar.child(
                    div()
                        .px_3()
                        .py_3()
                        .text_size(crate::ui::typography::lg())
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(tr(cx, "Settings", "Ajustes")),
                )
            });
        for (index, page) in Self::PAGES.into_iter().enumerate() {
            sidebar = sidebar.child(
                crate::ui::button::menu_entry(
                    ("settings-page", index),
                    page.label(cx),
                    locked,
                    self.page == page,
                    move |this, window, cx| {
                        this.show_page(page, window, cx);
                    },
                    cx,
                )
                .w_full()
                .border_0()
                .py_2()
                .tab_stop(false)
                .when(self.page_ring(page, window), |entry| {
                    entry.border_2().border_color(rgb(p.focus))
                }),
            );
        }
        let body = match self.page {
            Page::General => self.general(cx),
            Page::Advanced => self.advanced(compact, cx),
            Page::Appearance => self.appearance(compact, window, cx),
            Page::Minecraft => self.minecraft(cx),
            Page::Imports => self.imports(cx),
            Page::Java if self.java_page == JavaPage::General => self.java(cx),
            Page::Java => {
                let protected = self
                    .draft
                    .java
                    .executable
                    .as_ref()
                    .map(|_| PathBuf::from(self.game_inputs[5].read(cx).value()));
                self.java_manager
                    .update(cx, |manager, _| manager.protect(protected));
                div().size_full().min_h_0().child(self.java_manager.clone())
            }
            Page::Accounts => div()
                .min_w_0()
                .w_full()
                .child(self.accounts.as_ref().unwrap().clone()),
        };
        let tab = usize::from(self.page == Page::Java && self.java_page != JavaPage::General);
        let body = crate::ui::motion::page(
            ("page-opening", self.page as usize * 2 + tab),
            rgb(if self.page == Page::Java {
                p.panel
            } else {
                p.background
            }),
            body,
            cx,
        );
        let mut footer = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .p_4()
            .border_t_1()
            .border_color(rgb(p.border));
        if let Some(message) = &self.message {
            footer = footer.child(crate::ui::motion::notice(
                message,
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(if self.error { p.danger } else { p.action }))
                    .child(crate::i18n::shown(cx, &message)),
                cx,
            ));
        }
        let dirty = self.has_changes(cx);
        let immediate = self.page == Page::Accounts
            || (self.page == Page::Java && self.java_page == JavaPage::Installations);
        if immediate && !dirty {
            footer = footer.child(div().flex().justify_end().child(button(
                "settings-close",
                tr(cx, "Close", "Cerrar"),
                self.busy || locked,
                |_, window, _| window.remove_window(),
                cx,
            )));
        } else {
            if immediate {
                footer = footer.child(note(
                    cx,
                    "There are unsaved launcher settings from other pages.",
                    "Hay ajustes del launcher sin guardar de otras pestañas.",
                ));
            }
            footer = footer.child(
                crate::ui::zone::zone(div(), &self.footer_focus)
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button(
                        "settings-ok",
                        "OK",
                        self.busy || locked,
                        |this, window, cx| this.apply(true, window, cx),
                        cx,
                    ))
                    .child(button(
                        "settings-cancel",
                        tr(cx, "Cancel", "Cancelar"),
                        self.busy || locked,
                        |_, window, _| window.remove_window(),
                        cx,
                    ))
                    .child(button(
                        "settings-apply",
                        tr(cx, "Apply", "Aplicar"),
                        self.busy || locked || !dirty,
                        |this, window, cx| this.apply(false, window, cx),
                        cx,
                    )),
            );
        }
        div()
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::BODY_SIZE,
            ))
            .text_color(rgb(p.text))
            .bg(rgb(p.background))
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                if this.theme_dialog.is_some() {
                    this.cancel_theme_name(window, cx);
                } else if this.java_manager.read(cx).downloader_open() {
                    this.java_manager
                        .update(cx, |manager, cx| manager.focus_download(cx));
                } else {
                    window.remove_window();
                }
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, _, _, cx| {
                if this.java_manager.read(cx).downloader_open() {
                    this.java_manager
                        .update(cx, |manager, cx| manager.focus_download(cx));
                    cx.stop_propagation();
                }
            }))
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && !this.busy
                    && !this.java_manager.read(cx).downloader_open()
                {
                    if this.theme_dialog.is_some() {
                        this.cancel_theme_name(window, cx);
                    } else {
                        window.remove_window();
                    }
                    cx.stop_propagation();
                }
            }))
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .when(!crate::platform::OWN_TITLEBAR, |view| {
                        view.child(
                            div()
                                .flex_shrink_0()
                                .p_5()
                                .pb_3()
                                .text_size(crate::ui::typography::xl())
                                .child(self.page.label(cx)),
                        )
                    })
                    .child({
                        // Every option of the page is one zone: Tab skips to the
                        // buttons, the arrows go from control to control.
                        let scroll = crate::ui::zone::scrolling(
                            div().id("settings-content-scroll"),
                            &self.content_focus,
                            &self.scroll,
                        )
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .with_tracked_scrollbars(&self.scroll)
                        .when(
                            self.page == Page::Java && self.java_page == JavaPage::Installations,
                            |body| body.overflow_y_hidden(),
                        )
                        .child(body);
                        if self.page == Page::Java {
                            let scroll = crate::ui::zone::back_to(scroll, &self.java_tabs_focus);
                            let pages = [JavaPage::General, JavaPage::Installations];
                            let ring = crate::ui::keyboard_focused(&self.java_tabs_focus, window);
                            let tabs = crate::ui::panels::tab_keys(
                                crate::ui::panels::tab_strip(cx),
                                &self.java_tabs_focus,
                                pages
                                    .iter()
                                    .position(|page| *page == self.java_page)
                                    .unwrap_or(0),
                                pages.len(),
                                move |this: &mut Self, index, _, cx| {
                                    if !this.busy {
                                        this.java_page = pages[index];
                                        this.scroll = ScrollHandle::new();
                                    }
                                    cx.notify();
                                },
                                cx,
                            )
                            .children(
                                [
                                    (JavaPage::General, tr(cx, "General", "General")),
                                    (
                                        JavaPage::Installations,
                                        tr(cx, "Installations", "Instalaciones"),
                                    ),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(index, (page, label))| {
                                    let tab = crate::ui::panels::tab(
                                        ("settings-java-page", index),
                                        label,
                                        self.java_page == page,
                                        locked,
                                        move |this, _, cx| {
                                            this.java_page = page;
                                            this.scroll = ScrollHandle::new();
                                            cx.notify();
                                        },
                                        cx,
                                    )
                                    .when(index > 0, |tab| tab.ml(px(-1.)));
                                    crate::ui::panels::tab_ring(
                                        tab,
                                        self.java_page == page,
                                        ring,
                                        cx,
                                    )
                                }),
                            );
                            div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .px_5()
                                .pb_5()
                                .when(crate::platform::OWN_TITLEBAR, |view| view.pt_5())
                                .child(tabs)
                                .child(
                                    crate::ui::panels::tab_panel(cx)
                                        .flex()
                                        .flex_col()
                                        .child(scroll.p_4()),
                                )
                                .into_any_element()
                        } else {
                            scroll
                                .px_5()
                                .pb_5()
                                .when(crate::platform::OWN_TITLEBAR, |body| body.pt_5())
                                .into_any_element()
                        }
                    })
                    .child(footer),
            )
            .when(locked && self.theme_dialog.is_none(), |view| {
                view.child(crate::ui::panels::modal_blocker(
                    |this: &mut Self, _, cx| {
                        this.java_manager
                            .update(cx, |manager, cx| manager.focus_download(cx));
                    },
                    cx,
                ))
            })
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(theme_dialog, theme_leaving),
                cx,
                |this, cx| this.theme_name_dialog(window, cx),
            ))
            .map(|body| {
                crate::platform::window_frame(
                    self.page.label(cx),
                    Some((
                        tr(cx, "Settings", "Ajustes"),
                        crate::ui::typography::grow(164.),
                    )),
                    body,
                    window,
                    cx,
                )
            })
    }
}

/// Accessible names of the drawing dropdowns, in `drawing_selects` order.
const DRAWING_OPTIONS: [&str; 3] = ["Draw with", "Frames per second", "Animations"];
fn drawing_items(index: usize, cx: &gpui::App) -> Vec<OptionItem> {
    use noxmera_core::launcher_settings::{Animations, FRAME_CAPS, Renderer};
    if index == 2 {
        return [
            (Animations::Auto, tr(cx, "Automatic", "Automático")),
            (Animations::On, tr(cx, "On", "Activadas")),
            (Animations::Off, tr(cx, "Off", "Desactivadas")),
        ]
        .into_iter()
        .map(|(choice, label)| OptionItem::new(choice.key().into(), label.into()))
        .collect();
    }
    if index == 0 {
        return [
            (Renderer::Auto, tr(cx, "Automatic", "Automático")),
            (Renderer::Gpu, tr(cx, "Graphics card", "Tarjeta gráfica")),
            (
                Renderer::Cpu,
                tr(cx, "Processor (less memory)", "Procesador (menos memoria)"),
            ),
        ]
        .into_iter()
        .map(|(renderer, label)| OptionItem::new(renderer.key().into(), label.into()))
        .collect();
    }
    FRAME_CAPS
        .into_iter()
        .map(|fps| {
            let label = if fps == 0 {
                tr(cx, "Screen refresh rate", "Frecuencia de la pantalla").into()
            } else {
                format!("{fps} fps")
            };
            OptionItem::new(fps.to_string(), label)
        })
        .collect()
}
fn drawing_key(index: usize, settings: &LauncherSettings) -> String {
    match index {
        0 => settings.renderer.key().into(),
        2 => settings.animations.key().into(),
        _ => settings.max_fps.to_string(),
    }
}
fn set_drawing(settings: &mut LauncherSettings, index: usize, value: &str) {
    use noxmera_core::launcher_settings::{Animations, FRAME_CAPS, Renderer};
    match index {
        0 => {
            settings.renderer = match value {
                "gpu" => Renderer::Gpu,
                "cpu" => Renderer::Cpu,
                _ => Renderer::Auto,
            }
        }
        2 => {
            settings.animations = match value {
                "on" => Animations::On,
                "off" => Animations::Off,
                _ => Animations::Auto,
            }
        }
        _ => {
            if let Some(fps) = value.parse().ok().filter(|fps| FRAME_CAPS.contains(fps)) {
                settings.max_fps = fps;
            }
        }
    }
}

/// The drawing chosen differs from the one this launcher started with (`main.rs`
/// passes it to the renderer in the environment, read once).
fn drawing_pending(settings: &LauncherSettings) -> bool {
    let running =
        |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.to_owned());
    running("NOXMERA_RENDERER", "auto") != settings.renderer.key()
        || running("NOXMERA_MAX_FPS", "0") != settings.max_fps.to_string()
}
