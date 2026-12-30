//! The conflicts of the instance, one row per mod: what each one needs, and what to do
//! about it. The editor owns the work, so closing the window loses nothing.
use super::{InstanceEditor, settings_view::tr};
use crate::{
    i18n::localized_format,
    mod_browser::{change_line, replacement_notes, sections_panel},
    theme,
    ui::{
        button::{accent_button, button, compact_button},
        scrollbars::ScrollbarExt as _,
    },
};
use gpui::{
    Context, FocusHandle, Focusable, RenderImage, Role, ScrollHandle, Subscription, Task,
    WeakEntity, Window, WindowHandle, div, prelude::*, px, rgb,
};
use noxmera_core::{
    mod_catalog::{self, CatalogApi, DownloadControl, DownloadProgress, InstallPlan, Repair},
    mods::{ModStore, review::Finding},
};
use std::sync::Arc;

/// Rows drawn; an instance with more is broken in another way.
const MAX_ROWS: usize = 100;

#[derive(Default)]
enum Stage {
    #[default]
    List,
    /// Mods that would be turned off, by name.
    Disable(Vec<(String, String)>),
    Repair(Box<Repair>),
}
#[derive(Default)]
pub(super) struct Conflicts {
    window: Option<WindowHandle<ConflictsWindow>>,
    stage: Stage,
    working: bool,
    control: Option<DownloadControl>,
    progress: Option<DownloadProgress>,
    status: Option<String>,
    /// The change that `status` tells: once undone, it is no longer true.
    change: Option<u32>,
    /// Something was changed from the window.
    applied: bool,
    task: Option<Task<()>>,
}

/// The files with conflicts, each once, in the order found.
pub(super) fn files(findings: &[Finding]) -> Vec<String> {
    let mut files: Vec<String> = vec![];
    for file in findings.iter().flat_map(Finding::files) {
        if !files.contains(file) {
            files.push(file.clone());
        }
    }
    files
}
/// `1.7.3`: what follows the "+" says how it was built, not which version it is.
pub(super) fn short(version: &str) -> &str {
    version.split('+').next().unwrap_or(version)
}
/// Why the loader refuses the mod, as the player would say it.
fn reason(finding: &Finding, cx: &gpui::App) -> String {
    match finding {
        Finding::Missing {
            off: Some(name), ..
        } => localized_format!(
            cx,
            "Needs {name}, which is disabled",
            "Necesita {name}, que está desactivado"
        ),
        Finding::Missing { dependency, .. } => localized_format!(
            cx,
            "Needs {dependency}, which is not installed",
            "Necesita {dependency}, que no está instalado"
        ),
        Finding::Version {
            name,
            version,
            accepted,
            ..
        } => {
            let have = short(version);
            let least = accepted
                .strip_prefix(">=")
                .map(str::trim)
                .filter(|rest| !rest.contains([' ', '<', '>', ',', '|']));
            match least.map(short) {
                Some(least) => localized_format!(
                    cx,
                    "Needs {name} {least} or later (you have {have})",
                    "Necesita {name} {least} o posterior (tienes {have})"
                ),
                None => localized_format!(
                    cx,
                    "Needs {name} {accepted} (you have {have})",
                    "Necesita {name} {accepted} (tienes {have})"
                ),
            }
        }
        Finding::Incompatible { second, .. } => localized_format!(
            cx,
            "Does not work with the version of {second} you have",
            "No funciona con la versión que tienes de {second}"
        ),
        Finding::Duplicate { files, .. } => {
            let other = files.first().map_or("", String::as_str);
            localized_format!(
                cx,
                "It is repeated: {other} is the same mod",
                "Está repetido: {other} es el mismo mod"
            )
        }
    }
}
/// What solves a conflict; with several, the button says the one that does the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Way {
    /// The mod that is missing is there, turned off.
    Enable,
    Download,
    Update,
}
impl Way {
    /// `None` for a repeated mod: only turning one off helps.
    fn of(finding: &Finding) -> Option<Self> {
        match finding {
            Finding::Duplicate { .. } => None,
            Finding::Missing { off: Some(_), .. } => Some(Self::Enable),
            Finding::Missing { .. } => Some(Self::Download),
            _ => Some(Self::Update),
        }
    }
    fn of_plan(plan: &InstallPlan) -> Self {
        let mut new = plan.files.iter().filter(|item| item.installed.is_none());
        match plan.download_count() {
            0 => Self::Enable,
            _ if new.all(|item| item.replaces.is_empty()) => Self::Download,
            _ => Self::Update,
        }
    }
    fn label(self, cx: &gpui::App) -> gpui::SharedString {
        match self {
            Self::Enable => tr(cx, "Enable", "Activar"),
            Self::Download => tr(cx, "Download", "Descargar"),
            Self::Update => tr(cx, "Update", "Actualizar"),
        }
    }
}
/// The only thing to do is to turn on one mod: that is what its button said.
fn turns_on_one(repair: &Repair) -> Option<&InstallPlan> {
    let plan = repair.plan.as_ref()?;
    let alone = repair.full.is_none() && repair.unsolved.is_empty();
    (alone && plan.enables.len() == 1 && plan.download_count() == 0).then_some(plan)
}
/// What an accepted plan did: `count` files, `on` of them turned on.
fn done_text(count: usize, on: usize, cx: &gpui::App) -> String {
    let new = count.saturating_sub(on);
    let installed =
        || localized_format!(cx, "Files installed: {new}.", "Archivos instalados: {new}.");
    let enabled = || localized_format!(cx, "Mods enabled: {on}.", "Mods activados: {on}.");
    match (new, on) {
        (_, 0) => installed(),
        (0, _) => enabled(),
        _ => format!("{} {}", installed(), enabled()),
    }
}

