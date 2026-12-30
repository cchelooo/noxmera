//! Extras: settings of mods without a Sync adapter of their own (today, their keybindings),
//! grouped by mod with its icon and name, searchable and collapsible.
use crate::ui::key_capture::{UNBOUND, keyboard_key};
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, checkbox, control},
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, Render, Task, UniformListScrollHandle, Window, div,
    img, prelude::*, px, rgb,
};
use noxmera_core::{
    LauncherPaths,
    extras_settings::{ApplyProgress, Profile, SettingsStore},
    minecraft_settings::mod_keys::ModKey,
};
use std::collections::{BTreeMap, BTreeSet};

/// Height of the mod and key rows: a compact list.
const ROW: f32 = 40.;
/// Key button and trash: the size of the reset control in other Sync windows.
const CONTROL: f32 = 34.;
/// Group of the bindings no JAR attributed to a mod.
const OTHER: &str = "";

#[derive(Clone)]
enum Row {
    Mod { id: String, count: usize },
    Key(String),
}

impl Row {
    /// What tells it from the others.
    fn key(&self) -> String {
        match self {
            Self::Mod { id, .. } => format!("mod {id}"),
            Self::Key(name) => format!("key {name}"),
        }
    }
}

/// Instances shown as cards to load their bindings.
#[derive(Clone)]
struct Picker {
    instances: Vec<noxmera_core::Instance>,
    query: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    loading: bool,
}

