//! Native editor for the shared Xaero profile; version adaptation lives in the core.
use crate::ui::key_capture::{UNBOUND, key_label, keyboard_key};
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, checkbox},
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, Render, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, rgb,
};
use noxmera_core::{
    LauncherPaths,
    xaero_settings::{ApplyProgress, Category, DEFINITIONS, Kind, Profile, SettingsStore},
};
use std::collections::BTreeMap;

pub struct XaeroSettings {
    focus: FocusHandle,
    /// Keyboard zones (options, tabs, list, footer).
    zones: crate::sync::layout::Zones,
    live: gpui::Entity<crate::sync::live::LiveToggle>,
    recording: Option<String>,
    recording_leaving: crate::ui::closing::Closing<String>,
    capture_task: Option<Task<()>>,
    modifiers: gpui::Modifiers,
    capslock: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    native_capture: Option<crate::ui::key_capture::Capture>,
    cancel_area: crate::ui::key_capture::CancelArea,
    store: SettingsStore,
    game: noxmera_core::game::GameLauncher,
    profile: Profile,
    inputs: BTreeMap<String, Entity<TextInput>>,
    category: Category,
    scroll: UniformListScrollHandle,
    apply_existing: bool,
    progress: Option<ApplyProgress>,
    progress_leaving: crate::ui::closing::Closing<ApplyProgress>,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
}
impl XaeroSettings {
    pub fn new(
        paths: LauncherPaths,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            focus: cx.focus_handle(),
            zones: crate::sync::layout::Zones::new(cx),
            live: cx.new(|_| {
                crate::sync::live::LiveToggle::new(
                    paths.clone(),
                    noxmera_core::sync_transfer::Component::Xaero,
                )
            }),
            recording: None,
            recording_leaving: Default::default(),
            capture_task: None,
            modifiers: Default::default(),
            capslock: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            native_capture: None,
            cancel_area: Default::default(),
            store: SettingsStore::new(paths),
            game,
            profile: Profile::default(),
            inputs: BTreeMap::new(),
            category: Category::Minimap,
            scroll: UniformListScrollHandle::new(),
            apply_existing: false,
            progress: None,
            progress_leaving: Default::default(),
            busy: false,
            message: None,
            task: None,
        };
        this.set_profile(Profile::default(), cx);
        let store = this.store.clone();
        this.job(move || Ok(store.load()?.unwrap_or_default()), cx);
        this
    }
    fn set_profile(&mut self, mut profile: Profile, cx: &mut Context<Self>) {
        self.inputs.clear();
        for d in DEFINITIONS {
            let value = profile
                .values
                .entry(d.key.into())
                .or_insert_with(|| d.default.into());
            if matches!(d.kind, Kind::Number { .. } | Kind::Size) {
                self.inputs.insert(
                    d.key.into(),
                    cx.new(|cx| {
                        let mut input = TextInput::new(
                            if crate::i18n::is_english(cx) {
                                d.label
                            } else {
                                d.spanish
                            },
                            16,
                            cx,
                        );
                        input.set_value(value, cx);
                        input
                    }),
                );
            }
        }
        self.profile = profile;
        cx.notify();
    }
    fn job(
        &mut self,
        work: impl FnOnce() -> Result<Profile, String> + Send + 'static,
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
                    Ok(p) => this.set_profile(p, cx),
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let draft = match self.draft(cx) {
            Ok(p) => p,
            Err(e) => {
                self.message = Some(e);
                cx.notify();
                return;
            }
        };
        let bindings = self.category == Category::Keybinds;
        let component = self.category.component();
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(if bindings {
                crate::i18n::text(cx, "Load options.txt")
            } else {
                crate::i18n::localized_format!(
                    cx,
                    "Load {} config",
                    "Cargar configuración de {}",
                    crate::i18n::text(cx, component.label())
                )
                .into()
            }),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let store = this.store.clone();
                            this.job(
                                move || {
                                    if bindings {
                                        store.import_bindings(draft, &path)
                                    } else {
                                        store.import(draft, component, &path)
                                    }
                                },
                                cx,
                            );
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.message = Some("Could not open Xaero config".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn draft(&self, cx: &gpui::App) -> Result<Profile, String> {
        let mut profile = self.profile.clone();
        for (key, input) in &self.inputs {
            let value = input.read(cx).value().trim().to_owned();
            noxmera_core::xaero_settings::validate_value(key, &value)?;
            profile.values.insert(key.clone(), value);
        }
        profile.validate()?;
        Ok(profile)
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let profile = match self.draft(cx) {
            Ok(p) => p,
            Err(e) => {
                self.message = Some(e);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.message = None;
        let apply = self.apply_existing;
        let store = self.store.clone();
        let game = self.game.clone();
        let (sender, mut receiver) = tokio::sync::watch::channel(ApplyProgress::default());
        if apply {
            self.progress = Some(Default::default());
        }
        let task = cx.background_executor().spawn(async move {
            store.save(&profile)?;
            let report = if apply {
                Some(store.apply_existing(
                    &profile,
                    |name| game.reserve_modification(name),
                    |p| {
                        let _ = sender.send(p);
                    },
                )?)
            } else {
                None
            };
            Ok::<_, String>((profile, report))
        });
        self.task =
            Some(cx.spawn(async move |this, cx| {
                while receiver.changed().await.is_ok() {
                    let p = receiver.borrow_and_update().clone();
                    if this
                        .update(cx, |this, cx| {
                            this.progress = Some(p);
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
                this.progress = None;
                this.apply_existing = false;
                match result {
                    Ok((profile, report)) => {
                        this.profile = profile;
                        this.message = Some(if let Some(r) = report {
                            let summary = crate::i18n::localized_format!(
                                cx,
                                "Saved. Maps applied: {}; absent: {}; failed: {}.",
                                "Guardado. Mapas aplicados: {}; ausentes: {}; con error: {}.",
                                r.applied,
                                r.skipped,
                                r.failed
                            );
                            let summary = if r.settings_pending > 0 {
                                format!("{summary} {}", crate::i18n::localized_format!(cx,
                                    "Settings applied: {}; pending compatibility: {}.",
                                    "Ajustes aplicados: {}; pendientes de compatibilidad: {}.",
                                    r.settings_applied,r.settings_pending))
                            } else { summary };
                            r.errors
                                .first()
                                .map(|e| format!("{summary}\n{e}"))
                                .unwrap_or(summary)
                        } else {
                            crate::i18n::text(
                                cx,
                                "Saved. Future inheritance follows the checkbox above.",
                            )
                            .to_string()
                        });
                    }
                    Err(e) => this.message = Some(e),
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
    fn row(&mut self, index: usize, cx: &mut Context<Self>) -> gpui::Div {
        let d = &DEFINITIONS[index];
        let value = self
            .profile
            .values
            .get(d.key)
            .map(String::as_str)
            .unwrap_or(d.default);
        let mut row =
            crate::sync::layout::row().child(crate::sync::layout::label(field_label(d, cx)));
        match d.kind {
            Kind::Key => {
                row = row.child(
                    button(
                        ("xaero-key", index),
                        key_label(value, cx),
                        self.busy,
                        move |this, window, cx| this.start_capture(d.key.into(), window, cx),
                        cx,
                    )
                    .w(px(170.))
                    .text_ellipsis(),
                );
            }
            Kind::Boolean => {
                row = row.child(
                    checkbox(
                        ("xaero-bool", index),
                        "",
                        value == "true",
                        self.busy,
                        move |this, _, cx| {
                            let value = this.profile.values.get(d.key).is_some_and(|v| v == "true");
                            this.profile
                                .values
                                .insert(d.key.into(), (!value).to_string());
                            cx.notify();
                        },
                        cx,
                    )
                    .aria_label(field_label(d, cx))
                    .w(px(crate::sync::layout::CONTROL_WIDTH)),
                )
            }
            Kind::Number { .. } | Kind::Size => {
                row = row.child(
                    div()
                        .w(px(crate::sync::layout::CONTROL_WIDTH))
                        .child(self.inputs[d.key].clone()),
                )
            }
            Kind::Choice(values) => {
                let selected = values.iter().position(|&(id, _)| id == value).unwrap_or(0);
                row = row.child(
                    button(
                        ("xaero-choice", index),
                        crate::i18n::text(cx, values[selected].1),
                        self.busy,
                        move |this, _, cx| {
                            this.profile.values.insert(
                                d.key.into(),
                                values[(selected + 1) % values.len()].0.into(),
                            );
                            cx.notify();
                        },
                        cx,
                    )
                    .w(px(crate::sync::layout::CONTROL_WIDTH)),
                );
            }
        }
        row
    }
}
impl Focusable for XaeroSettings {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for XaeroSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let categories = [
            (Category::Minimap, "Minimap"),
            (Category::Radar, "Radar"),
            (Category::Waypoints, "Waypoints"),
            (Category::WorldMap, "World Map"),
            (Category::Keybinds, "Keybinds"),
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
                    this.scroll = UniformListScrollHandle::new();
                }
                cx.notify();
            },
            cx,
        );
        for (index, (category, label)) in categories.into_iter().enumerate() {
            let tab = crate::sync::layout::tab(
                ("xaero-tab", index),
                crate::i18n::text(cx, label),
                self.category == category,
                self.busy,
                move |this, _, cx| {
                    this.category = category;
                    this.scroll = UniformListScrollHandle::new();
                    cx.notify();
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
        let rows: Vec<_> = DEFINITIONS
            .iter()
            .enumerate()
            .filter(|(_, d)| d.category == self.category)
            .map(|(i, _)| i)
            .collect();
        let mut root = crate::sync::layout::body("xaero-settings", &self.focus, cx)
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                if this.recording.is_some() {
                    this.cancel_capture();
                    cx.notify();
                } else if !this.busy {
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
                if this.progress.is_some() {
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
                if this.progress.is_some() {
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
            "xaero-future",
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
            "xaero-existing",
            crate::i18n::text(cx, "Apply to already created instances"),
            self.apply_existing,
            self.busy,
            |this, _, cx| {
                this.apply_existing = !this.apply_existing;
                cx.notify();
            },
            cx,
        );
        let options = crate::sync::live::options(
            crate::sync::live::hinted(future, crate::sync::live::new_hint(cx)),
            crate::sync::live::hinted(existing, crate::sync::live::existing_hint(cx)),
            self.live.clone(),
        );
        let existing_note = crate::i18n::text(
            cx,
            "On Save, applies this profile to existing instances. Running instances are skipped.",
        );
        let fields = gpui::uniform_list(
            "xaero-fields",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range.map(|r| this.row(rows[r], cx)).collect()
            }),
        );
        let list = self
            .zones
            .list(fields, &self.scroll, self.recording.is_some())
            .flex_1()
            .min_h_0()
            .px_2()
            .border_1()
            .border_t_0()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .with_tracked_scrollbars(&self.scroll);
        let load_label = if self.category == Category::Keybinds {
            crate::i18n::text(cx, "Load options.txt").to_string()
        } else {
            crate::i18n::localized_format!(
                cx,
                "Load {} config",
                "Cargar configuración de {}",
                crate::i18n::text(cx, self.category.component().label())
            )
        };
        let files = crate::sync::layout::footer_zone(&self.zones.footer)
            .child(button(
                "xaero-load",
                load_label,
                self.busy,
                |this, _, cx| this.import(cx),
                cx,
            ))
            .child(button(
                "xaero-defaults",
                crate::i18n::text(cx, "Defaults"),
                self.busy,
                |this, _, cx| {
                    this.set_profile(Profile::default(), cx);
                    this.message = None;
                },
                cx,
            ));
        let save =
            crate::sync::layout::save("xaero-save", self.busy, |this, _, cx| this.save(cx), cx);
        root = root
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .child(crate::i18n::text(cx, "Xaero's Settings")),
                )
            })
            .child(crate::sync::layout::header(cx))
            .child(self.zones.options(options))
            .when(self.apply_existing, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(palette.muted))
                        .child(existing_note),
                )
            })
            .child(crate::sync::layout::tabbed(
                tabs,
                ("tab-opening", self.category as usize),
                list,
                cx,
            ))
            .children(self.message.clone().map(|message| {
                crate::ui::motion::notice(
                    &message,
                    div()
                        .text_size(crate::ui::typography::sm())
                        .child(message.clone()),
                    cx,
                )
            }))
            .child(
                crate::sync::layout::footer()
                    .child(files)
                    .child(div().flex_1())
                    .child(save),
            );
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(progress, progress_leaving),
            cx,
        );
        if let Some(progress) = &self.progress {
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
            let label = DEFINITIONS
                .iter()
                .find(|d| d.key == key)
                .map(|d| field_label(d, cx))
                .unwrap_or_else(|| key.clone().into());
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
                                .child(div().text_size(crate::ui::typography::lg()).child(label))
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
                                    "xaero-capture-cancel",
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
            crate::i18n::text(cx, "Xaero's Settings"),
            None,
            root,
            window,
            cx,
        )
    }
}

fn field_label(d: &noxmera_core::xaero_settings::Definition, cx: &gpui::App) -> gpui::SharedString {
    if crate::i18n::is_english(cx) {
        d.label
    } else {
        d.spanish
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::xaero_settings::Component;
    use std::{fs, io::Write};
    #[gpui::test]
    fn bindings_capture_keyboard_tab_mouse_and_cancel_before_saving(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(temp.path()));
            crate::ui::input::init(cx);
            cx.bind_keys([
                gpui::KeyBinding::new("tab", crate::FocusNext, None),
                gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
                gpui::KeyBinding::new("escape", crate::CloseWindow, None),
            ]);
        });
        let test_paths = paths.clone();
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            XaeroSettings::new(test_paths, Default::default(), cx)
        });
        cx.run_until_parked();
        let waypoint = "minimap.gui.xaero_new_waypoint";
        let map = "worldmap.gui.xaero_open_map";
        view.update(cx, |this, window, cx| {
            this.category = Category::Keybinds;
            assert_eq!(
                DEFINITIONS
                    .iter()
                    .filter(|d| d.category == Category::Keybinds)
                    .count(),
                32
            );
            this.start_capture(waypoint.into(), window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "n");
        view.update(cx, |this, window, cx| {
            assert!(this.recording.is_none());
            assert_eq!(this.profile.values[waypoint], "key.keyboard.n");
            this.start_capture(map.into(), window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "tab");
        view.update(cx, |this, window, cx| {
            assert_eq!(this.profile.values[map], "key.keyboard.tab");
            this.start_capture(map.into(), window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "escape");
        view.update(cx, |this, window, cx| {
            assert!(this.recording.is_none());
            assert_eq!(this.profile.values[map], "key.keyboard.tab");
            this.start_capture(map.into(), window, cx);
        })
        .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        view.update(cx, |_, _, cx| {
            assert_eq!(key_label("key.keyboard.unknown", cx), "Unassigned");
        })
        .unwrap();
        visual.simulate_mouse_down(
            gpui::point(px(60.), px(250.)),
            gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
            Default::default(),
        );
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(this.recording.is_none());
            assert_eq!(this.profile.values[map], "key.mouse.4");
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saved = SettingsStore::new(paths).load().unwrap().unwrap();
        assert_eq!(saved.values[waypoint], "key.keyboard.n");
        assert_eq!(saved.values[map], "key.mouse.4");
    }
    #[gpui::test]
    async fn both_maps_keep_drafts_and_apply_only_after_explicit_opt_in(
        cx: &mut gpui::TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(temp.path()));
            crate::ui::input::init(cx);
        });
        let store = noxmera_core::InstanceStore::new(paths.clone());
        store
            .create(&noxmera_core::Instance::new("test".into(), "26.3".into()))
            .unwrap();
        let directory = store.directory("test").unwrap();
        fs::create_dir(directory.join("mods")).unwrap();
        for (id, version) in [("xaerominimap", "26.6.0"), ("xaeroworldmap", "1.47.0")] {
            let mut zip = zip::ZipWriter::new(
                fs::File::create(directory.join(format!("mods/{id}.jar"))).unwrap(),
            );
            zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(
                serde_json::json!({"id":id,"version":version})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let test_paths = paths.clone();
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            XaeroSettings::new(test_paths, noxmera_core::game::GameLauncher::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(!this.apply_existing);
            this.inputs["minimap.minimap_zoom"].update(cx, |input, cx| input.set_value("4", cx));
            this.category = Category::Radar;
            this.profile
                .values
                .insert("minimap.display_radar".into(), "false".into());
            this.category = Category::WorldMap;
            this.inputs["worldmap.cave_mode_toggle_timer"]
                .update(cx, |input, cx| input.set_value("2.3", cx));
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!directory.join("config").exists());
        let saved = SettingsStore::new(paths).load().unwrap().unwrap();
        assert_eq!(saved.values["minimap.minimap_zoom"], "4");
        assert_eq!(saved.values["worldmap.cave_mode_toggle_timer"], "2.3");
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        view.update(cx, |this, _, cx| {
            this.apply_existing = true;
            this.save(cx);
            assert!(this.busy && this.progress.is_some());
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            fs::read_to_string(directory.join("config/xaero/minimap/profiles/default.cfg"))
                .unwrap()
                .contains("minimap_zoom = 4\n")
        );
        assert!(
            fs::read_to_string(directory.join("config/xaero/world-map/profiles/default.cfg"))
                .unwrap()
                .contains("cave_mode_toggle_timer = 2.3\n")
        );
        view.update(cx, |this, _, _| {
            assert!(!this.busy && !this.apply_existing && this.progress.is_none());
            assert!(this.message.as_ref().unwrap().contains("Maps applied: 2"));
        })
        .unwrap();
        store
            .create(&noxmera_core::Instance::new("future".into(), "26.3".into()))
            .unwrap();
        for c in Component::ALL {
            assert!(
                store
                    .directory("future")
                    .unwrap()
                    .join(c.pending())
                    .exists()
            );
        }
    }
}
