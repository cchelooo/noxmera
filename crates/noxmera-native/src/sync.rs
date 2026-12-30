//! Native shared Minecraft settings windows; no game or web runtime is kept alive here.
use crate::ui::key_capture::{UNBOUND, key_label, keyboard_key};
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, checkbox, control},
    ui::input::TextInput,
    ui::select::{OptionItem, Select, Selection},
};
use gpui::{
    Context, Entity, FocusHandle, Render, Task, UniformListScrollHandle, Window, WindowHandle, div,
    prelude::*, px, rgb,
};
use noxmera_core::{
    LauncherPaths,
    minecraft_settings::{Category, DEFINITIONS, Definition, Kind, SettingsStore, SharedSettings},
};
pub(crate) mod extras;
/// Rows, footer and save button shared by the Sync windows.
pub(crate) mod layout;
pub(crate) mod litematica;
pub(crate) mod live;
pub(crate) mod recipe;
pub(crate) mod sodium_mods;
mod transfer;
pub(crate) mod xaero;

pub struct SyncPanel {
    focus: FocusHandle,
    /// The list of settings windows (`zone`).
    list_focus: FocusHandle,
    paths: LauncherPaths,
    game: noxmera_core::game::GameLauncher,
    settings: Option<WindowHandle<MinecraftSettings>>,
    sodium_mods: Option<WindowHandle<crate::sync::sodium_mods::SodiumModsSettings>>,
    xaero: Option<WindowHandle<crate::sync::xaero::XaeroSettings>>,
    litematica: Option<WindowHandle<crate::sync::litematica::LitematicaSettings>>,
    extras: Option<WindowHandle<crate::sync::extras::ExtrasSettings>>,
    recipes: std::collections::HashMap<
        noxmera_core::recipe_settings::Component,
        WindowHandle<crate::sync::recipe::RecipeSettings>,
    >,
    error: Option<String>,
    transfer: transfer::Transfer,
}
impl SyncPanel {
    pub fn new(
        paths: LauncherPaths,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let transfer = transfer::Transfer::new(cx);
        Self {
            focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            paths,
            game,
            settings: None,
            sodium_mods: None,
            xaero: None,
            litematica: None,
            extras: None,
            recipes: Default::default(),
            error: None,
            transfer,
        }
    }
}