pub struct ExtrasSettings {
    focus: FocusHandle,
    /// Keyboard zones (options, tabs, list, footer).
    zones: crate::sync::layout::Zones,
    live: Entity<crate::sync::live::LiveToggle>,
    store: SettingsStore,
    game: noxmera_core::game::GameLauncher,
    profile: Profile,
    /// Icon files that exist, by mod id (checked when the profile changes, not per frame).
    icons: BTreeMap<String, std::path::PathBuf>,
    search: Entity<TextInput>,
    collapsed: BTreeSet<String>,
    /// Keys on their way as a mod folds.
    sift: crate::ui::sift::Sift<Row>,
    scroll: UniformListScrollHandle,
    apply_existing: bool,
    progress: Option<ApplyProgress>,
    progress_leaving: crate::ui::closing::Closing<ApplyProgress>,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
    picker: Option<Picker>,
    picker_leaving: crate::ui::closing::Closing<Picker>,
    picker_task: Option<Task<()>>,
    recording: Option<String>,
    recording_leaving: crate::ui::closing::Closing<String>,
    capture_task: Option<Task<()>>,
    modifiers: gpui::Modifiers,
    capslock: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    native_capture: Option<crate::ui::key_capture::Capture>,
    cancel_area: crate::ui::key_capture::CancelArea,
}
impl ExtrasSettings {
    pub fn new(
        paths: LauncherPaths,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(
                crate::i18n::text(cx, "Search mods or keys…").to_string(),
                64,
                cx,
            )
        });
        cx.observe(&search, |this, _, cx| {
            this.scroll = UniformListScrollHandle::new();
            cx.notify();
        })
        .detach();
        let this = Self {
            focus: cx.focus_handle(),
            zones: crate::sync::layout::Zones::new(cx),
            live: cx.new(|_| {
                crate::sync::live::LiveToggle::new(
                    paths.clone(),
                    noxmera_core::sync_transfer::Component::Extras,
                )
            }),
            store: SettingsStore::new(paths),
            game,
            profile: Profile::default(),
            icons: BTreeMap::new(),
            search,
            collapsed: BTreeSet::new(),
            sift: Default::default(),
            scroll: UniformListScrollHandle::new(),
            apply_existing: false,
            progress: None,
            progress_leaving: Default::default(),
            busy: false,
            message: None,
            task: None,
            picker: None,
            picker_leaving: Default::default(),
            picker_task: None,
            recording: None,
            recording_leaving: Default::default(),
            capture_task: None,
            modifiers: Default::default(),
            capslock: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            native_capture: None,
            cancel_area: Default::default(),
        };
        let mut this = this;
        let store = this.store.clone();
        this.job(move || Ok(store.load()?.unwrap_or_default()), cx);
        this
    }
    fn set_profile(&mut self, profile: Profile) {
        self.icons = profile
            .mods
            .keys()
            .map(|id| (id.clone(), self.store.icon(id)))
            .filter(|(_, path)| path.is_file())
            .collect();
        self.profile = profile;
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
                    Ok(p) => this.set_profile(p),
                    Err(e) => this.message = Some(crate::i18n::message(cx, &e)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Lists the launcher's instances as cards to pick one and load its bindings.
    fn open_picker(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.picker.is_some() {
            return;
        }
        let query = cx.new(|cx| {
            TextInput::new(
                crate::i18n::text(cx, "Search instances…").to_string(),
                64,
                cx,
            )
        });
        cx.observe(&query, |_, _, cx| cx.notify()).detach();
        self.picker = Some(Picker {
            instances: Vec::new(),
            query,
            scroll: UniformListScrollHandle::new(),
            loading: true,
        });
        let store = noxmera_core::InstanceStore::new(self.store.paths().clone());
        let task = cx
            .background_executor()
            .spawn(async move { store.list_summaries().map_err(|e| e.to_string()) });
        self.picker_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(page) => {
                        if let Some(picker) = &mut this.picker {
                            picker.instances = page.instances;
                            picker.loading = false;
                        }
                    }
                    Err(e) => {
                        this.picker = None;
                        this.message = Some(crate::i18n::message(cx, &e));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Loads the chosen instance's bindings, named by its own mods.
    fn import_instance(&mut self, name: String, cx: &mut Context<Self>) {
        self.picker = None;
        let store = self.store.clone();
        let instances = noxmera_core::InstanceStore::new(self.store.paths().clone());
        let mut draft = self.profile.clone();
        self.job(
            move || {
                let directory = instances.directory(&name).map_err(|e| e.to_string())?;
                let options = directory.join("options.txt");
                if !options.is_file() {
                    return Err("This instance has no options.txt yet: launch it once first".into());
                }
                let loaded = store.import(&options)?;
                draft.keys.extend(loaded.keys);
                draft.mods.extend(loaded.mods);
                draft.validate()?;
                Ok(draft)
            },
            cx,
        );
        self.message = Some(
            crate::i18n::text(
                cx,
                "Loaded into the editor. Save to apply to new instances.",
            )
            .to_string(),
        );
    }
    fn picker_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let picker = self.picker.as_ref()?;
        let palette = theme::palette(cx);
        let width = (f32::from(window.viewport_size().width) - 48.).min(760.);
        let columns = ((width - 32.) / 152.).floor().max(1.) as usize;
        let query = picker.query.read(cx).value().trim().to_lowercase();
        let visible: Vec<usize> = picker
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| query.is_empty() || i.name.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect();
        let rows = visible.len().div_ceil(columns);
        let body = if picker.loading {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::ui::typography::sm())
                .text_color(rgb(palette.muted))
                .child(crate::i18n::text(cx, "Loading instances…"))
                .into_any_element()
        } else if visible.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::ui::typography::sm())
                .text_color(rgb(palette.muted))
                .child(crate::i18n::text(cx, "No matching instances"))
                .into_any_element()
        } else {
            gpui::uniform_list(
                "extras-instances",
                rows,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    // Its rows are drawn after the rest, when the closed one is gone again.
                    let picker = this.picker.as_ref().or(this.picker_leaving.last());
                    let Some(picker) = picker else {
                        return vec![];
                    };
                    let p = theme::palette(cx);
                    range
                        .map(|row| {
                            let mut cards = div().h(px(152.)).w_full().flex().gap_3();
                            for &index in visible.iter().skip(row * columns).take(columns) {
                                let instance = &picker.instances[index];
                                let name = instance.name.clone();
                                let detail = format!(
                                    "{} {}",
                                    instance.version,
                                    instance.loader.as_deref().unwrap_or("Vanilla")
                                );
                                cards = cards.child(
                                    control(
                                        ("extras-instance", index),
                                        format!("{} | {detail}", instance.name),
                                        false,
                                        move |this, _, cx| this.import_instance(name.clone(), cx),
                                        cx,
                                    )
                                    .size(px(140.))
                                    .p_2()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .border_color(rgb(p.border))
                                    .bg(rgb(p.panel))
                                    .child(crate::instance_icons::render(
                                        instance.icon.as_deref(),
                                        instance.loader.as_deref(),
                                        72.,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .map(crate::ui::typography::title(
                                                crate::ui::typography::DISPLAY_CARD,
                                                14.,
                                                cx,
                                            ))
                                            .truncate()
                                            .child(instance.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .text_size(crate::ui::typography::xs())
                                            .text_color(rgb(p.muted))
                                            .truncate()
                                            .child(detail),
                                    ),
                                );
                            }
                            cards
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .min_h_0()
            .with_tracked_scrollbars(&picker.scroll)
            .into_any_element()
        };
        Some(
            crate::ui::closing::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::panels::modal_dim(cx))
                    .child(crate::ui::motion::dialog(
                        div()
                            .w(px(width))
                            .h(px((f32::from(window.viewport_size().height) - 48.).min(560.)))
                            .p_5()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .bg(rgb(palette.background))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(crate::i18n::text(cx, "Load from instance")),
                            )
                            .child(
                                div().text_size(crate::ui::typography::xs()).text_color(rgb(palette.muted)).child(
                                    crate::i18n::text(
                                        cx,
                                        "Brings the keys of that instance's mods, with their names and icons.",
                                    ),
                                ),
                            )
                            .child(picker.query.clone())
                            .child(body)
                            .child(
                                crate::sync::layout::footer().child(div().flex_1()).child(button(
                                    "extras-picker-cancel",
                                    crate::i18n::text(cx, "Cancel"),
                                    false,
                                    |this, _, cx| {
                                        this.picker = None;
                                        cx.notify();
                                    },
                                    cx,
                                )),
                            ), cx)),
            )
            .with_priority(10)
            .into_any_element(),
        )
    }
    /// Adds an instance's bindings to the profile; existing ones take the loaded value.
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, "Load options.txt")),
        });
        let mut draft = self.profile.clone();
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
                                    let loaded = store.import(&path)?;
                                    draft.keys.extend(loaded.keys);
                                    draft.mods.extend(loaded.mods);
                                    draft.validate()?;
                                    Ok(draft)
                                },
                                cx,
                            );
                            this.message = Some(
                                crate::i18n::text(
                                    cx,
                                    "Loaded into the editor. Save to apply to new instances.",
                                )
                                .to_string(),
                            );
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.message = Some("Could not open options.txt".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Err(e) = self.profile.validate() {
            self.message = Some(crate::i18n::message(cx, &e));
            cx.notify();
            return;
        }
        self.cancel_capture();
        self.busy = true;
        self.message = None;
        let profile = self.profile.clone();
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
            Ok::<_, String>((store.load()?.unwrap_or(profile), report))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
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
                        this.set_profile(profile);
                        this.message = Some(match report {
                            Some(r) => {
                                let summary = crate::i18n::localized_format!(
                                    cx,
                                    "Saved. Applied to {} instances; {} skipped or failed.",
                                    "Guardado. Aplicado a {} instancias; {} omitidas o con error.",
                                    r.applied,
                                    r.failed
                                );
                                r.errors
                                    .first()
                                    .map(|e| format!("{summary}\n{e}"))
                                    .unwrap_or(summary)
                            }
                            None => crate::i18n::text(
                                cx,
                                if this.profile.enabled {
                                    "Saved. New instances will use this profile."
                                } else {
                                    "Saved. Automatic import is disabled."
                                },
                            )
                            .to_string(),
                        });
                    }
                    Err(e) => this.message = Some(crate::i18n::message(cx, &e)),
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
    fn recorded_click(&mut self, event: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        if event.button == gpui::MouseButton::Left && self.cancel_area.contains(event.position) {
            self.cancel_capture();
            cx.notify();
        } else {
            self.bind(crate::ui::key_capture::mouse_key(event.button), cx);
        }
    }
    /// A new key keeps the binding's loader segments (Forge modifier, context).
    fn bind(&mut self, value: String, cx: &mut Context<Self>) {
        if let Some(name) = self.recording.take()
            && let Some(binding) = self.profile.keys.get_mut(&name)
        {
            binding.value = binding.with_key(&value);
        }
        self.cancel_capture();
        cx.notify();
    }
    fn label(&self, name: &str, cx: &gpui::App) -> String {
        self.profile
            .keys
            .get(name)
            .map(|k| k.label(name, crate::i18n::is_english(cx)))
            .unwrap_or_default()
    }
    fn mod_name(&self, id: &str, cx: &gpui::App) -> String {
        if id == OTHER {
            return crate::i18n::text(cx, "Other mods").to_string();
        }
        self.profile
            .mods
            .get(id)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| id.to_owned())
    }
    /// Mods by name (the unattributed group last), keys by name, filtered by the search.
    fn rows(&self, cx: &gpui::App) -> Vec<Row> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (name, key) in &self.profile.keys {
            let id = key.mod_id.clone().unwrap_or_default();
            let label = self.label(name, cx);
            let matches = query.is_empty()
                || label.to_lowercase().contains(&query)
                || name.to_lowercase().contains(&query)
                || self.mod_name(&id, cx).to_lowercase().contains(&query);
            if matches {
                groups.entry(id).or_default().push((label, name.clone()));
            }
        }
        let mut order: Vec<_> = groups.keys().cloned().collect();
        order.sort_by_cached_key(|id| (id == OTHER, self.mod_name(id, cx).to_lowercase()));
        let mut rows = Vec::new();
        for id in order {
            let mut keys = groups.remove(&id).unwrap_or_default();
            keys.sort_by_cached_key(|(label, _)| label.to_lowercase());
            rows.push(Row::Mod {
                id: id.clone(),
                count: keys.len(),
            });
            // A search shows every match, even inside collapsed mods.
            if query.is_empty() && self.collapsed.contains(&id) {
                continue;
            }
            rows.extend(keys.into_iter().map(|(_, name)| Row::Key(name)));
        }
        rows
    }
    /// Folds a mod or opens it again: its keys go out and the rest closes the gap.
    fn fold(&mut self, id: &str, cx: &gpui::App) {
        use crate::ui::sift::{Layout, View};
        let view = View::of(&self.scroll);
        let keyed = |rows: Vec<Row>| rows.into_iter().map(|row| (row.key(), row));
        let old: Vec<_> = keyed(self.rows(cx)).collect();
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
        let new: Vec<_> = keyed(self.rows(cx)).map(|(key, _)| key).collect();
        self.sift
            .turn(Layout::rows(ROW), (view, old), (view, new), cx);
    }
    fn row(&mut self, index: usize, row: Row, cx: &mut Context<Self>) -> gpui::Div {
        let palette = theme::palette(cx);
        match row {
            Row::Mod { id, count } => {
                let collapsed = self.collapsed.contains(&id);
                let icon = match self.icons.get(&id) {
                    Some(path) => img(path.clone())
                        .size(px(24.))
                        .rounded_sm()
                        .into_any_element(),
                    None => crate::assets::icon("icons/package.svg", 20., palette.muted, cx)
                        .into_any_element(),
                };
                let name = self.mod_name(&id, cx);
                crate::sync::layout::row().h(px(ROW)).child(
                    control(
                        ("extras-mod", index),
                        name.clone(),
                        false,
                        move |this, _, cx| {
                            this.fold(&id, cx);
                            cx.notify();
                        },
                        cx,
                    )
                    .flex_1()
                    .h(px(ROW - 6.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(crate::assets::icon(
                        if collapsed {
                            "icons/chevronup.svg"
                        } else {
                            "icons/chevrondown.svg"
                        },
                        14.,
                        palette.muted,
                        cx,
                    ))
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(palette.muted))
                            .child(count.to_string()),
                    ),
                )
            }
            Row::Key(name) => {
                let Some(binding) = self.profile.keys.get(&name).cloned() else {
                    return crate::sync::layout::row().h(px(ROW));
                };
                let label = self.label(&name, cx);
                let recording = self.recording.as_deref() == Some(name.as_str());
                let shown = format!(
                    "{}{}",
                    modifier(&binding),
                    crate::sync::minecraft_key_label(binding.key(), cx)
                );
                let capture = name.clone();
                let remove = name.clone();
                crate::sync::layout::row()
                    .h(px(ROW))
                    .pl_10()
                    .child(
                        crate::sync::layout::label(label)
                            .id(("extras-key-label", index))
                            .tooltip(crate::ui::tooltip::description(name.clone()))
                            .tooltip_show_delay(crate::ui::tooltip::DELAY),
                    )
                    .child(
                        button(
                            ("extras-key", index),
                            if recording {
                                format!("> {shown} <")
                            } else {
                                shown
                            },
                            self.busy,
                            move |this, window, cx| this.start_capture(capture.clone(), window, cx),
                            cx,
                        )
                        .w(px(170.))
                        .h(px(CONTROL))
                        .text_ellipsis(),
                    )
                    .child(
                        control(
                            ("extras-remove", index),
                            crate::i18n::text(cx, "Remove from Sync"),
                            self.busy,
                            move |this, _, cx| {
                                this.profile.keys.remove(&remove);
                                cx.notify();
                            },
                            cx,
                        )
                        .w(px(CONTROL))
                        .h(px(CONTROL))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(crate::ui::tooltip::description(crate::i18n::text(
                            cx,
                            "Remove from Sync. Your instances keep the key they have; load the instance again to bring it back.",
                        )))
                        .tooltip_show_delay(crate::ui::tooltip::DELAY)
                        .child(crate::assets::icon("icons/trash.svg", 18., palette.text, cx)),
                    )
            }
        }
    }
}
/// Forge/NeoForge modifier segments shown before the key (`Ctrl + R`).
fn modifier(binding: &ModKey) -> String {
    binding
        .value
        .split(':')
        .filter_map(|part| match part {
            "CONTROL" | "CTRL" => Some("Ctrl + "),
            "SHIFT" => Some("Shift + "),
            "ALT" => Some("Alt + "),
            _ => None,
        })
        .collect()
}
impl Focusable for ExtrasSettings {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for ExtrasSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let rows = self.rows(cx);
        let empty = self.profile.keys.is_empty();
        let mut sift = std::mem::take(&mut self.sift);
        sift.tick(window, cx);
        let gone = sift.gone(|row| self.row(0, row.clone(), cx).into_any_element());
        self.sift = sift;
        let mut root = crate::sync::layout::body("extras-settings", &self.focus, cx)
            .on_action(cx.listener(|this, _: &crate::CloseWindow, window, cx| {
                if this.recording.is_some() {
                    this.cancel_capture();
                    cx.notify();
                } else if this.picker.is_some() {
                    this.picker = None;
                    cx.notify();
                } else if !this.busy {
                    window.remove_window();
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
            }))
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
                    this.modifiers = event.modifiers;
                    this.capslock = event.capslock.on;
                    if this.recording.is_none() {
                        return;
                    }
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    if this.native_capture.is_some() {
                        return;
                    }
                    let modifier = if event.shift && !previous.shift {
                        Some("left.shift")
                    } else if event.control && !previous.control {
                        Some("left.control")
                    } else if event.alt && !previous.alt {
                        Some("left.alt")
                    } else {
                        None
                    };
                    if let Some(key) = modifier {
                        this.bind(format!("key.keyboard.{key}"), cx);
                    }
                },
            ));
        root = root
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(div().text_size(crate::ui::typography::xl()).child(crate::i18n::text(cx, "Extras Settings")))
            })
            .child(crate::sync::layout::header(cx))
            .child(self.zones.options(crate::sync::live::options(crate::sync::live::hinted(
                checkbox(
                    "extras-future",
                    crate::i18n::text(cx, "Apply to new instances"),
                    self.profile.enabled,
                    self.busy,
                    |this, _, cx| {
                        this.profile.enabled = !this.profile.enabled;
                        cx.notify();
                    },
                    cx,
                ),
                crate::sync::live::new_hint(cx),
            ), crate::sync::live::hinted(
                checkbox(
                    "extras-existing",
                    crate::i18n::text(cx, "Apply to already created instances"),
                    self.apply_existing,
                    self.busy,
                    |this, _, cx| {
                        this.apply_existing = !this.apply_existing;
                        cx.notify();
                    },
                    cx,
                ),
                crate::sync::live::existing_hint(cx),
            ), self.live.clone())))
            .child(
                div()
                    .id("extras-notice")
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(
                        cx,
                        "Mods without full support: applied when the mod is installed.",
                    ))
                    .child(crate::assets::icon("icons/help.svg", 14., palette.muted, cx))
                    .tooltip(crate::ui::tooltip::description(crate::i18n::text(
                        cx,
                        "Settings of mods that Noxmera does not fully support yet. Each one is applied only when its mod is installed and Minecraft lists it; Noxmera does not check them against each mod version like the other Sync settings.",
                    )))
                    .tooltip_show_delay(crate::ui::tooltip::DELAY),
            )
            .child(div().w_full().child(self.search.clone()))
            .child(if empty {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(
                        cx,
                        "Load the options.txt of an instance with mods to bring their keys.",
                    ))
                    .into_any_element()
            } else {
                // No tabs here: the list is a zone of its own (Esc keeps closing).
                let list = crate::ui::zone::list(
                    gpui::uniform_list(
                        "extras-rows",
                        rows.len(),
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|i| {
                                    let view = this.row(i, rows[i].clone(), cx);
                                    this.sift.place(&rows[i].key(), view)
                                })
                                .collect()
                        }),
                    ),
                    &self.zones.list,
                    &self.scroll,
                )
                .flex_1()
                .min_h_0()
                .px_2()
                .with_tracked_scrollbars(&self.scroll);
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(rgb(palette.border))
                    .bg(rgb(palette.panel))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_2()
                            .right_2()
                            .overflow_hidden()
                            .children(gone),
                    )
                    .child(list)
                    .into_any_element()
            })
            .children(self.message.clone().map(|m| crate::ui::motion::notice(&m, div().text_size(crate::ui::typography::sm()).child(m.clone()), cx)))
            .child(
                crate::sync::layout::footer()
                    .child(crate::sync::layout::footer_zone(&self.zones.footer)
                    .child(button(
                        "extras-load",
                        crate::i18n::text(cx, "Load options.txt"),
                        self.busy,
                        |this, _, cx| this.import(cx),
                        cx,
                    ))
                    .child(button(
                        "extras-load-instance",
                        crate::i18n::text(cx, "Load from instance"),
                        self.busy,
                        |this, _, cx| this.open_picker(cx),
                        cx,
                    ))
                    .child(button(
                        "extras-clear",
                        crate::i18n::text(cx, "Remove all"),
                        self.busy || empty,
                        |this, _, cx| {
                            this.profile.keys.clear();
                            this.profile.mods.clear();
                            this.message = None;
                            cx.notify();
                        },
                        cx,
                    )))
                    .child(div().flex_1())
                    .child(crate::sync::layout::save(
                        "extras-save",
                        self.busy,
                        |this, _, cx| this.save(cx),
                        cx,
                    )),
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
        let panel = crate::ui::closing::draw(
            self,
            crate::ui::closing::slot!(picker, picker_leaving),
            cx,
            |this, cx| this.picker_panel(window, cx),
        );
        if let Some(panel) = panel {
            root = root.child(panel);
        }
        let fading = crate::ui::closing::begin(
            self,
            crate::ui::closing::slot!(recording, recording_leaving),
            cx,
        );
        if let Some(key) = self.recording.clone() {
            let width = (f32::from(window.viewport_size().width) - 48.).min(420.);
            #[cfg(target_os = "macos")]
            if let Some(capture) = &self.native_capture {
                capture.layout(width, 176.);
            }
            let label = self.label(&key, cx);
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
                                    "extras-capture-cancel",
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
            crate::i18n::text(cx, "Extras Settings"),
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
    use noxmera_core::minecraft_settings::mod_keys::ModInfo;
    #[gpui::test]
    fn keys_are_grouped_by_mod_searchable_collapsible_and_keep_segments(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            ExtrasSettings::new(LauncherPaths::new(root.path()), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            let key = |value: &str, mod_id: Option<&str>, english: Option<&str>| ModKey {
                value: value.into(),
                mod_id: mod_id.map(str::to_owned),
                english: english.map(str::to_owned),
                spanish: None,
            };
            let mut profile = Profile::default();
            profile.keys.insert(
                "key_key.freecam.toggle".into(),
                key("key.keyboard.f6", Some("freecam"), Some("Toggle Freecam")),
            );
            profile.keys.insert(
                "key_create.rotate".into(),
                key("key.keyboard.r:CONTROL", Some("create"), Some("Rotate")),
            );
            profile.keys.insert(
                "keybind.name.CHAT_PEEK".replace("keybind", "key_keybind"),
                key("key.keyboard.unknown", None, None),
            );
            for (id, name) in [("freecam", "Freecam"), ("create", "Create")] {
                profile.mods.insert(
                    id.into(),
                    ModInfo {
                        name: name.into(),
                        icon: None,
                    },
                );
            }
            this.set_profile(profile);
            let names = |this: &ExtrasSettings, cx: &gpui::App| {
                this.rows(cx)
                    .into_iter()
                    .map(|r| match r {
                        Row::Mod { id, count } => format!("[{}] {count}", this.mod_name(&id, cx)),
                        Row::Key(name) => this.label(&name, cx),
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                names(this, cx),
                [
                    "[Create] 1",
                    "Rotate",
                    "[Freecam] 1",
                    "Toggle Freecam",
                    "[Other mods] 1",
                    "Chat peek"
                ]
            );
            assert_eq!(modifier(&this.profile.keys["key_create.rotate"]), "Ctrl + ");
            this.collapsed.insert("create".into());
            assert_eq!(names(this, cx)[..2], ["[Create] 1", "[Freecam] 1"]);
            this.search
                .update(cx, |input, cx| input.set_value("freecam", cx));
            assert_eq!(names(this, cx), ["[Freecam] 1", "Toggle Freecam"]);
            this.recording = Some("key_create.rotate".into());
            this.bind("key.keyboard.t".into(), cx);
            assert_eq!(
                this.profile.keys["key_create.rotate"].value,
                "key.keyboard.t:CONTROL"
            );
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
}

#[cfg(test)]
mod picker_tests {
    use super::*;
    #[gpui::test]
    fn instances_are_cards_and_loading_one_brings_its_keys(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let paths = LauncherPaths::new(root.path());
        let store = noxmera_core::InstanceStore::new(paths.clone());
        for name in ["Survival", "Creative"] {
            store
                .create(&noxmera_core::Instance::new(name.into(), "1.21.1".into()))
                .unwrap();
        }
        std::fs::write(
            store.directory("Survival").unwrap().join("options.txt"),
            "key_key.freecam.toggle:key.keyboard.f6\n",
        )
        .unwrap();
        let view = cx.open_window(gpui::size(px(700.), px(500.)), |_, cx| {
            ExtrasSettings::new(paths.clone(), Default::default(), cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| this.open_picker(cx)).unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            let picker = this.picker.as_ref().unwrap();
            assert!(!picker.loading);
            assert_eq!(picker.instances.len(), 2);
            this.import_instance("Survival".into(), cx);
            assert!(this.picker.is_none());
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert_eq!(
                this.profile.keys["key_key.freecam.toggle"].value,
                "key.keyboard.f6"
            );
        })
        .unwrap();
        // An instance that was never launched has no options.txt: a clear message.
        view.update(cx, |this, _, cx| {
            this.import_instance("Creative".into(), cx)
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(
                this.message
                    .as_deref()
                    .unwrap_or_default()
                    .contains("options.txt")
            );
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
}
