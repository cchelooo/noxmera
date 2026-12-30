//! «Sodium Mods Settings»: one window for the Sodium and Sodium Extra profiles. Each mod keeps
//! its own profile, inheritance and live Sync; version adaptation lives in the core.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, checkbox},
    ui::input::TextInput,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, Render, Role, Task, UniformListScrollHandle, Window,
    div, prelude::*, px, rgb,
};
use noxmera_core::{
    LauncherPaths, minecraft_settings::ApplyProgress, sodium_extra_settings as extra,
    sodium_settings as sodium, sync_transfer::Component,
};
use std::collections::BTreeMap;

/// The mods this window edits, in the order of its selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mod {
    Sodium,
    Extra,
}

#[derive(Clone, Copy)]
enum FieldKind {
    Boolean,
    Integer,
    Choice(&'static [(&'static str, &'static str)]),
}

/// One option of either mod, independent of its core definition type.
struct Field {
    key: &'static str,
    label: &'static str,
    /// Sodium Extra keeps its Spanish labels beside the definitions; Sodium's go through
    /// the interface catalog.
    spanish: Option<&'static str>,
    tab: usize,
    kind: FieldKind,
    default: &'static str,
}

/// The editable part of a profile; both mods store the same shape.
#[derive(Clone, Debug, Default, PartialEq)]
struct Draft {
    enabled: bool,
    values: BTreeMap<String, String>,
}

struct Report {
    settings_applied: usize,
    settings_pending: usize,
    applied: usize,
    skipped: usize,
    failed: usize,
    errors: Vec<String>,
}

macro_rules! report {
    ($report:expr) => {{
        let r = $report;
        Report {
            settings_applied: r.settings_applied,
            settings_pending: r.settings_pending,
            applied: r.applied,
            skipped: r.skipped,
            failed: r.failed,
            errors: r.errors,
        }
    }};
}

impl Mod {
    const ALL: [Mod; 2] = [Mod::Sodium, Mod::Extra];