fn options(title: &str, width: f32, height: f32, cx: &gpui::App) -> gpui::WindowOptions {
    gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
            None,
            gpui::size(px(width), px(height)),
            cx,
        ))),
        window_min_size: Some(gpui::size(px(width.min(560.0)), px(height.min(400.0)))),
        titlebar: Some(gpui::TitlebarOptions {
            appears_transparent: crate::platform::OWN_TITLEBAR,
            title: Some(title.to_owned().into()),
            ..Default::default()
        }),
        app_id: Some("com.noxmera.native".into()),
        ..Default::default()
    }
}
impl Render for SyncPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if self.transfer_active() {
            self.focus_transfer(window, cx);
        } else if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let body = div()
            .id("sync-window")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .with_scrollbars()
            .flex()
            .flex_col()
            .gap_4()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.text))
            .font_family(crate::ui::typography::body(cx))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .when(!crate::platform::OWN_TITLEBAR, |body| {
                body.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::text(cx, "Sync")),
                )
            })
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::localized_format!(
                        cx,
                        "Share settings with existing and future instances.",
                        "Comparte ajustes con instancias existentes y futuras."
                    )),
            )
            .child(
                // The settings windows: one Tab, ↑↓ between them.
                crate::ui::zone::zone(div(), &self.list_focus)
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        button(
                            "minecraft-settings",
                            crate::i18n::text(cx, "Minecraft Settings"),
                            false,
                            |this, _, cx| {
                                if let Some(handle) = this.settings
                                    && handle
                                        .update(cx, |_, window, _| window.activate_window())
                                        .is_ok()
                                {
                                    return;
                                }
                                let store = SettingsStore::new(this.paths.clone());
                                let game = this.game.clone();
                                let title = crate::i18n::text(cx, "Minecraft Settings");
                                let window_options = options(
                                    &title,
                                    crate::sync::layout::WINDOW_SIZE.0,
                                    crate::sync::layout::WINDOW_SIZE.1,
                                    cx,
                                );
                                crate::window_state::open_in(
                                    "minecraft-settings",
                                    cx,
                                    window_options,
                                    move |window, cx| {
                                        crate::platform::configure_window(window);
                                        let view =
                                            cx.new(|cx| MinecraftSettings::new(store, game, cx));
                                        view.read(cx).focus.clone().focus(window, cx);
                                        view
                                    },
                                    move |this, result, cx| {
                                        match result {
                                            Ok(handle) => this.settings = Some(handle),
                                            Err(e) => this.error = Some(e.to_string()),
                                        }
                                        cx.notify();
                                    },
                                );
                            },
                            cx,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        button(
                            "sodium-mods-settings",
                            crate::i18n::text(cx, "Sodium Mods Settings"),
                            false,
                            |this, _, cx| {
                                if let Some(handle) = this.sodium_mods
                                    && handle
                                        .update(cx, |_, window, _| window.activate_window())
                                        .is_ok()
                                {
                                    return;
                                }
                                let paths = this.paths.clone();
                                let game = this.game.clone();
                                let sodium_options = options(
                                    &crate::i18n::text(cx, "Sodium Mods Settings"),
                                    crate::sync::layout::WINDOW_SIZE.0,
                                    crate::sync::layout::WINDOW_SIZE.1,
                                    cx,
                                );
                                crate::window_state::open_in(
                                    "sodium-mods-settings",
                                    cx,
                                    sodium_options,
                                    move |window, cx| {
                                        crate::platform::configure_window(window);
                                        cx.new(|cx| {
                                            crate::sync::sodium_mods::SodiumModsSettings::new(
                                                paths, game, cx,
                                            )
                                        })
                                    },
                                    move |this, result, cx| {
                                        match result {
                                            Ok(handle) => this.sodium_mods = Some(handle),
                                            Err(e) => this.error = Some(e.to_string()),
                                        }
                                        cx.notify();
                                    },
                                );
                            },
                            cx,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        button(
                            "xaero-settings",
                            crate::i18n::text(cx, "Xaero's Settings"),
                            false,
                            |this, _, cx| {
                                if let Some(handle) = this.xaero
                                    && handle
                                        .update(cx, |_, window, _| window.activate_window())
                                        .is_ok()
                                {
                                    return;
                                }
                                let paths = this.paths.clone();
                                let game = this.game.clone();
                                let window_options = options(
                                    &crate::i18n::text(cx, "Xaero's Settings"),
                                    crate::sync::layout::WINDOW_SIZE.0,
                                    crate::sync::layout::WINDOW_SIZE.1,
                                    cx,
                                );
                                crate::window_state::open_in(
                                    "xaero-settings",
                                    cx,
                                    window_options,
                                    move |window, cx| {
                                        crate::platform::configure_window(window);
                                        cx.new(|cx| {
                                            crate::sync::xaero::XaeroSettings::new(paths, game, cx)
                                        })
                                    },
                                    move |this, result, cx| {
                                        match result {
                                            Ok(handle) => this.xaero = Some(handle),
                                            Err(e) => this.error = Some(e.to_string()),
                                        }
                                        cx.notify();
                                    },
                                );
                            },
                            cx,
                        )
                        .flex_shrink_0(),
                    )
                    .children(
                        noxmera_core::recipe_settings::Component::ALL
                            .into_iter()
                            .map(|component| {
                                let (role, title) = match component {
                                    noxmera_core::recipe_settings::Component::Jei => {
                                        ("jei-settings", "JEI Settings")
                                    }
                                    noxmera_core::recipe_settings::Component::Rei => {
                                        ("rei-settings", "REI Settings")
                                    }
                                    noxmera_core::recipe_settings::Component::Emi => {
                                        ("emi-settings", "EMI Settings")
                                    }
                                };
                                button(
                                    role,
                                    crate::i18n::text(cx, title),
                                    false,
                                    move |this, _, cx| {
                                        if let Some(handle) = this.recipes.get(&component)
                                            && handle
                                                .update(cx, |_, window, _| window.activate_window())
                                                .is_ok()
                                        {
                                            return;
                                        }
                                        let paths = this.paths.clone();
                                        let game = this.game.clone();
                                        let window_options = options(
                                            &crate::i18n::text(cx, title),
                                            crate::sync::layout::WINDOW_SIZE.0,
                                            crate::sync::layout::WINDOW_SIZE.1,
                                            cx,
                                        );
                                        crate::window_state::open_in(
                                            role,
                                            cx,
                                            window_options,
                                            move |window, cx| {
                                                crate::platform::configure_window(window);
                                                cx.new(|cx| {
                                                    crate::sync::recipe::RecipeSettings::new(
                                                        paths, game, component, cx,
                                                    )
                                                })
                                            },
                                            move |this, result, cx| {
                                                match result {
                                                    Ok(handle) => {
                                                        this.recipes.insert(component, handle);
                                                    }
                                                    Err(error) => {
                                                        this.error =
                                                            Some(crate::i18n::message(cx, &error))
                                                    }
                                                }
                                                cx.notify();
                                            },
                                        );
                                    },
                                    cx,
                                )
                                .flex_shrink_0()
                            }),
                    )
                    .child(
                        button(
                            "litematica-settings",
                            crate::i18n::text(cx, "Litematica Settings"),
                            false,
                            |this, _, cx| {
                                if let Some(handle) = this.litematica
                                    && handle
                                        .update(cx, |_, window, _| window.activate_window())
                                        .is_ok()
                                {
                                    return;
                                }
                                let paths = this.paths.clone();
                                let game = this.game.clone();
                                let window_options = options(
                                    &crate::i18n::text(cx, "Litematica Settings"),
                                    crate::sync::layout::WINDOW_SIZE.0,
                                    crate::sync::layout::WINDOW_SIZE.1,
                                    cx,
                                );
                                crate::window_state::open_in(
                                    "litematica-settings",
                                    cx,
                                    window_options,
                                    move |window, cx| {
                                        crate::platform::configure_window(window);
                                        cx.new(|cx| {
                                            crate::sync::litematica::LitematicaSettings::new(
                                                paths, game, cx,
                                            )
                                        })
                                    },
                                    move |this, result, cx| {
                                        match result {
                                            Ok(handle) => this.litematica = Some(handle),
                                            Err(e) => this.error = Some(e.to_string()),
                                        }
                                        cx.notify();
                                    },
                                );
                            },
                            cx,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        button(
                            "extras-settings",
                            crate::i18n::text(cx, "Extras Settings"),
                            false,
                            |this, _, cx| {
                                if let Some(handle) = this.extras
                                    && handle
                                        .update(cx, |_, window, _| window.activate_window())
                                        .is_ok()
                                {
                                    return;
                                }
                                let paths = this.paths.clone();
                                let game = this.game.clone();
                                let window_options = options(
                                    &crate::i18n::text(cx, "Extras Settings"),
                                    crate::sync::layout::WINDOW_SIZE.0,
                                    crate::sync::layout::WINDOW_SIZE.1,
                                    cx,
                                );
                                crate::window_state::open_in(
                                    "extras-settings",
                                    cx,
                                    window_options,
                                    move |window, cx| {
                                        crate::platform::configure_window(window);
                                        cx.new(|cx| {
                                            crate::sync::extras::ExtrasSettings::new(
                                                paths, game, cx,
                                            )
                                        })
                                    },
                                    move |this, result, cx| {
                                        match result {
                                            Ok(handle) => this.extras = Some(handle),
                                            Err(e) => this.error = Some(e.to_string()),
                                        }
                                        cx.notify();
                                    },
                                );
                            },
                            cx,
                        )
                        .flex_shrink_0(),
                    ),
            )
            .child(self.transfer_footer(cx))
            .children(self.error.clone().map(|error| {
                div()
                    .text_size(crate::ui::typography::sm())
                    .child(crate::i18n::shown(cx, &error))
            }));
        div()
            .size_full()
            .relative()
            .child(body)
            .children(crate::ui::closing::draw(
                self,
                transfer::Transfer::SLOT,
                cx,
                |this, cx| this.transfer_modal(cx),
            ))
    }
}