impl InstanceEditor {
    /// The conflicts' line as it comes and goes.
    pub(super) fn conflicts_notice(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let slot = crate::ui::closing::Slot {
            swap: |this: &mut Self, review: Option<Vec<Finding>>| {
                let old = std::mem::replace(&mut this.review, review.unwrap_or_default());
                (!old.is_empty()).then_some(old)
            },
            closing: |this| &mut this.review_leaving,
        };
        crate::ui::closing::bar(
            self,
            "conflicts-notice",
            slot,
            12.,
            window,
            cx,
            |this, cx| this.conflicts_bar(cx),
        )
    }
    /// One line in Mods; the details are in their own window.
    fn conflicts_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let count = files(&self.review).len();
        if count == 0 {
            return None;
        }
        let p = theme::palette(cx);
        let text = if count == 1 {
            tr(cx, "1 mod has conflicts", "Hay 1 mod con conflictos").to_string()
        } else {
            localized_format!(
                cx,
                "{count} mods have conflicts",
                "Hay {count} mods con conflictos"
            )
        };
        Some(
            div()
                .id("instance-review")
                .debug_selector(|| "instance-review".into())
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(p.warning))
                        .child(text),
                )
                .child(
                    compact_button(
                        "instance-conflicts",
                        tr(cx, "See conflicts", "Ver conflictos"),
                        false,
                        |this: &mut Self, _, cx| this.open_conflicts(cx),
                        cx,
                    )
                    .debug_selector(|| "instance-conflicts".into()),
                ),
        )
    }

    pub(super) fn open_conflicts(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.conflicts.window
            && handle.entity(cx).is_ok()
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
            return;
        }
        if !self.conflicts.working {
            self.conflicts.stage = Stage::List;
            self.conflicts.status = None;
            self.conflicts.applied = false;
        }
        let editor = cx.entity();
        let title = localized_format!(cx, "Conflicts: {}", "Conflictos: {}", self.name);
        let bounds = gpui::Bounds::centered(None, gpui::size(px(720.), px(460.)), cx);
        crate::window_state::open_in(
            "mod-conflicts",
            cx,
            gpui::WindowOptions {
                window_min_size: Some(gpui::size(px(480.), px(300.))),
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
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
                let view = cx.new(|cx| ConflictsWindow::new(&editor, cx));
                view.focus_handle(cx).focus(window, cx);
                view
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.conflicts.window = Some(handle),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }

    fn conflicts_blocked(&self) -> bool {
        self.busy || self.launching || self.game.is_active(&self.name)
    }
    fn conflicts_started(&mut self) {
        self.busy = true;
        self.conflicts.working = true;
        self.conflicts.status = None;
        self.conflicts.progress = None;
    }
    fn conflicts_finished(&mut self) {
        self.busy = false;
        self.conflicts.working = false;
        self.conflicts.control = None;
        self.conflicts.progress = None;
    }
    fn conflicts_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        self.conflicts.stage = Stage::List;
        self.conflicts.change = None;
        self.conflicts.status = Some(crate::i18n::catalog_error(cx, error));
    }
    /// The mods changed: the list, its «Deshacer» and the review follow.
    fn conflicts_changed(&mut self, text: String, undo: Option<u32>, cx: &mut Context<Self>) {
        self.conflicts.stage = Stage::List;
        self.conflicts.status = Some(text.clone());
        self.conflicts.change = undo;
        self.conflicts.applied = true;
        self.mods
            .update(cx, |mods, cx| mods.changed(text, undo, cx));
        self.schedule_review(cx);
    }

    /// Turns mods off. When others need them, or for all at once, it asks first.
    pub(super) fn disable_conflicts(
        &mut self,
        chosen: Vec<String>,
        all: bool,
        cx: &mut Context<Self>,
    ) {
        if self.conflicts_blocked() {
            return;
        }
        self.conflicts_started();
        let mods = ModStore::new(self.store.clone(), self.name.clone());
        let work = cx.background_executor().spawn(async move {
            let files = mods.to_disable(&chosen, all)?;
            let names = files.iter().map(|file| {
                let entry = mods.list_named_page(std::slice::from_ref(file), 0).ok();
                let name = entry.and_then(|page| page.entries.into_iter().next());
                (
                    file.clone(),
                    name.map_or_else(|| file.clone(), |entry| entry.name),
                )
            });
            let names: Vec<_> = names.collect();
            Ok::<_, String>((all || names.len() > chosen.len(), names))
        });
        self.conflicts.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.conflicts_finished();
                match result {
                    Ok((true, names)) => this.conflicts.stage = Stage::Disable(names),
                    Ok((false, names)) => {
                        this.turn_off(names.into_iter().map(|(file, _)| file).collect(), cx)
                    }
                    Err(error) => this.conflicts_failed(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn turn_off(&mut self, files: Vec<String>, cx: &mut Context<Self>) {
        if self.conflicts_blocked() {
            return;
        }
        self.conflicts_started();
        let mods = ModStore::new(self.store.clone(), self.name.clone());
        let (game, name) = (self.game.clone(), self.name.clone());
        let work = cx.background_executor().spawn(async move {
            let _reservation = game.reserve_modification(&name)?;
            let count = mods.disable_change(files)?;
            let undo = mods.last_change().ok().flatten().map(|change| change.id);
            Ok::<_, String>((count, undo))
        });
        self.conflicts.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.conflicts_finished();
                match result {
                    Ok((count, undo)) => {
                        let text = localized_format!(
                            cx,
                            "Mods disabled: {count}.",
                            "Mods desactivados: {count}."
                        );
                        this.conflicts_changed(text, undo, cx);
                    }
                    Err(error) => this.conflicts_failed(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Runs network work, with its progress in the window and a way to cancel it.
    fn conflicts_download<T: Send + 'static, F>(
        &mut self,
        work: impl FnOnce(DownloadControl, mod_catalog::DownloadProgressCallback) -> F,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: std::future::Future<Output = Result<T, String>> + Send + 'static,
    {
        self.conflicts_started();
        let control = DownloadControl::default();
        self.conflicts.control = Some(control.clone());
        let (sender, mut progress) = tokio::sync::watch::channel(None);
        let mut request = self.runtime.spawn(work(
            control,
            Arc::new(move |value| {
                let _ = sender.send(Some(value));
            }),
        ));
        self.conflicts.task = Some(cx.spawn(async move |this, cx| {
            while progress.changed().await.is_ok() {
                let value = progress.borrow_and_update().clone();
                let shown = this.update(cx, |this, cx| {
                    this.conflicts.progress = value;
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = (&mut request.handle)
                .await
                .map_err(|_| "La descarga se interrumpió".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.conflicts_finished();
                match result {
                    Ok(value) => done(this, value, cx),
                    Err(error) => this.conflicts_failed(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Looks for versions that solve the conflicts of `files`; nothing changes yet.
    pub(super) fn repair_conflicts(&mut self, files: Vec<String>, cx: &mut Context<Self>) {
        self.solve_conflicts(files, false, cx);
    }
    /// `at_once`: the button said that it turns a mod on. With nothing else to change,
    /// there is nothing to ask.
    fn solve_conflicts(&mut self, files: Vec<String>, at_once: bool, cx: &mut Context<Self>) {
        if self.conflicts_blocked() || files.is_empty() {
            return;
        }
        let (store, game, name) = (self.store.clone(), self.game.clone(), self.name.clone());
        self.conflicts_download(
            move |control, progress| async move {
                let api = CatalogApi::new(store.paths());
                mod_catalog::plan_repair(api, name, files, store, game, control, progress).await
            },
            move |this, repair, cx| match turns_on_one(&repair).filter(|_| at_once) {
                Some(plan) => this.apply_repair(plan.clone(), cx),
                None => this.conflicts.stage = Stage::Repair(Box::new(repair)),
            },
            cx,
        );
    }
    fn apply_repair(&mut self, plan: InstallPlan, cx: &mut Context<Self>) {
        if self.conflicts_blocked() {
            return;
        }
        let (store, game) = (self.store.clone(), self.game.clone());
        let mods = ModStore::new(self.store.clone(), self.name.clone());
        let on = plan.enables.len();
        self.conflicts_download(
            move |control, progress| async move {
                let count =
                    mod_catalog::install_controlled(plan, store, game, control, progress).await?;
                let undo = tokio::task::spawn_blocking(move || mods.last_change()).await;
                let undo = undo.ok().and_then(|change| change.ok().flatten());
                Ok((count, undo.map(|change| change.id)))
            },
            move |this, (count, undo), cx| {
                let text = done_text(count, on, cx);
                this.conflicts_changed(text, undo, cx);
            },
            cx,
        );
    }
    fn conflicts_status(&self, cx: &gpui::App) -> Option<&String> {
        let told = self.conflicts.change;
        let holds = told.is_none() || self.mods.read(cx).undoable() == told;
        self.conflicts.status.as_ref().filter(|_| holds)
    }
    fn conflicts_back(&mut self, cx: &mut Context<Self>) {
        if !self.conflicts.working {
            self.conflicts.stage = Stage::List;
            cx.notify();
        }
    }
}

/// What the mod calls itself, with its icon; read off the UI thread.
struct Row {
    file: String,
    name: String,
    version: String,
    image: Option<Arc<RenderImage>>,
}
pub(super) struct ConflictsWindow {
    editor: WeakEntity<InstanceEditor>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    findings: Vec<Finding>,
    /// It had conflicts to show: with none left, it closes.
    had: bool,
    rows: Vec<Row>,
    load: Option<Task<()>>,
    _observer: Subscription,
}
impl Focusable for ConflictsWindow {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ConflictsWindow {
    fn new(editor: &gpui::Entity<InstanceEditor>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            this.release_icons(cx);
            // A search that nobody will see stops; an install that began ends well.
            let _ = this.editor.update(cx, |editor, _| {
                if let Some(control) = &editor.conflicts.control {
                    control.abort();
                }
            });
        })
        .detach();
        let observer = cx.observe(editor, |this, editor, cx| {
            if editor.read(cx).review != this.findings {
                this.reload(cx);
            }
            cx.notify();
        });
        let mut this = Self {
            editor: editor.downgrade(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            findings: vec![],
            had: false,
            rows: vec![],
            load: None,
            _observer: observer,
        };
        this.reload(cx);
        this
    }
    /// The conflicts it was for are gone. What was done, and its «Deshacer», is in Mods.
    fn finished(&self, editor: &InstanceEditor) -> bool {
        let state = &editor.conflicts;
        let list = matches!(state.stage, Stage::List) && !state.working;
        list && editor.review.is_empty() && (self.had || state.applied)
    }
    fn release_icons(&mut self, cx: &mut gpui::App) {
        for image in self.rows.drain(..).filter_map(|row| row.image) {
            crate::images::release(image, cx);
        }
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let editor = editor.read(cx);
        self.findings = editor.review.clone();
        self.had |= !self.findings.is_empty();
        let mods = ModStore::new(editor.store.clone(), editor.name.clone());
        let mut files = files(&self.findings);
        files.truncate(MAX_ROWS);
        let work = cx.background_executor().spawn(async move {
            let rows = files.into_iter().map(|file| {
                let page = mods.list_named_page(std::slice::from_ref(&file), 0).ok();
                let entry = page.and_then(|page| page.entries.into_iter().next());
                let icon = entry
                    .as_ref()
                    .and_then(|entry| mods.icon(entry).ok().flatten())
                    .and_then(|bytes| crate::images::decode_icon(bytes, 32).ok());
                let (name, version) = entry.map_or_else(
                    || (file.clone(), String::new()),
                    |entry| (entry.name, entry.version),
                );
                (file, name, version, icon)
            });
            rows.collect::<Vec<_>>()
        });
        self.load = Some(cx.spawn(async move |this, cx| {
            let rows = work.await;
            let _ = this.update(cx, |this, cx| {
                this.release_icons(cx);
                this.rows = rows
                    .into_iter()
                    .map(|(file, name, version, icon)| Row {
                        file,
                        name,
                        version,
                        image: icon
                            .map(|icon| Arc::new(RenderImage::new([image::Frame::new(icon)]))),
                    })
                    .collect();
                cx.notify();
            });
        }));
    }
    fn ask(
        &self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut InstanceEditor, &mut Context<InstanceEditor>),
    ) {
        let _ = self.editor.update(cx, action);
    }

    fn list(&self, blocked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        let mut content = div().flex().flex_col().w_full();
        for (index, row) in self.rows.iter().enumerate() {
            let own: Vec<_> = self
                .findings
                .iter()
                .filter(|finding| finding.files().contains(&row.file))
                .collect();
            let reasons: Vec<_> = own.iter().map(|finding| reason(finding, cx)).collect();
            let label = format!("{} {} | {}", row.name, row.version, reasons.join(" | "));
            let (off, update) = (row.file.clone(), row.file.clone());
            let way = own.iter().filter_map(|finding| Way::of(finding)).max();
            let texts = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_baseline()
                        .child(div().truncate().child(row.name.clone()))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::typography::xs())
                                .text_color(rgb(p.muted))
                                .child(short(&row.version).to_owned()),
                        ),
                )
                .children(reasons.into_iter().map(|reason| {
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.warning))
                        .child(reason)
                }));
            content = content.child(
                div()
                    .id(("conflict", index))
                    .role(Role::ListItem)
                    .aria_label(label)
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(crate::images::catalog_tile(
                        &row.name,
                        row.image.as_ref(),
                        px(32.),
                        cx,
                    ))
                    .child(texts)
                    .child(
                        compact_button(
                            ("conflict-disable", index),
                            tr(cx, "Disable", "Desactivar"),
                            blocked,
                            move |this: &mut Self, _, cx| {
                                let file = off.clone();
                                this.ask(cx, |editor, cx| {
                                    editor.disable_conflicts(vec![file], false, cx)
                                });
                            },
                            cx,
                        )
                        .aria_description(row.name.clone()),
                    )
                    .when_some(way, |view, way| {
                        view.child(
                            compact_button(
                                ("conflict-update", index),
                                way.label(cx),
                                blocked,
                                move |this: &mut Self, _, cx| {
                                    let file = update.clone();
                                    this.ask(cx, |editor, cx| {
                                        editor.solve_conflicts(vec![file], way == Way::Enable, cx)
                                    });
                                },
                                cx,
                            )
                            .aria_description(row.name.clone()),
                        )
                    }),
            );
        }
        div()
            .debug_selector(|| "conflicts-list".into())
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(rgb(p.border))
            .overflow_hidden()
            .child(
                div()
                    .id("conflicts-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .with_tracked_scrollbars(&self.scroll)
                    .child(content),
            )
    }
}

type Section = (String, Vec<String>);
/// The texts of a repair, in reading order.
fn repair_sections(repair: &Repair, running: bool, modpack: bool, cx: &gpui::App) -> Vec<Section> {
    let told = |problems: &[noxmera_core::mods::review::Problem]| {
        let mut lines: Vec<String> = vec![];
        for problem in problems {
            let line = crate::i18n::message(cx, problem);
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines
    };
    let changes = |plan: &InstallPlan| -> Vec<String> {
        let on = plan.enables.iter().map(|copy| {
            let (name, version) = (&copy.name, short(&copy.version));
            localized_format!(
                cx,
                "{name} | {version} (will be enabled)",
                "{name} | {version} (se activará)"
            )
        });
        let new = plan.files.iter().filter(|item| item.installed.is_none());
        on.chain(new.map(|item| change_line(item, cx))).collect()
    };
    let mut sections = vec![];
    if let Some(full) = &repair.full {
        sections.push((
            tr(
                cx,
                "To solve it, these would change:",
                "Para arreglarlo cambiarían estos:",
            )
            .into(),
            changes(full),
        ));
        sections.push((
            tr(
                cx,
                "And these would be disabled, as no version of them fits:",
                "Y se desactivarían estos, que no tienen una versión compatible:",
            )
            .into(),
            told(&repair.blockers),
        ));
        if let Some(plan) = &repair.plan {
            sections.push((
                tr(
                    cx,
                    "Without disabling any, only these can change:",
                    "Sin desactivar ninguno, solo pueden cambiar estos:",
                )
                .into(),
                changes(plan),
            ));
        }
        if !repair.hopeless.is_empty() {
            sections.push((
                tr(cx, "Not solved either way:", "Seguirían sin arreglo:").into(),
                told(&repair.hopeless),
            ));
        }
    } else {
        if let Some(plan) = &repair.plan {
            sections.push((
                tr(cx, "These would change:", "Cambiarían estos:").into(),
                changes(plan),
            ));
        }
        if !repair.unsolved.is_empty() {
            sections.push((
                tr(
                    cx,
                    "No version that solves these was found:",
                    "No se encontró una versión que arregle estos:",
                )
                .into(),
                told(&repair.unsolved),
            ));
        }
    }
    let notes = repair.full.as_ref().or(repair.plan.as_ref());
    let mut notes = notes
        .map(|plan| replacement_notes(plan, running, cx))
        .unwrap_or_default();
    if modpack && (repair.full.is_some() || !repair.unsolved.is_empty()) {
        notes.push(
            tr(
                cx,
                "Updating the whole modpack often solves conflicts like these.",
                "Actualizar el modpack entero suele arreglar conflictos como estos.",
            )
            .into(),
        );
    }
    if !notes.is_empty() {
        sections.push((tr(cx, "Keep in mind:", "Ten en cuenta:").into(), notes));
    }
    sections
}

impl Render for ConflictsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let Some(editor) = self.editor.upgrade() else {
            window.remove_window();
            return div().into_any_element();
        };
        if self.finished(editor.read(cx)) {
            window.remove_window();
            return div().into_any_element();
        }
        let (blocked, running, working, status, progress, can_abort, title, modpack) = {
            let editor = editor.read(cx);
            let state = &editor.conflicts;
            (
                editor.conflicts_blocked(),
                editor.game.is_active(&editor.name),
                state.working,
                editor.conflicts_status(cx).cloned(),
                state.progress.clone(),
                state
                    .control
                    .as_ref()
                    .is_some_and(DownloadControl::can_abort),
                localized_format!(cx, "Conflicts: {}", "Conflictos: {}", editor.name),
                editor
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.document.instance.modpack_id.is_some()),
            )
        };
        let mut root = div()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .font_family(crate::ui::typography::body(cx))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            });
        let footer = || {
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .flex_shrink_0()
        };
        // On its own line: beside the buttons it pushed them out of a small window.
        let told = status.map(|status| {
            div()
                .id("conflicts-status")
                .role(Role::Status)
                .aria_label(status.clone())
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(status)
        });
        let back = |cx: &mut Context<Self>| {
            button(
                "conflicts-back",
                tr(cx, "Back", "Volver"),
                working,
                |this: &mut Self, _, cx| this.ask(cx, InstanceEditor::conflicts_back),
                cx,
            )
            .debug_selector(|| "conflicts-back".into())
        };
        enum View {
            List,
            Disable(Vec<Section>, Vec<String>),
            Repair(Vec<Section>, Option<Way>, bool),
        }
        let view = match &editor.read(cx).conflicts.stage {
            Stage::List => View::List,
            Stage::Disable(mods) => View::Disable(
                vec![(
                    tr(
                        cx,
                        "These mods would be disabled:",
                        "Se desactivarían estos mods:",
                    )
                    .into(),
                    mods.iter().map(|(_, name)| name.clone()).collect(),
                )],
                mods.iter().map(|(file, _)| file.clone()).collect(),
            ),
            Stage::Repair(repair) => View::Repair(
                repair_sections(repair, running, modpack, cx),
                repair.plan.as_ref().map(Way::of_plan),
                repair.full.is_some(),
            ),
        };
        root = match view {
            _ if working => {
                let label = match &progress {
                    Some(value) if value.phase != mod_catalog::DownloadPhase::Matching => {
                        crate::mod_browser::progress_label(value, cx)
                    }
                    _ => tr(
                        cx,
                        "Looking for versions that work together…",
                        "Buscando versiones que funcionen juntas…",
                    )
                    .to_string(),
                };
                root.child(self.list(true, cx)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .id("conflicts-progress")
                                        .role(Role::Status)
                                        .aria_label(label.clone())
                                        .truncate()
                                        .text_size(crate::ui::typography::xs())
                                        .text_color(rgb(p.muted))
                                        .child(label),
                                )
                                .child(crate::ui::progress::bar("conflicts-bar", None, cx)),
                        )
                        .when(can_abort, |row| {
                            row.child(button(
                                "conflicts-cancel",
                                tr(cx, "Cancel", "Cancelar"),
                                false,
                                |this: &mut Self, _, cx| {
                                    this.ask(cx, |editor, cx| {
                                        if let Some(control) = &editor.conflicts.control {
                                            control.abort();
                                        }
                                        cx.notify();
                                    });
                                },
                                cx,
                            ))
                        }),
                )
            }
            View::List if self.findings.is_empty() => root
                .child(
                    div()
                        .id("conflicts-none")
                        .role(Role::Status)
                        .flex_1()
                        .child(tr(cx, "No conflicts left.", "Ya no hay conflictos.")),
                )
                .children(told),
            View::List => {
                let files = files(&self.findings);
                let way = self.findings.iter().filter_map(Way::of).max();
                let (off, update) = (files.clone(), files);
                root.child(self.list(blocked, cx))
                    .when(running, |root| {
                        root.child(
                            div()
                                .text_size(crate::ui::typography::xs())
                                .text_color(rgb(p.warning))
                                .child(tr(
                                    cx,
                                    "Close Minecraft to change these mods.",
                                    "Cierra Minecraft para cambiar estos mods.",
                                )),
                        )
                    })
                    .children(told)
                    .child(
                        footer()
                            .child(
                                button(
                                    "conflicts-disable-all",
                                    tr(cx, "Disable all", "Desactivar todos"),
                                    blocked,
                                    move |this: &mut Self, _, cx| {
                                        let files = off.clone();
                                        this.ask(cx, |editor, cx| {
                                            editor.disable_conflicts(files, true, cx)
                                        });
                                    },
                                    cx,
                                )
                                .debug_selector(|| "conflicts-disable-all".into()),
                            )
                            .when_some(way, |row, way| {
                                row.child(
                                    accent_button(
                                        "conflicts-update-all",
                                        match way {
                                            Way::Update => tr(cx, "Update all", "Actualizar todos"),
                                            _ => way.label(cx),
                                        },
                                        blocked,
                                        move |this: &mut Self, _, cx| {
                                            let files = update.clone();
                                            this.ask(cx, |editor, cx| {
                                                editor.solve_conflicts(
                                                    files,
                                                    way == Way::Enable,
                                                    cx,
                                                )
                                            });
                                        },
                                        cx,
                                    )
                                    .debug_selector(|| "conflicts-update-all".into()),
                                )
                            }),
                    )
            }
            View::Disable(sections, files) => root
                .child(sections_panel(&sections, None, false, cx))
                .child(
                    footer().child(back(cx)).child(
                        accent_button(
                            "conflicts-disable",
                            tr(cx, "Disable", "Desactivar"),
                            blocked,
                            move |this: &mut Self, _, cx| {
                                let files = files.clone();
                                this.ask(cx, |editor, cx| editor.turn_off(files, cx));
                            },
                            cx,
                        )
                        .debug_selector(|| "conflicts-disable".into()),
                    ),
                ),
            View::Repair(sections, plan, full) => {
                let take = |full: bool| {
                    move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                        this.ask(cx, |editor, cx| {
                            let Stage::Repair(repair) = &editor.conflicts.stage else {
                                return;
                            };
                            let plan = if full { &repair.full } else { &repair.plan };
                            if let Some(plan) = plan.clone() {
                                editor.apply_repair(plan, cx);
                            }
                        });
                    }
                };
                root.child(sections_panel(&sections, None, false, cx))
                    .child(
                        footer()
                            .child(back(cx))
                            .when(plan.is_some() && full, |row| {
                                row.child(
                                    button(
                                        "conflicts-careful",
                                        tr(cx, "Without disabling", "Sin desactivar"),
                                        blocked,
                                        take(false),
                                        cx,
                                    )
                                    .debug_selector(|| "conflicts-careful".into()),
                                )
                            })
                            .when(plan.is_some() || full, |row| {
                                row.child(
                                    accent_button(
                                        "conflicts-apply",
                                        match plan.filter(|_| !full) {
                                            Some(way) => way.label(cx),
                                            None => tr(
                                                cx,
                                                "Update and disable",
                                                "Actualizar y desactivar",
                                            ),
                                        },
                                        blocked,
                                        take(full),
                                        cx,
                                    )
                                    .debug_selector(|| "conflicts-apply".into()),
                                )
                            }),
                    )
            }
        };
        crate::platform::window_frame(title.into(), None, root, window, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests;