    fn index(self) -> usize {
        self as usize
    }
    fn name(self) -> &'static str {
        match self {
            Mod::Sodium => "Sodium",
            Mod::Extra => "Sodium Extra",
        }
    }
    fn component(self) -> Component {
        match self {
            Mod::Sodium => Component::Sodium,
            Mod::Extra => Component::SodiumExtra,
        }
    }
    fn tabs(self) -> &'static [&'static str] {
        match self {
            Mod::Sodium => &["Quality", "Performance", "Advanced"],
            Mod::Extra => &["Animations", "Particles", "Details", "Rendering", "Extra"],
        }
    }
    /// Element ids: (selector, tab, boolean, choice, list).
    fn ids(self) -> [&'static str; 5] {
        match self {
            Mod::Sodium => [
                "sodium-mod",
                "sodium-tab",
                "sodium-bool",
                "sodium-choice",
                "sodium-fields",
            ],
            Mod::Extra => [
                "sodium-extra-mod",
                "sodium-extra-tab",
                "sodium-extra-bool",
                "sodium-extra-choice",
                "sodium-extra-fields",
            ],
        }
    }
    fn load_label(self) -> &'static str {
        match self {
            Mod::Sodium => "Load Sodium config",
            Mod::Extra => "Load Sodium Extra config",
        }
    }
    fn input_width(self) -> usize {
        match self {
            Mod::Sodium => 3,
            Mod::Extra => 6,
        }
    }
    fn fields(self) -> Vec<Field> {
        match self {
            Mod::Sodium => sodium::DEFINITIONS
                .iter()
                .map(|d| Field {
                    key: d.key,
                    label: d.label,
                    spanish: None,
                    tab: match d.category {
                        sodium::Category::Quality => 0,
                        sodium::Category::Performance => 1,
                        sodium::Category::Advanced => 2,
                    },
                    kind: match d.kind {
                        sodium::Kind::Boolean => FieldKind::Boolean,
                        sodium::Kind::Integer(..) => FieldKind::Integer,
                        sodium::Kind::Choice(values) => FieldKind::Choice(values),
                    },
                    default: d.default,
                })
                .collect(),
            Mod::Extra => extra::DEFINITIONS
                .iter()
                .map(|d| Field {
                    key: d.key,
                    label: d.label,
                    spanish: Some(d.spanish),
                    tab: match d.category {
                        extra::Category::Animations => 0,
                        extra::Category::Particles => 1,
                        extra::Category::Details => 2,
                        extra::Category::Render => 3,
                        extra::Category::Extra => 4,
                    },
                    kind: match d.kind {
                        extra::Kind::Boolean => FieldKind::Boolean,
                        extra::Kind::Integer(..) => FieldKind::Integer,
                        extra::Kind::Choice(values) => FieldKind::Choice(values),
                    },
                    default: d.default,
                })
                .collect(),
        }
    }
    fn default_draft(self) -> Draft {
        match self {
            Mod::Sodium => sodium::Profile::default().into(),
            Mod::Extra => extra::Profile::default().into(),
        }
    }
    fn load(self, paths: &LauncherPaths) -> Result<Option<Draft>, String> {
        Ok(match self {
            Mod::Sodium => sodium::SettingsStore::new(paths.clone())
                .load()?
                .map(Draft::from),
            Mod::Extra => extra::SettingsStore::new(paths.clone())
                .load()?
                .map(Draft::from),
        })
    }
    fn import(self, paths: &LauncherPaths, path: &std::path::Path) -> Result<Draft, String> {
        Ok(match self {
            Mod::Sodium => sodium::SettingsStore::new(paths.clone())
                .import(path)?
                .into(),
            Mod::Extra => extra::SettingsStore::new(paths.clone())
                .import(path)?
                .into(),
        })
    }
    fn save(self, paths: &LauncherPaths, draft: &Draft) -> Result<(), String> {
        match self {
            Mod::Sodium => sodium::SettingsStore::new(paths.clone()).save(&draft.sodium()),
            Mod::Extra => extra::SettingsStore::new(paths.clone()).save(&draft.extra()),
        }
    }
    fn apply_existing(
        self,
        paths: &LauncherPaths,
        draft: &Draft,
        game: &noxmera_core::game::GameLauncher,
        progress: impl Fn(ApplyProgress),
    ) -> Result<Report, String> {
        let reserve = |name: &str| game.reserve_modification(name);
        Ok(match self {
            Mod::Sodium => report!(sodium::SettingsStore::new(paths.clone()).apply_existing(
                &draft.sodium(),
                reserve,
                progress
            )?),
            Mod::Extra => report!(extra::SettingsStore::new(paths.clone()).apply_existing(
                &draft.extra(),
                reserve,
                progress
            )?),
        })
    }
    fn validate(self, key: &str, value: &str) -> Result<(), String> {
        match self {
            Mod::Sodium => sodium::validate_value(key, value),
            Mod::Extra => extra::validate_value(key, value),
        }
    }
    fn error(self, error: &str, cx: &gpui::App) -> String {
        match self {
            Mod::Sodium => crate::i18n::message(cx, error),
            Mod::Extra => extra_error(error, cx),
        }
    }
}

impl From<sodium::Profile> for Draft {
    fn from(profile: sodium::Profile) -> Self {
        Self {
            enabled: profile.enabled,
            values: profile.values,
        }
    }
}
impl From<extra::Profile> for Draft {
    fn from(profile: extra::Profile) -> Self {
        Self {
            enabled: profile.enabled,
            values: profile.values,
        }
    }
}
impl Draft {
    fn sodium(&self) -> sodium::Profile {
        sodium::Profile {
            enabled: self.enabled,
            values: self.values.clone(),
            ..Default::default()
        }
    }
    fn extra(&self) -> extra::Profile {
        extra::Profile {
            enabled: self.enabled,
            values: self.values.clone(),
            ..Default::default()
        }
    }
}

/// One mod's page of the window.
struct Section {
    kind: Mod,
    fields: Vec<Field>,
    draft: Draft,
    /// What is on disk, with defaults filled in: Save writes only a mod that differs.
    saved: Draft,
    inputs: BTreeMap<String, Entity<TextInput>>,
    tab: usize,
    apply_existing: bool,
    live: Entity<crate::sync::live::LiveToggle>,
}
impl Section {
    /// The draft with the text fields as typed, or the first invalid value.
    fn collect(&self, cx: &gpui::App) -> Result<Draft, String> {
        let mut draft = self.draft.clone();
        for (key, input) in &self.inputs {
            let value = input.read(cx).value().trim().to_owned();
            self.kind.validate(key, &value)?;
            draft.values.insert(key.clone(), value);
        }
        Ok(draft)
    }
}