struct Field {
    key: String,
    label: String,
    category: Category,
    kind: Kind,
    input: Option<Entity<TextInput>>,
    /// Vanilla keybind metadata (names, default, first version).
    keybind: Option<&'static noxmera_core::minecraft_settings::Keybind>,
    /// A group title row of the Keybinds tab, like the game's Key Binds screen.
    header: bool,
}
pub struct MinecraftSettings {
    focus: FocusHandle,
    /// Keyboard zones: the options on top, the tabs, the list and the footer's buttons.
    zones: crate::sync::layout::Zones,
    live: Entity<live::LiveToggle>,
    store: SettingsStore,
    /// Shared command history (live Sync settings), saved with the profile.
    command_history: bool,
    game: noxmera_core::game::GameLauncher,
    apply_existing: bool,
    apply_progress: Option<noxmera_core::minecraft_settings::ApplyProgress>,
    progress_leaving: crate::ui::closing::Closing<noxmera_core::minecraft_settings::ApplyProgress>,
    profile: SharedSettings,
    fields: Vec<Field>,
    language: Entity<Select>,
    _language_subscription: gpui::Subscription,
    category: Category,
    rows: Vec<usize>,
    scroll: UniformListScrollHandle,
    busy: bool,
    message: Option<String>,
    recording: Option<String>,
    recording_leaving: crate::ui::closing::Closing<String>,
    capture_task: Option<Task<()>>,
    modifiers: gpui::Modifiers,
    capslock: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    native_capture: Option<crate::ui::key_capture::Capture>,
    cancel_area: crate::ui::key_capture::CancelArea,
    task: Option<Task<()>>,
    restore_focus: bool,
    /// Exclusive fullscreen: the primary monitor's modes, read when the window opens.
    display_modes: Vec<crate::platform::display::DisplayMode>,
    resolution: crate::ui::step_slider::StepSlider,
}
impl MinecraftSettings {
    fn new(
        store: SettingsStore,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let language =
            cx.new(|cx| Select::with_search("Minecraft language", "Search languages…", cx));
        let subscription = cx.subscribe(&language, |this, _, selection: &Selection, cx| {
            if !this.busy {
                this.profile
                    .values
                    .insert("lang".into(), selection.0.clone());
                cx.notify();
            }
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            zones: crate::sync::layout::Zones::new(cx),
            live: cx.new(|_| {
                live::LiveToggle::new(
                    store.paths().clone(),
                    noxmera_core::sync_transfer::Component::Minecraft,
                )
            }),
            command_history: noxmera_core::live_sync::Settings::load(store.paths())
                .map(|s| s.command_history)
                .unwrap_or(false),
            store,
            game,
            apply_existing: false,
            apply_progress: None,
            progress_leaving: Default::default(),
            profile: SharedSettings::default(),
            fields: Vec::new(),
            language,
            _language_subscription: subscription,
            category: Category::Controls,
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            busy: false,
            message: None,
            recording: None,
            recording_leaving: Default::default(),
            capture_task: None,
            modifiers: Default::default(),
            capslock: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            native_capture: None,
            cancel_area: Default::default(),
            task: None,
            restore_focus: false,
            display_modes: crate::platform::display::modes(),
            resolution: crate::ui::step_slider::StepSlider::new(cx),
        };
        this.set_profile(SharedSettings::default(), cx);
        let store = this.store.clone();
        this.job(
            move || store.load(),
            |this, profile, cx| {
                if let Some(profile) = profile {
                    this.set_profile(profile, cx);
                }
            },
            cx,
        );
        this
    }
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
        let task = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn set_profile(&mut self, mut profile: SharedSettings, cx: &mut Context<Self>) {
        // Fill absent fields for older profiles without dropping imported mod keybinds.
        for field in DEFINITIONS {
            profile
                .values
                .entry(field.key.to_owned())
                .or_insert_with(|| field.default.to_owned());
        }
        for keybind in noxmera_core::minecraft_settings::KEYBINDS {
            profile
                .values
                .entry(keybind.key.to_owned())
                .or_insert_with(|| keybind.default.to_owned());
        }
        self.fields = DEFINITIONS
            .iter()
            .map(|field| make_field(field, &profile, cx))
            .collect();
        self.fields.extend(keybind_fields(cx));
        self.fields.push(command_history_field());
        self.language.update(cx, |select, cx| {
            select.set_items(
                noxmera_core::minecraft_settings::languages::LANGUAGES
                    .iter()
                    .map(|language| OptionItem::new(language.code.into(), language.label.into()))
                    .collect(),
                profile.values.get("lang").cloned(),
                cx,
            );
        });
        self.profile = profile;
        self.cancel_capture();
        self.filter(cx);
    }
    fn set_choice(&mut self, key: &str, value: String, cx: &mut Context<Self>) {
        if key == "graphicsPreset" {
            self.profile
                .set_graphics_preset(&value)
                .expect("known preset");
            for field in &self.fields {
                if noxmera_core::minecraft_settings::affects_preset(&field.key)
                    && let Some(input) = &field.input
                {
                    let definition = DEFINITIONS
                        .iter()
                        .find(|d| d.key == field.key)
                        .expect("known field");
                    let text = definition.display_value(&self.profile.values[&field.key]);
                    input.update(cx, |input, cx| input.set_value(&text, cx));
                }
            }
        } else {
            self.profile.values.insert(key.into(), value);
            if noxmera_core::minecraft_settings::affects_preset(key) {
                self.profile
                    .values
                    .insert("graphicsPreset".into(), "custom".into());
            }
        }
        cx.notify();
    }
    fn filter(&mut self, cx: &mut Context<Self>) {
        self.rows = self
            .fields
            .iter()
            .enumerate()
            .filter(|(_, field)| field.category == self.category)
            .map(|(index, _)| index)
            .collect();
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let mut profile = self.profile.clone();
        for field in &self.fields {
            if let Some(input) = &field.input {
                let definition = DEFINITIONS
                    .iter()
                    .find(|definition| definition.key == field.key)
                    .expect("defined numeric field");
                match definition.edit_value(&profile.values[&field.key], &input.read(cx).value()) {
                    Ok(value) => {
                        if profile.values.get(&field.key) != Some(&value)
                            && noxmera_core::minecraft_settings::affects_preset(&field.key)
                        {
                            profile
                                .values
                                .insert("graphicsPreset".into(), "custom".into());
                        }
                        profile.values.insert(field.key.clone(), value);
                    }
                    Err(error) => {
                        self.message = Some(crate::i18n::message(cx, &error));
                        cx.notify();
                        return;
                    }
                }
            }
        }
        let store = self.store.clone();
        let game = self.game.clone();
        let apply_existing = self.apply_existing;
        let history = self.command_history;
        self.busy = true;
        self.message = None;
        self.cancel_capture();
        let (sender, mut progress) =
            tokio::sync::watch::channel(noxmera_core::minecraft_settings::ApplyProgress::default());
        if apply_existing {
            self.apply_progress = Some(Default::default());
        }
        let task = cx.background_executor().spawn(async move {
            store.save(&profile)?;
            let mut live = noxmera_core::live_sync::Settings::load(store.paths())?;
            if live.command_history != history {
                live.command_history = history;
                live.save(store.paths())?;
            }
            let report = if apply_existing {
                Some(store.apply_existing(
                    &profile,
                    |name| game.reserve_modification(name),
                    |value| {
                        let _ = sender.send(value);
                    },
                )?)
            } else {
                None
            };
            Ok::<_, String>((profile, report))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while progress.changed().await.is_ok() {
                let value = progress.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        this.apply_progress = Some(value);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.apply_progress = None;
                this.apply_existing = false;
                match result {
                    Ok((profile, report)) => {
                        this.profile = profile;
                        this.message = Some(if let Some(report) = report {
                            let summary = crate::i18n::localized_format!(
                                cx,
                                "Saved. Applied to {} instances; {} skipped or failed.",
                                "Guardado. Aplicado a {} instancias; {} omitidas o con error.",
                                report.applied,
                                report.failed
                            );
                            if report.errors.is_empty() {
                                summary
                            } else {
                                format!("{}\n{}", summary, report.errors[0])
                            }
                        } else {
                            crate::i18n::text(
                                cx,
                                if this.profile.enabled {
                                    "Saved. New instances will use this profile."
                                } else {
                                    "Saved. Automatic import is disabled."
                                },
                            )
                            .to_string()
                        });
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn import_options(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, "Load options.txt")),
        });
        self.busy = true;
        self.task=Some(cx.spawn(async move|this,cx|{
            let result=chooser.await;
            let _=this.update(cx,|this,cx|{
                this.busy=false; this.restore_focus=true;
                match result {
                    Ok(Ok(Some(paths)))=>if let Some(path)=paths.into_iter().next(){
                        let store=this.store.clone();
                        this.job(move||store.import(&path),|this,profile,cx|{
                            this.set_profile(profile,cx);
                            this.message=Some(crate::i18n::text(cx,"Loaded into the editor. Save to apply to new instances.").to_string());
                        },cx);
                    },
                    Ok(Ok(None))=>{},_=>this.message=Some("Could not open options.txt".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn cancel_capture(&mut self) {
        self.recording = None;
        self.capture_task = None;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.native_capture = None;
        }
    }
    fn start_capture(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_capture();
        self.recording = Some(key);
        self.modifiers = window.modifiers();
        self.capslock = window.capslock().on;
        self.focus.focus(window, cx);
        self.cancel_area.set(None);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some((capture, receiver)) =
            crate::ui::key_capture::Capture::start(window, &self.cancel_area)
        {
            self.native_capture = Some(capture);
            self.capture_task = Some(cx.spawn(async move |this, cx| {
                if let Ok(captured) = receiver.await {
                    let _ = this.update(cx, |this, cx| match captured {
                        crate::ui::key_capture::Captured::Key(key) => this.bind(key, cx),
                        crate::ui::key_capture::Captured::Clear => this.bind(UNBOUND.into(), cx),
                        crate::ui::key_capture::Captured::Cancel => {
                            this.cancel_capture();
                            cx.notify();
                        }
                    });
                }
            }));
        }
        cx.notify();
    }
    /// A click while recording binds that mouse button, except on the Cancel link.
    fn recorded_click(&mut self, event: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        if event.button == gpui::MouseButton::Left && self.cancel_area.contains(event.position) {
            self.cancel_capture();
            cx.notify();
        } else {
            self.bind(crate::ui::key_capture::mouse_key(event.button), cx);
        }
    }
    fn bind(&mut self, value: String, cx: &mut Context<Self>) {
        if let Some(key) = self.recording.take() {
            self.profile.values.insert(key, value);
        }
        self.cancel_capture();
        cx.notify();
    }
    fn render_row(&mut self, index: usize, cx: &mut Context<Self>) -> gpui::Div {
        let field = &self.fields[index];
        if field.header {
            return crate::sync::layout::row().justify_center().child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .font_weight(gpui::FontWeight::BOLD)
                    .underline()
                    .child(field.label.clone()),
            );
        }
        let key = field.key.clone();
        let history = key == COMMAND_HISTORY;
        let value = if history {
            self.command_history.to_string()
        } else {
            self.profile.values.get(&key).cloned().unwrap_or_default()
        };
        let label = crate::i18n::text(cx, &field.label);
        let since = field.keybind.and_then(|k| k.since);
        let mut row = crate::sync::layout::row().child(if history {
            crate::sync::layout::label(label.clone())
                .id("command-history-label")
                .tooltip(crate::ui::tooltip::description(crate::i18n::text(
                    cx,
                    "The chat's recent commands (arrow up) are kept for all your instances: written before Minecraft starts and gathered when it closes, 50 at most. Commands with passwords or codes (/login, /register, /2fa…) are never kept.",
                )))
                .tooltip_show_delay(crate::ui::tooltip::DELAY)
                .into_any_element()
        } else {
            crate::sync::layout::label(label.clone()).into_any_element()
        });
        if let Some(since) = since {
            let palette = theme::palette(cx);
            row = row.child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .child(format!("{since}+")),
            );
        }
        match field.kind {
            Kind::Number { .. } => {
                row = row.child(
                    div()
                        .w(px(crate::sync::layout::CONTROL_WIDTH))
                        .flex_shrink_0()
                        .child(field.input.clone().expect("numeric input")),
                )
            }
            // Like the game: Current, then every mode of the monitor, with the chosen one
            // written beside it. A saved mode of another monitor stays as a position.
            Kind::Resolution => {
                let mut options: Vec<String> = std::iter::once(String::new())
                    .chain(self.display_modes.iter().map(|m| m.option_value()))
                    .collect();
                if !options.contains(&value) {
                    options.push(value.clone());
                }
                let index = options.iter().position(|o| o == &value).unwrap_or(0);
                let shown = if value.is_empty() {
                    crate::i18n::tr(cx, "Current", "Actual")
                } else {
                    DEFINITIONS
                        .iter()
                        .find(|d| d.key == key)
                        .map(|d| d.display_value(&value))
                        .unwrap_or_else(|| value.clone())
                };
                let count = options.len();
                let change_key = key.clone();
                row = row.child(
                    div()
                        .w(px(300.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(self.resolution.view(
                            "fullscreen-resolution",
                            label.clone(),
                            count,
                            index,
                            self.busy,
                            move |this: &mut Self, position, cx| {
                                if let Some(option) = options.get(position) {
                                    this.set_choice(&change_key, option.clone(), cx);
                                }
                            },
                            cx,
                        ))
                        .child(
                            div()
                                .debug_selector(|| "fullscreen-resolution-value".into())
                                .w(px(132.))
                                .flex_shrink_0()
                                .text_size(crate::ui::typography::sm())
                                .truncate()
                                .child(shown),
                        ),
                )
            }
            Kind::Boolean => {
                row = row.child(
                    checkbox(
                        gpui::ElementId::Name(format!("toggle-setting-{key}").into()),
                        "",
                        value == "true",
                        self.busy,
                        move |this, _, cx| {
                            if key == COMMAND_HISTORY {
                                this.command_history ^= true;
                                cx.notify();
                                return;
                            }
                            let value = this
                                .profile
                                .values
                                .get(&key)
                                .is_some_and(|value| value == "true");
                            this.set_choice(&key, (!value).to_string(), cx);
                        },
                        cx,
                    )
                    .aria_label(label)
                    .w(px(crate::sync::layout::CONTROL_WIDTH)),
                )
            }
            Kind::Choice(options) => {
                let selected = value.parse::<usize>().unwrap_or(0).min(options.len() - 1);
                row = row.child(
                    button(
                        ("choice-setting", index),
                        crate::i18n::text(cx, options[selected]),
                        self.busy,
                        move |this, _, cx| {
                            this.profile
                                .values
                                .insert(key.clone(), ((selected + 1) % options.len()).to_string());
                            cx.notify();
                        },
                        cx,
                    )
                    .w(px(crate::sync::layout::CONTROL_WIDTH)),
                );
            }
            Kind::NamedChoice(options) => {
                let selected = options.iter().position(|&(id, _)| id == value).unwrap_or(0);
                row = row.child(
                    button(
                        ("named-choice", index),
                        crate::i18n::text(cx, options[selected].1),
                        self.busy,
                        move |this, _, cx| {
                            this.set_choice(
                                &key,
                                options[(selected + 1) % options.len()].0.into(),
                                cx,
                            )
                        },
                        cx,
                    )
                    .w(px(170.0)),
                );
            }
            Kind::Language => {
                self.language
                    .update(cx, |select, cx| select.set_disabled(self.busy, cx));
                row = row.child(
                    div()
                        .w(px(320.0))
                        .flex_shrink_0()
                        .child(self.language.clone()),
                );
            }
            Kind::Key => {
                let keybind = field.keybind;
                row = row.child(
                    button(
                        ("bind-setting", index),
                        if self.recording.as_deref() == Some(key.as_str()) {
                            format!("> {} <", minecraft_key_label(&value, cx))
                        } else {
                            minecraft_key_label(&value, cx)
                        },
                        self.busy,
                        move |this, window, cx| {
                            this.start_capture(key.clone(), window, cx);
                        },
                        cx,
                    )
                    .w(px(170.0))
                    .text_ellipsis(),
                );
                if let Some(keybind) = keybind {
                    let palette = theme::palette(cx);
                    let changed = value != keybind.default;
                    row = row.child(
                        control(
                            ("reset-binding", index),
                            crate::i18n::text(cx, "Reset"),
                            self.busy,
                            move |this, _, cx| {
                                this.profile
                                    .values
                                    .insert(keybind.key.into(), keybind.default.into());
                                cx.notify();
                            },
                            cx,
                        )
                        .w(px(34.))
                        .h(px(34.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::assets::icon(
                            "icons/reset.svg",
                            16.,
                            if changed { palette.text } else { palette.muted },
                            cx,
                        )),
                    );
                }
            }
        }
        row
    }
}
fn make_field(
    definition: &Definition,
    profile: &SharedSettings,
    cx: &mut Context<MinecraftSettings>,
) -> Field {
    let input = if matches!(definition.kind, Kind::Number { .. }) {
        let value = definition.display_value(
            profile
                .values
                .get(definition.key)
                .map(String::as_str)
                .unwrap_or(definition.default),
        );
        Some(cx.new(|cx| {
            let prompt = if matches!(definition.kind, Kind::Resolution) {
                "Current / 1920×1080 @ 60 Hz"
            } else {
                definition.label
            };
            let mut input = TextInput::new(prompt, 32, cx);
            input.set_value(&value, cx);
            input
        }))
    } else {
        None
    };
    Field {
        key: definition.key.to_owned(),
        label: definition.label.to_owned(),
        category: definition.category,
        kind: definition.kind,
        input,
        keybind: None,
        header: false,
    }
}
/// Keybinds as the game lists them: its groups in order, explicit order then
/// name inside each (in the interface language). Mods without their own Sync follow
/// in the Extras window; Xaero and JEI keys belong to their adapters.
fn keybind_fields(cx: &gpui::App) -> Vec<Field> {
    use noxmera_core::minecraft_settings::{GROUPS, KEYBINDS};
    let english = crate::i18n::is_english(cx);
    let header = |key: &str, label: &str| Field {
        key: key.into(),
        label: label.into(),
        category: Category::Keybinds,
        kind: Kind::Key,
        input: None,
        keybind: None,
        header: true,
    };
    let mut fields = Vec::new();
    for (group, en, es) in GROUPS {
        fields.push(header(&format!("#{group}"), if english { en } else { es }));
        let mut keys: Vec<_> = KEYBINDS.iter().filter(|k| k.group == *group).collect();
        keys.sort_by_cached_key(|k| {
            let label = if english { k.english } else { k.spanish };
            (k.order, label.to_lowercase())
        });
        fields.extend(keys.into_iter().map(|k| Field {
            key: k.key.into(),
            label: if english { k.english } else { k.spanish }.into(),
            category: Category::Keybinds,
            kind: Kind::Key,
            input: None,
            keybind: Some(k),
            header: false,
        }));
    }
    fields
}
/// Accessibility row for the shared command history (`live_sync::Settings`, not options.txt).
const COMMAND_HISTORY: &str = "#command-history";
fn command_history_field() -> Field {
    Field {
        key: COMMAND_HISTORY.into(),
        label: "Share command history between instances".into(),
        category: Category::Accessibility,
        kind: Kind::Boolean,
        input: None,
        keybind: None,
        header: false,
    }
}
/// A key as the game names it (`Left Shift`, `Button 4`, `Not Bound`).
pub(crate) fn minecraft_key_label(value: &str, cx: &gpui::App) -> String {
    use noxmera_core::minecraft_settings::{KEY_NAMES, MOUSE_BUTTON};
    let english = crate::i18n::is_english(cx);
    if let Some((_, en, es)) = KEY_NAMES.iter().find(|(key, _, _)| *key == value) {
        return if english { en } else { es }.to_string();
    }
    if let Some(number) = value
        .strip_prefix("key.mouse.")
        .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
    {
        let pattern = if english {
            MOUSE_BUTTON.0
        } else {
            MOUSE_BUTTON.1
        };
        return pattern.replace("%s", number);
    }
    key_label(value, cx)
}
impl Render for MinecraftSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if self.restore_focus || window.focused(cx).is_none() {
            self.focus.focus(window, cx);
            self.restore_focus = false;
        }
        let mut root = crate::sync::layout::body("minecraft-settings-window", &self.focus, cx)
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                if !this.busy {
                    window.remove_window();
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusNext, window, cx| {
                if this.recording.is_some() {
                    this.bind("key.keyboard.tab".into(), cx);
                    cx.stop_propagation();
                } else {
                    crate::ui::zone::focus_next(window, cx);
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPrevious, window, cx| {
                if this.recording.is_some() {
                    this.bind("key.keyboard.tab".into(), cx);
                    cx.stop_propagation();
                } else {
                    crate::ui::zone::focus_previous(window, cx);
                }
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.apply_progress.is_some() {
                    cx.stop_propagation();
                    return;
                }
                if this.recording.is_none() {
                    return;
                }
                if event.keystroke.key == "escape" {
                    this.bind(UNBOUND.into(), cx);
                } else if let Some(key) = keyboard_key(&event.keystroke.key) {
                    this.bind(key, cx);
                }
                cx.stop_propagation();
            }));
        root = root
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if this.apply_progress.is_some() {
                    cx.stop_propagation();
                    return;
                }
                if this.recording.is_some() {
                    this.recorded_click(event, cx);
                    cx.stop_propagation();
                }
            }))
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui::ModifiersChangedEvent, _, cx| {
                    let previous = this.modifiers;
                    let capslock_changed = this.capslock != event.capslock.on;
                    this.modifiers = event.modifiers;
                    this.capslock = event.capslock.on;
                    if this.recording.is_none() {
                        return;
                    }
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    if this.native_capture.is_some() {
                        return;
                    }
                    // Portable fallback: GPUI exposes aggregate modifier state, not sides.
                    let modifier = if capslock_changed {
                        Some("caps.lock")
                    } else if event.shift && !previous.shift {
                        Some("left.shift")
                    } else if event.control && !previous.control {
                        Some("left.control")
                    } else if event.alt && !previous.alt {
                        Some("left.alt")
                    } else if event.platform && !previous.platform {
                        Some("left.win")
                    } else {
                        None
                    };
                    if let Some(key) = modifier {
                        this.bind(format!("key.keyboard.{key}"), cx);
                    }
                },
            ));
        let future = checkbox(
            "inherit-settings",
            crate::i18n::text(cx, "Apply to new instances"),
            self.profile.enabled,
            self.busy,
            |this, _, cx| {
                this.profile.enabled = !this.profile.enabled;
                cx.notify();
            },
            cx,
        );
        let existing = checkbox(
            "apply-existing-settings",
            crate::i18n::text(cx, "Apply to already created instances"),
            self.apply_existing,
            self.busy,
            |this, _, cx| {
                this.apply_existing = !this.apply_existing;
                cx.notify();
            },
            cx,
        );
        let options = live::options(
            live::hinted(future, live::new_hint(cx)),
            live::hinted(existing, live::existing_hint(cx)),
            self.live.clone(),
        );
        let existing_note = crate::i18n::text(
            cx,
            "On Save, applies this profile to existing instances. Running instances are skipped.",
        );
        root = root
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::text(cx, "Minecraft Settings")),
                )
            })
            .child(crate::sync::layout::header(cx))
            .child(crate::ui::zone::zone(options, &self.zones.options))
            .when(self.apply_existing, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(palette.muted))
                        .child(existing_note),
                )
            });
        let categories = [
            (Category::Controls, "Controls"),
            (Category::Keybinds, "Keybinds"),
            (Category::Sounds, "Sounds"),
            (Category::Accessibility, "Accessibility"),
            (Category::Video, "Video Settings"),
            (Category::Language, "Language"),
        ];
        let ring = self.zones.ring(window);
        let mut tabs = self.zones.tabs(
            crate::sync::layout::tab_strip(cx),
            categories
                .iter()
                .position(|(c, _)| *c == self.category)
                .unwrap_or(0),
            categories.len(),
            move |this: &mut Self, index, _, cx| {
                if !this.busy {
                    this.category = categories[index].0;
                    this.filter(cx);
                }
            },
            cx,
        );
        for (index, (category, label)) in categories.into_iter().enumerate() {
            let tab = crate::sync::layout::tab(
                ("settings-tab", index),
                crate::i18n::text(cx, label),
                self.category == category,
                self.busy,
                move |this, _, cx| {
                    this.category = category;
                    this.filter(cx);
                },
                cx,
            );
            tabs = tabs.child(crate::ui::panels::tab_ring(
                tab,
                self.category == category,
                ring,
                cx,
            ));
        }
        // In the footer, so switching tabs never moves the list up or down.
        let version_note = matches!(
            self.category,
            Category::Video | Category::Language | Category::Keybinds
        );
        let mut root = root
            .child(crate::sync::layout::tabbed(tabs, ("tab-opening", self.category as usize),
                self.zones.list(gpui::uniform_list(
                    "settings-fields",
                    self.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|row| this.render_row(this.rows[row], cx))
                            .collect()
                    }),
                )
                , &self.scroll, self.recording.is_some())
                .flex_1()
                .min_h_0()
                .px_2().border_1().border_t_0().border_color(rgb(palette.border)).bg(rgb(palette.panel)).with_tracked_scrollbars(&self.scroll), cx))
            .children(
                self.message
                    .clone()
                    .map(|message| crate::ui::motion::notice(&message, div().text_size(crate::ui::typography::sm()).child(crate::i18n::shown(cx, &message)), cx)),
            )
            .child(
                crate::sync::layout::footer()
                    .child(crate::sync::layout::footer_zone(&self.zones.footer)
                    .child(button(
                        "load-options",
                        crate::i18n::text(cx, "Load options.txt"),
                        self.busy,
                        |this, _, cx| this.import_options(cx),
                        cx,
                    ))
                    .child(button(
                        "reset-profile",
                        crate::i18n::text(cx, "Defaults"),
                        self.busy,
                        |this, _, cx| {
                            this.set_profile(SharedSettings::default(), cx);
                            this.message = None;
                        },
                        cx,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(palette.muted))
                            .when(version_note, |note| {
                                note.child(crate::i18n::text(
                                    cx,
                                    "Only compatible settings and languages are applied to each Minecraft version.",
                                ))
                            }),
                    )
                    .child(
                        crate::sync::layout::save("save-minecraft-settings", self.busy, |this, _, cx| this.save(cx), cx),
                    ),
            );
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(apply_progress, progress_leaving),
            cx,
        );
        if let Some(progress) = &self.apply_progress {
            root = root.child(crate::sync::layout::apply_progress(
                progress.completed,
                progress.total,
                &progress.instance,
                cx,
            ));
        }
        crate::ui::closing::end(self, fading);
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(recording, recording_leaving),
            cx,
        );
        if let Some(key) = &self.recording {
            let width = (f32::from(window.viewport_size().width) - 48.).min(420.);
            #[cfg(target_os = "macos")]
            if let Some(capture) = &self.native_capture {
                capture.layout(width, 176.);
            }
            let label = self
                .fields
                .iter()
                .find(|f| &f.key == key)
                .map(|f| f.label.as_str())
                .unwrap_or(key);
            root = root.child(
                crate::ui::closing::deferred(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .capture_any_mouse_down(cx.listener(
                            |this, event: &gpui::MouseDownEvent, _, cx| {
                                if this.recording.is_some() {
                                    this.recorded_click(event, cx);
                                }
                                cx.stop_propagation();
                            },
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui::panels::modal_dim(cx))
                        .child(crate::ui::motion::dialog(
                            div()
                                .w(px(width))
                                .h(px(176.))
                                .p_6()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap_4()
                                .bg(rgb(palette.panel))
                                .border_1()
                                .border_color(rgb(palette.muted))
                                .child(
                                    div()
                                        .text_size(crate::ui::typography::lg())
                                        .child(crate::i18n::text(cx, label)),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(crate::ui::typography::sm())
                                        .text_color(rgb(palette.muted))
                                        .child(crate::i18n::text(
                                            cx,
                                            "Press a key or mouse button. Esc unbinds it.",
                                        )),
                                )
                                .child(crate::ui::key_capture::cancel_link(
                                    "sync-capture-cancel",
                                    &self.cancel_area,
                                    cx,
                                )),
                            cx,
                        )),
                )
                .with_priority(20),
            );
        }
        crate::ui::closing::end(self, fading);
        crate::platform::window_frame(
            crate::i18n::text(cx, "Minecraft Settings"),
            None,
            root,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Focusable as _;
    fn setup(cx: &mut gpui::TestAppContext, root: &std::path::Path) {
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root));
            crate::ui::input::init(cx);
            cx.bind_keys([
                gpui::KeyBinding::new("tab", crate::FocusNext, None),
                gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
            ]);
        });
    }
    #[gpui::test]
    fn exclusive_fullscreen_is_a_slider_of_the_monitor_modes(cx: &mut gpui::TestAppContext) {
        use crate::platform::display::DisplayMode;
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let paths = LauncherPaths::new(root.path());
        let view = cx.open_window(gpui::size(px(700.), px(2400.)), |_, cx| {
            MinecraftSettings::new(SettingsStore::new(paths.clone()), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.display_modes = vec![
                DisplayMode {
                    width: 1280,
                    height: 720,
                    refresh: 60,
                },
                DisplayMode {
                    width: 1920,
                    height: 1080,
                    refresh: 144,
                },
            ];
            this.category = Category::Video;
            this.filter(cx);
        })
        .unwrap();
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        draw(cx);
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let track = visual.debug_bounds("fullscreen-resolution").unwrap();
        let value = |cx: &mut gpui::TestAppContext| {
            view.read_with(cx, |this, _| {
                this.profile.values["fullscreenResolution"].clone()
            })
            .unwrap()
        };
        assert_eq!(value(cx), "", "Current by default");
        visual.simulate_click(
            gpui::point(track.right() - px(2.), track.center().y),
            Default::default(),
        );
        assert_eq!(value(cx), "1920x1080@144:24");
        cx.simulate_keystrokes(view.into(), "left");
        assert_eq!(value(cx), "1280x720@60:24");
        cx.simulate_keystrokes(view.into(), "home");
        assert_eq!(value(cx), "");
        draw(cx);
        assert!(visual.debug_bounds("fullscreen-resolution-value").is_some());
    }
    #[gpui::test]
    fn command_history_is_an_accessibility_option_saved_with_the_profile(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let paths = LauncherPaths::new(root.path());
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            MinecraftSettings::new(SettingsStore::new(paths.clone()), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.category = Category::Accessibility;
            this.filter(cx);
            assert!(
                this.rows
                    .iter()
                    .any(|&i| this.fields[i].key == COMMAND_HISTORY)
            );
            assert!(!this.command_history);
            this.command_history = true;
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            noxmera_core::live_sync::Settings::load(&paths)
                .unwrap()
                .command_history
        );
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
    #[gpui::test]
    fn keybinds_follow_the_game_screen_and_reset_to_vanilla(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            MinecraftSettings::new(
                SettingsStore::new(LauncherPaths::new(root.path())),
                Default::default(),
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.category = Category::Keybinds;
            this.filter(cx);
            let labels: Vec<_> = this
                .rows
                .iter()
                .map(|&i| (this.fields[i].header, this.fields[i].label.clone()))
                .collect();
            let headers: Vec<_> = labels
                .iter()
                .filter(|(h, _)| *h)
                .map(|(_, l)| l.as_str())
                .collect();
            assert_eq!(
                headers,
                [
                    "Movement",
                    "Miscellaneous",
                    "Multiplayer",
                    "Gameplay",
                    "Inventory",
                    "Creative Mode",
                    "Spectator",
                    "Debug"
                ]
            );
            let after = |header: &str| {
                let at = labels.iter().position(|(h, l)| *h && l == header).unwrap();
                labels[at + 1].1.clone()
            };
            assert_eq!(after("Movement"), "Jump");
            assert_eq!(after("Debug"), "Toggle Overlay");
            assert_eq!(labels.last().unwrap().1, "Lightmap Texture");
            assert_eq!(
                minecraft_key_label("key.keyboard.left.shift", cx),
                "Left Shift"
            );
            assert_eq!(minecraft_key_label("key.mouse.4", cx), "Button 4");
            assert_eq!(minecraft_key_label("key.keyboard.unknown", cx), "Not Bound");
            assert_eq!(minecraft_key_label("key.keyboard.g", cx), "G");
            // Changing and resetting a binding.
            this.profile
                .values
                .insert("key_key.sneak".into(), "key.keyboard.left.control".into());
        })
        .unwrap();
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = theme::Language::Spanish);
        view.update(cx, |this, _, cx| {
            let profile = this.profile.clone();
            this.set_profile(profile, cx);
            let first = this
                .rows
                .iter()
                .map(|&i| &this.fields[i])
                .find(|f| f.header)
                .unwrap();
            assert_eq!(first.label, "Movimiento");
            assert_eq!(
                minecraft_key_label("key.keyboard.left.shift", cx),
                "Mayús izdo."
            );
            assert_eq!(
                this.profile.values["key_key.sneak"],
                "key.keyboard.left.control"
            );
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
    #[gpui::test]
    fn arrows_reach_every_numeric_field_also_offscreen_and_tab_leaves_the_list(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            MinecraftSettings::new(
                SettingsStore::new(LauncherPaths::new(root.path())),
                Default::default(),
                cx,
            )
        });
        cx.run_until_parked();
        let inputs = view
            .update(cx, |this, _, cx| {
                this.category = Category::Accessibility;
                this.filter(cx);
                this.rows
                    .iter()
                    .filter_map(|&index| this.fields[index].input.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap();
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.run_until_parked();
            // A frame as the platform delivers it: its callbacks, then the drawing.
            cx.update_window(view.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        draw(cx);
        let focused = |cx: &mut gpui::TestAppContext, input: &Entity<TextInput>| {
            view.update(cx, |_, window, cx| {
                input.read(cx).focus_handle(cx).is_focused(window)
            })
            .unwrap()
        };
        let in_list = |cx: &mut gpui::TestAppContext| {
            view.update(cx, |this, window, cx| {
                this.zones.list.contains_focused(window, cx)
            })
            .unwrap()
        };
        view.update(cx, |this, _, _| {
            let row = this
                .rows
                .iter()
                .position(|&index| this.fields[index].input.is_some());
            this.scroll
                .scroll_to_item(row.unwrap(), gpui::ScrollStrategy::Top);
        })
        .unwrap();
        draw(cx);
        view.update(cx, |_, window, cx| {
            inputs[0].read(cx).focus_handle(cx).focus(window, cx)
        })
        .unwrap();
        draw(cx);
        assert!(inputs.len() >= 6);
        // ↓ walks every control of the list in order; rows off screen scroll in.
        let mut presses = 0;
        for (row, target) in inputs.iter().enumerate().skip(1) {
            while !focused(cx, target) {
                presses += 1;
                assert!(presses < 200, "never reached input {row}");
                cx.simulate_keystrokes(view.into(), "down");
                draw(cx);
                draw(cx);
            }
        }
        for (row, target) in inputs.iter().enumerate().rev().skip(1) {
            while !focused(cx, target) {
                presses += 1;
                assert!(presses < 400, "never got back to input {row}");
                cx.simulate_keystrokes(view.into(), "up");
                draw(cx);
                draw(cx);
            }
        }
        // Tab leaves the list in one go; Esc from it goes back to the tabs.
        cx.simulate_keystrokes(view.into(), "tab");
        draw(cx);
        assert!(!in_list(cx));
        view.update(cx, |_, window, cx| {
            inputs[0].read(cx).focus_handle(cx).focus(window, cx)
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "escape");
        draw(cx);
        view.update(cx, |this, window, _| {
            assert!(this.zones.tabs.is_focused(window))
        })
        .unwrap();
    }
    #[gpui::test]
    fn escape_unbinds_and_the_cancel_link_keeps_the_key(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let paths = LauncherPaths::new(root.path());
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            MinecraftSettings::new(SettingsStore::new(paths.clone()), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            this.start_capture("key_key.jump".into(), window, cx)
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "escape");
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert!(this.recording.is_none());
            assert_eq!(this.profile.values["key_key.jump"], UNBOUND);
            this.start_capture("key_key.jump".into(), window, cx);
            this.cancel_area.set(Some(gpui::Bounds::new(
                gpui::point(px(10.), px(10.)),
                gpui::size(px(50.), px(20.)),
            )));
            let click = |x: f32| gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: gpui::point(px(x), px(20.)),
                ..Default::default()
            };
            this.recorded_click(&click(30.), cx);
            assert!(this.recording.is_none());
            assert_eq!(this.profile.values["key_key.jump"], UNBOUND);
            this.start_capture("key_key.jump".into(), window, cx);
            this.recorded_click(&click(200.), cx);
            assert_eq!(this.profile.values["key_key.jump"], "key.mouse.left");
        })
        .unwrap();
    }
    #[gpui::test]
    fn video_and_language_drafts_survive_tabs_and_save_for_inheritance(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let paths = LauncherPaths::new(root.path());
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            MinecraftSettings::new(SettingsStore::new(paths.clone()), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            this.category = Category::Video;
            this.filter(cx);
            assert!(this.rows.len() >= 30);
            // Applying a preset must not erase an unrelated numeric draft.
            this.fields[0]
                .input
                .as_ref()
                .unwrap()
                .update(cx, |input, cx| input.set_value("90", cx));
            this.set_choice("graphicsPreset", "fast".into(), cx);
            let distance = this
                .fields
                .iter()
                .find(|f| f.key == "renderDistance")
                .unwrap()
                .input
                .as_ref()
                .unwrap();
            assert_eq!(distance.read(cx).value(), "8");
            distance.update(cx, |input, cx| input.set_value("14", cx));
            this.category = Category::Language;
            this.filter(cx);
            this.language
                .update(cx, |_, cx| cx.emit(Selection("es_cl".into())));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        view.update(cx, |this, _, cx| {
            assert_eq!(this.profile.values["lang"], "es_cl");
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saved = SettingsStore::new(paths.clone()).load().unwrap().unwrap();
        assert_eq!(saved.values["fov"], "0.5");
        assert_eq!(saved.values["renderDistance"], "14");
        assert_eq!(saved.values["graphicsPreset"], "custom");
        assert_eq!(saved.values["lang"], "es_cl");
        noxmera_core::InstanceStore::new(paths.clone())
            .create(&noxmera_core::Instance::new(
                "inherited".into(),
                "26.3".into(),
            ))
            .unwrap();
        let options =
            std::fs::read_to_string(paths.instances().join("inherited/options.txt")).unwrap();
        assert!(options.contains("renderDistance:14\n"));
        assert!(options.contains("lang:es_cl\n"));
        assert!(options.contains("graphicsPreset:\"custom\"\n"));
    }
    #[gpui::test]
    fn existing_application_is_opt_in_and_resets_after_save(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let paths = LauncherPaths::new(root.path());
        noxmera_core::InstanceStore::new(paths.clone())
            .create(&noxmera_core::Instance::new(
                "existing".into(),
                "26.3".into(),
            ))
            .unwrap();
        let options = paths.instances().join("existing/options.txt");
        std::fs::write(&options, "version:5023\nfov:0.2\nrenderDistance:32\n").unwrap();
        let view = cx.open_window(gpui::size(px(760.), px(620.)), |_, cx| {
            MinecraftSettings::new(SettingsStore::new(paths), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(!this.apply_existing);
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(&options).unwrap(),
            "version:5023\nfov:0.2\nrenderDistance:32\n"
        );
        view.update(cx, |this, _, cx| {
            this.apply_existing = true;
            this.fields[0]
                .input
                .as_ref()
                .unwrap()
                .update(cx, |input, cx| input.set_value("90", cx));
            this.save(cx);
            assert!(this.busy && this.apply_progress.is_some());
        })
        .unwrap();
        cx.run_until_parked();
        let output = std::fs::read_to_string(options).unwrap();
        assert!(output.contains("fov:0.5\n"));
        assert!(output.contains("renderDistance:12\n"));
        view.update(cx, |this, _, _| {
            assert!(!this.busy && !this.apply_existing && this.apply_progress.is_none());
            assert!(this.message.as_ref().unwrap().contains("1 instances"));
        })
        .unwrap();
    }
}