pub struct SodiumModsSettings {
    focus: FocusHandle,
    /// Keyboard zones (options, tabs, list, footer).
    zones: crate::sync::layout::Zones,
    zones_selector: FocusHandle,
    paths: LauncherPaths,
    game: noxmera_core::game::GameLauncher,
    sections: Vec<Section>,
    selected: Mod,
    scroll: UniformListScrollHandle,
    progress: Option<ApplyProgress>,
    progress_leaving: crate::ui::closing::Closing<ApplyProgress>,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
}
impl SodiumModsSettings {
    pub fn new(
        paths: LauncherPaths,
        game: noxmera_core::game::GameLauncher,
        cx: &mut Context<Self>,
    ) -> Self {
        let sections = Mod::ALL
            .into_iter()
            .map(|kind| Section {
                kind,
                fields: kind.fields(),
                draft: Draft::default(),
                saved: Draft::default(),
                inputs: BTreeMap::new(),
                tab: 0,
                apply_existing: false,
                live: cx
                    .new(|_| crate::sync::live::LiveToggle::new(paths.clone(), kind.component())),
            })
            .collect();
        let mut this = Self {
            focus: cx.focus_handle(),
            zones: crate::sync::layout::Zones::new(cx),
            zones_selector: cx.focus_handle(),
            paths: paths.clone(),
            game,
            sections,
            selected: Mod::Sodium,
            scroll: UniformListScrollHandle::new(),
            progress: None,
            progress_leaving: Default::default(),
            busy: false,
            message: None,
            task: None,
        };
        for kind in Mod::ALL {
            this.set_draft(kind, kind.default_draft(), true, cx);
        }
        this.busy = true;
        let task = cx
            .background_executor()
            .spawn(async move { Mod::ALL.map(|kind| (kind, kind.load(&paths))) });
        this.task = Some(cx.spawn(async move |this, cx| {
            let loaded = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                let mut errors = Vec::new();
                for (kind, result) in loaded {
                    match result {
                        Ok(Some(draft)) => this.set_draft(kind, draft, true, cx),
                        Ok(None) => {}
                        Err(error) => errors.push(kind.error(&error, cx)),
                    }
                }
                this.message = (!errors.is_empty()).then(|| errors.join("\n"));
                cx.notify();
            });
        }));
        this
    }
    fn section(&self, kind: Mod) -> &Section {
        &self.sections[kind.index()]
    }
    fn section_mut(&mut self, kind: Mod) -> &mut Section {
        &mut self.sections[kind.index()]
    }
    /// Shows `draft` with every missing option at its default; `saved` when it is what the
    /// disk holds.
    fn set_draft(&mut self, kind: Mod, mut draft: Draft, saved: bool, cx: &mut Context<Self>) {
        let section = &mut self.sections[kind.index()];
        section.inputs.clear();
        for field in &section.fields {
            let value = draft
                .values
                .entry(field.key.into())
                .or_insert_with(|| field.default.into());
            if matches!(field.kind, FieldKind::Integer) {
                let label = field.label;
                let value = value.clone();
                section.inputs.insert(
                    field.key.into(),
                    cx.new(|cx| {
                        let mut input = TextInput::new(label, kind.input_width(), cx);
                        input.set_value(&value, cx);
                        input
                    }),
                );
            }
        }
        if saved {
            section.saved = draft.clone();
        }
        section.draft = draft;
        cx.notify();
    }
    fn select(&mut self, kind: Mod, cx: &mut Context<Self>) {
        if self.selected != kind {
            self.selected = kind;
            self.scroll = UniformListScrollHandle::new();
            cx.notify();
        }
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let kind = self.selected;
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::text(cx, kind.load_label())),
        });
        self.busy = true;
        self.message = None;
        let paths = self.paths.clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chooser
                .await
                .map(|result| result.map(|paths| paths.and_then(|p| p.into_iter().next())))
            else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    cx.notify();
                });
                return;
            };
            let imported = cx
                .background_executor()
                .spawn(async move { kind.import(&paths, &path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match imported {
                    Ok(draft) => this.set_draft(kind, draft, false, cx),
                    Err(error) => this.message = Some(kind.error(&error, cx)),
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
        let mut writes = Vec::new();
        for kind in Mod::ALL {
            let section = self.section(kind);
            match section.collect(cx) {
                Ok(draft) => {
                    if draft != section.saved || section.apply_existing {
                        writes.push((kind, draft, section.apply_existing));
                    }
                }
                Err(error) => {
                    self.message = Some(kind.error(&error, cx));
                    self.select(kind, cx);
                    cx.notify();
                    return;
                }
            }
        }
        if writes.is_empty() {
            self.message = Some(crate::i18n::tr(
                cx,
                "No changes to save.",
                "No hay cambios que guardar.",
            ));
            cx.notify();
            return;
        }
        self.busy = true;
        self.message = None;
        if writes.iter().any(|(_, _, apply)| *apply) {
            self.progress = Some(Default::default());
        }
        let paths = self.paths.clone();
        let game = self.game.clone();
        let (sender, mut receiver) = tokio::sync::watch::channel(ApplyProgress::default());
        let task = cx.background_executor().spawn(async move {
            let mut done = Vec::new();
            for (kind, draft, apply) in writes {
                kind.save(&paths, &draft).map_err(|e| (kind, e))?;
                let report = apply
                    .then(|| {
                        kind.apply_existing(&paths, &draft, &game, |p| {
                            let _ = sender.send(p);
                        })
                    })
                    .transpose()
                    .map_err(|e| (kind, e))?;
                done.push((kind, draft, report));
            }
            Ok::<_, (Mod, String)>(done)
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
                for section in &mut this.sections {
                    section.apply_existing = false;
                }
                match result {
                    Ok(done) => {
                        let single = done.len() == 1;
                        let lines: Vec<String> = done
                            .into_iter()
                            .map(|(kind, draft, report)| {
                                let line = summary(kind, report, cx);
                                let section = this.section_mut(kind);
                                section.saved = draft.clone();
                                section.draft = draft;
                                if single {
                                    line
                                } else {
                                    format!("{}: {line}", kind.name())
                                }
                            })
                            .collect();
                        this.message = Some(lines.join("\n"));
                    }
                    Err((kind, error)) => {
                        this.message = Some(format!("{}: {}", kind.name(), kind.error(&error, cx)))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn row(&mut self, index: usize, cx: &mut Context<Self>) -> gpui::Div {
        let kind = self.selected;
        let [_, _, bool_id, choice_id, _] = kind.ids();
        let section = self.section(kind);
        let field = &section.fields[index];
        let key = field.key;
        let value = section
            .draft
            .values
            .get(key)
            .map(String::as_str)
            .unwrap_or(field.default);
        let label: gpui::SharedString = match field.spanish {
            Some(spanish) if !crate::i18n::is_english(cx) => spanish.into(),
            _ => crate::i18n::text(cx, field.label),
        };
        let mut row = crate::sync::layout::row().child(crate::sync::layout::label(label.clone()));
        match field.kind {
            FieldKind::Boolean => {
                row = row.child(
                    checkbox(
                        (bool_id, index),
                        "",
                        value == "true",
                        self.busy,
                        move |this, _, cx| {
                            let values = &mut this.section_mut(kind).draft.values;
                            let value = values.get(key).is_some_and(|v| v == "true");
                            values.insert(key.into(), (!value).to_string());
                            cx.notify();
                        },
                        cx,
                    )
                    .aria_label(label)
                    .w(px(crate::sync::layout::CONTROL_WIDTH)),
                )
            }
            FieldKind::Integer => {
                row = row.child(
                    div()
                        .w(px(crate::sync::layout::CONTROL_WIDTH))
                        .child(section.inputs[key].clone()),
                )
            }
            FieldKind::Choice(values) => {
                let selected = values.iter().position(|&(id, _)| id == value).unwrap_or(0);
                row = row.child(
                    button(
                        (choice_id, index),
                        crate::i18n::text(cx, values[selected].1),
                        self.busy,
                        move |this, _, cx| {
                            this.section_mut(kind)
                                .draft
                                .values
                                .insert(key.into(), values[(selected + 1) % values.len()].0.into());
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
    /// The two mods side by side; the selected one fills with the selection color.
    fn mod_selector(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        // Sodium and Sodium Extra: one Tab, ←→ between them.
        let mut selector = crate::ui::zone::zone(div(), &self.zones_selector)
            .id("sodium-mod-selector")
            .flex()
            .gap_2()
            .flex_shrink_0()
            .role(Role::TabList);
        for kind in Mod::ALL {
            let selected = self.selected == kind;
            selector = selector.child(
                crate::ui::button::choice(
                    kind.ids()[0],
                    kind.name(),
                    false,
                    selected,
                    move |this, _, cx| this.select(kind, cx),
                    cx,
                )
                .role(Role::Tab)
                .aria_selected(selected),
            );
        }
        selector
    }
}

fn summary(kind: Mod, report: Option<Report>, cx: &gpui::App) -> String {
    let Some(r) = report else {
        return crate::i18n::text(cx, "Saved. Future inheritance follows the checkbox above.")
            .to_string();
    };
    let summary = crate::i18n::localized_format!(
        cx,
        "Saved. Applied: {}; without {}: {}; failed: {}.",
        "Guardado. Aplicadas: {}; sin {}: {}; con error: {}.",
        r.applied,
        kind.name(),
        r.skipped,
        r.failed
    );
    let summary = if r.settings_pending > 0 {
        format!(
            "{summary} {}",
            crate::i18n::localized_format!(
                cx,
                "Settings applied: {}; pending compatibility: {}.",
                "Ajustes aplicados: {}; pendientes de compatibilidad: {}.",
                r.settings_applied,
                r.settings_pending
            )
        )
    } else {
        summary
    };
    r.errors
        .first()
        .map(|e| format!("{summary}\n{}", kind.error(e, cx)))
        .unwrap_or(summary)
}

impl Focusable for SodiumModsSettings {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for SodiumModsSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let kind = self.selected;
        let [_, tab_id, _, _, list_id] = kind.ids();
        let section = self.section(kind);
        let ring = self.zones.ring(window);
        let mut tabs = self.zones.tabs(
            crate::sync::layout::tab_strip(cx),
            section.tab,
            kind.tabs().len(),
            move |this: &mut Self, index, _, cx| {
                if !this.busy {
                    this.section_mut(kind).tab = index;
                    this.scroll = UniformListScrollHandle::new();
                }
                cx.notify();
            },
            cx,
        );
        for (index, label) in kind.tabs().iter().enumerate() {
            let tab = crate::sync::layout::tab(
                (tab_id, index),
                crate::i18n::text(cx, label),
                section.tab == index,
                self.busy,
                move |this, _, cx| {
                    this.section_mut(kind).tab = index;
                    this.scroll = UniformListScrollHandle::new();
                    cx.notify();
                },
                cx,
            );
            tabs = tabs.child(crate::ui::panels::tab_ring(
                tab,
                section.tab == index,
                ring,
                cx,
            ));
        }
        let rows: Vec<_> = section
            .fields
            .iter()
            .enumerate()
            .filter(|(_, field)| field.tab == section.tab)
            .map(|(index, _)| index)
            .collect();
        let (enabled, apply_existing, live) = (
            section.draft.enabled,
            section.apply_existing,
            section.live.clone(),
        );
        let title = crate::i18n::text(cx, "Sodium Mods Settings");
        let new = crate::sync::live::hinted(
            checkbox(
                "sodium-future",
                crate::i18n::text(cx, "Apply to new instances"),
                enabled,
                self.busy,
                move |this, _, cx| {
                    let draft = &mut this.section_mut(kind).draft;
                    draft.enabled = !draft.enabled;
                    cx.notify();
                },
                cx,
            ),
            crate::sync::live::new_hint(cx),
        );
        let existing = crate::sync::live::hinted(
            checkbox(
                "sodium-existing",
                crate::i18n::text(cx, "Apply to already created instances"),
                apply_existing,
                self.busy,
                move |this, _, cx| {
                    let section = this.section_mut(kind);
                    section.apply_existing = !section.apply_existing;
                    cx.notify();
                },
                cx,
            ),
            crate::sync::live::existing_hint(cx),
        );
        let list = self
            .zones
            .list(
                gpui::uniform_list(
                    list_id,
                    rows.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|r| this.row(rows[r], cx)).collect()
                    }),
                ),
                &self.scroll,
                false,
            )
            .flex_1()
            .min_h_0()
            .px_2()
            .border_1()
            .border_t_0()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .with_tracked_scrollbars(&self.scroll);
        let mut root = crate::sync::layout::body("sodium-mods-settings", &self.focus, cx)
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_key_down(crate::shortcuts::close_on_escape)
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(div().text_size(crate::ui::typography::xl()).child(title.clone()))
            })
            .child(crate::sync::layout::header(cx))
            .child(self.mod_selector(cx))
            .child(self.zones.options(crate::sync::live::options(new, existing, live)))
            .when(apply_existing, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(palette.muted))
                        .child(crate::i18n::text(
                            cx,
                            "On Save, applies this profile to existing instances. Running instances are skipped.",
                        )),
                )
            })
            .child(crate::sync::layout::tabbed(tabs, (tab_id, 100 + section.tab), list, cx))
            .children(self.message.clone().map(|m| crate::ui::motion::notice(&m, div().text_size(crate::ui::typography::sm()).child(m.clone()), cx)))
            .child(
                crate::sync::layout::footer()
                    .child(crate::sync::layout::footer_zone(&self.zones.footer)
                    .child(button(
                        "sodium-load",
                        crate::i18n::text(cx, kind.load_label()),
                        self.busy,
                        |this, _, cx| this.import(cx),
                        cx,
                    ))
                    .child(button(
                        "sodium-defaults",
                        crate::i18n::text(cx, "Defaults"),
                        self.busy,
                        move |this, _, cx| {
                            this.set_draft(kind, kind.default_draft(), false, cx);
                            this.message = None;
                        },
                        cx,
                    )))
                    .child(div().flex_1())
                    .child(crate::sync::layout::save(
                        "sodium-save",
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
        crate::platform::window_frame(title, None, root, window, cx)
    }
}

fn extra_error(error: &str, cx: &gpui::App) -> String {
    if crate::i18n::is_english(cx) {
        return crate::i18n::message(cx, error);
    }
    for d in extra::DEFINITIONS {
        for (suffix, spanish) in [
            (": invalid value", ": valor no válido"),
            (": invalid config type", ": tipo de configuración no válido"),
        ] {
            if error == format!("{}{suffix}", d.label) {
                return format!("{}{spanish}", d.spanish);
            }
        }
    }
    for (english, spanish) in [
        (
            "Unsupported Sodium Extra profile",
            "Perfil de Sodium Extra no compatible",
        ),
        (
            "No supported Sodium Extra settings found",
            "No se encontraron ajustes compatibles de Sodium Extra",
        ),
        (
            "Unsupported Sodium Extra version; configuration kept",
            "Versión de Sodium Extra no compatible; se conserva la configuración",
        ),
        (
            "Sodium Extra config group must be an object",
            "Un grupo de la configuración de Sodium Extra no es un objeto",
        ),
        (
            "Unsupported Sodium Extra preference",
            "Ajuste de Sodium Extra no compatible",
        ),
        (
            "Sodium Extra config exceeds 256 KiB",
            "La configuración de Sodium Extra supera 256 KiB",
        ),
        (
            "Sodium Extra config must be an object",
            "La configuración de Sodium Extra no es un objeto",
        ),
        (
            "Sodium Extra config not found",
            "No se encontró la configuración de Sodium Extra",
        ),
        (
            "Sodium Extra inheritance changed during synchronization",
            "La herencia de Sodium Extra cambió durante la sincronización",
        ),
        (
            "Mod settings changed during synchronization",
            "La configuración del mod cambió durante la sincronización",
        ),
        (
            "Multiple active mod JARs; configuration kept",
            "Hay varios JAR activos del mismo mod; se conserva la configuración",
        ),
        (
            "Mod settings must be a local file up to 256 KiB",
            "La configuración debe ser un archivo local de hasta 256 KiB",
        ),
    ] {
        if let Some(prefix) = error.strip_suffix(english) {
            return format!("{prefix}{spanish}");
        }
    }
    if let Some(version) =
        error.strip_prefix("Cloud height must be between 0 and 255 for Sodium Extra ")
    {
        return format!("La altura de nubes debe estar entre 0 y 255 para Sodium Extra {version}");
    }
    if error.starts_with("Sodium Extra:") {
        return "El JSON de Sodium Extra no es válido; se conserva el archivo".into();
    }
    crate::i18n::message(cx, error)
}

#[cfg(test)]
mod tests;
