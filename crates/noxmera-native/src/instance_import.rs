//! Import installed instances without blocking the render thread.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::{button, control},
};
use gpui::{
    Context, EventEmitter, FocusHandle, Render, RenderImage, Task, UniformListScrollHandle, Window,
    div, img, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::{
    InstanceStore,
    instance_import::{
        self, DetectedInstance, ImportPhase, ImportProgress, ImportStatus, ScanReport, Source,
        SourceIcon,
    },
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct Imported;
/// A modpack file (`.mrpack`, CurseForge ZIP) chosen in Import: the catalog of
/// its provider installs it.
pub struct ModpackFile(
    pub PathBuf,
    pub noxmera_core::mod_catalog::modpack::LocalModpack,
);
const CARD: f32 = 140.;
const STEP: f32 = 152.;
mod defender_hint;
mod link;
mod previews;
pub(crate) use link::remaining;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImportView {
    Launcher(Source),
    Zip,
}
pub struct ImportPanel {
    focus: FocusHandle,
    store: InstanceStore,
    report: ScanReport,
    selected: BTreeSet<usize>,
    /// The cards are one tab stop; arrows move `cursor`, Space/Enter select.
    cards_focus: gpui::FocusHandle,
    /// The «Import from» buttons: one Tab, arrows inside.
    sources_focus: gpui::FocusHandle,
    cursor: Option<usize>,
    imported: HashSet<PathBuf>,
    statuses: HashMap<PathBuf, ImportStatus>,
    view: Option<ImportView>,
    locations: noxmera_core::launcher_settings::ImportLocations,
    preferences: Option<gpui::Subscription>,
    refresh_pending: bool,
    archives: Vec<PathBuf>,
    scroll: UniformListScrollHandle,
    busy: bool,
    copying: bool,
    cancel: Arc<AtomicBool>,
    progress: Option<ImportProgress>,
    current: String,
    batch: (usize, usize),
    message: Option<String>,
    task: Option<Task<()>>,
    previews: previews::Previews,
    columns: usize,
    view_width: f32,
    /// Network for share links; set by the launcher (tests leave it unset).
    runtime: Option<crate::runtime::NetworkRuntime>,
    /// «Importar desde enlace», shown while no other source is chosen.
    link: Option<link::LinkImport>,
    /// Microsoft Defender status and the "speed up this import" hint.
    defender: defender_hint::Hint,
}
impl EventEmitter<Imported> for ImportPanel {}
impl EventEmitter<ModpackFile> for ImportPanel {}
impl Drop for ImportPanel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.previews.cancel.store(true, Ordering::Relaxed);
    }
}
use crate::i18n::tr;
impl ImportPanel {
    pub fn new(store: InstanceStore, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(store, cx);
        this.preferences = Some(
            cx.observe_global::<crate::settings::Preferences>(|this, cx| {
                let next = cx
                    .global::<crate::settings::Preferences>()
                    .0
                    .imports
                    .clone();
                if this.locations != next {
                    this.locations = next;
                    if this.busy {
                        this.refresh_pending = true;
                    } else {
                        this.refresh(cx);
                    }
                }
            }),
        );
        this.detect_defender(cx);
        this
    }
    fn empty(store: InstanceStore, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.clear_previews(cx)).detach();
        Self {
            focus: cx.focus_handle(),
            store,
            report: ScanReport::default(),
            selected: BTreeSet::new(),
            cards_focus: cx.focus_handle().tab_stop(true),
            sources_focus: cx.focus_handle(),
            cursor: None,
            imported: HashSet::new(),
            statuses: HashMap::new(),
            view: None,
            locations: cx
                .try_global::<crate::settings::Preferences>()
                .map(|p| p.0.imports.clone())
                .unwrap_or_default(),
            preferences: None,
            refresh_pending: false,
            archives: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            busy: false,
            copying: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: None,
            current: String::new(),
            batch: (0, 0),
            message: None,
            task: None,
            previews: Default::default(),
            columns: 1,
            view_width: CARD,
            runtime: None,
            link: None,
            defender: Default::default(),
        }
    }
    /// Recompute "Already imported" against the current library (instances may have been
    /// deleted or created since the scan) without scanning the source launcher again.
    pub(crate) fn recheck_imported(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.copying || self.report.instances.is_empty() {
            return;
        }
        let store = self.store.clone();
        let candidates = self.report.instances.clone();
        let work = cx
            .background_executor()
            .spawn(async move { instance_import::imported_statuses(&store, &candidates) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let Ok(statuses) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.busy || this.copying {
                    return;
                }
                this.imported = statuses.keys().cloned().collect();
                this.statuses = statuses;
                let imported = &this.imported;
                let instances = &this.report.instances;
                this.selected
                    .retain(|i| !imported.contains(&instances[*i].directory));
                cx.notify();
            });
        }));
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.view.is_none() {
            return;
        }
        self.busy = true;
        self.clear_previews(cx);
        self.message = None;
        let locations = self.locations.clone();
        let archives = self.archives.clone();
        let view = self.view.unwrap();
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let mut report = match view {
                ImportView::Launcher(source) => {
                    if let Some(path) = locations.get(source) {
                        match instance_import::scan(source, path) {
                            Ok(report) => report,
                            Err(error) => ScanReport {
                                instances: Vec::new(),
                                warnings: vec![error],
                            },
                        }
                    } else {
                        instance_import::detect_sources(&[source])
                    }
                }
                ImportView::Zip => ScanReport::default(),
            };
            for path in archives.into_iter().filter(|_| view == ImportView::Zip) {
                match instance_import::inspect_zip(&path) {
                    Ok(candidate) => report.merge(ScanReport {
                        instances: vec![candidate],
                        warnings: Vec::new(),
                    }),
                    Err(error) => report.merge(ScanReport {
                        instances: Vec::new(),
                        warnings: vec![format!(
                            "{}: {error}",
                            crate::ui::path_display::display(&path)
                        )],
                    }),
                }
            }
            let statuses = match instance_import::imported_statuses(&store, &report.instances) {
                Ok(statuses) => statuses,
                Err(error) => {
                    report.merge(ScanReport {
                        instances: Vec::new(),
                        warnings: vec![error],
                    });
                    HashMap::new()
                }
            };
            (report, statuses)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let (report, statuses) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.report = report;
                this.selected.clear();
                this.imported = statuses.keys().cloned().collect();
                this.statuses = statuses;
                this.busy = false;
                if this.refresh_pending {
                    this.refresh_pending = false;
                    this.refresh(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn choose_source(&mut self, source: Source, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.view = Some(ImportView::Launcher(source));
        self.report = ScanReport::default();
        self.selected.clear();
        self.message = None;
        self.scroll = UniformListScrollHandle::new();
        self.refresh(cx);
        cx.notify();
    }
    fn browse_zip(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.view != Some(ImportView::Zip) {
            self.report = ScanReport::default();
            self.selected.clear();
        }
        self.view = Some(ImportView::Zip);
        self.message = None;
        self.scroll = UniformListScrollHandle::new();
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                tr(
                    cx,
                    "Import a ZIP or a modpack (.mrpack, CurseForge ZIP)",
                    "Importar un ZIP o un modpack (.mrpack, ZIP de CurseForge)",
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
                            this.add_archive(path, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.message = Some(tr(
                            cx,
                            "Could not select ZIP.",
                            "No se pudo seleccionar el ZIP.",
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Modpack files go to their provider's catalog; instance ZIPs stay here.
    /// A ZIP or modpack dropped on the window: the ZIP view opens with it ready.
    pub fn import_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.view != Some(ImportView::Zip) {
            self.report = ScanReport::default();
            self.selected.clear();
        }
        self.view = Some(ImportView::Zip);
        self.message = None;
        self.scroll = UniformListScrollHandle::new();
        self.add_archive(path, cx);
        cx.notify();
    }
    fn add_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(kind) = noxmera_core::mod_catalog::modpack::local_modpack(&path) {
            cx.emit(ModpackFile(path, kind));
            return;
        }
        if !self.archives.contains(&path) {
            self.archives.push(path);
        }
        self.refresh(cx);
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected.is_empty() || self.defender.dialog.is_some() {
            return;
        }
        if self.needs_defender_hint(cx) {
            self.defender.dialog = Some(defender_hint::Dialog {
                stage: defender_hint::Stage::Intro,
                hide: false,
            });
            cx.notify();
            return;
        }
        let candidates: Vec<DetectedInstance> = self
            .selected
            .iter()
            .filter_map(|i| self.report.instances.get(*i))
            .cloned()
            .collect();
        if candidates.is_empty() {
            return;
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let store = self.store.clone();
        let renderer = cx.svg_renderer().clone();
        self.busy = true;
        self.copying = true;
        self.message = None;
        self.batch = (0, candidates.len());
        self.progress = None;
        let (sender, mut receiver) = tokio::sync::watch::channel(None);
        let work = cx.background_executor().spawn(async move {
            let mut imported = Vec::new();
            let mut errors = Vec::new();
            let total = candidates.len();
            for (index, candidate) in candidates.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let name = candidate.instance.name.clone();
                let _ = sender.send(Some((
                    index + 1,
                    total,
                    name.clone(),
                    ImportProgress::default(),
                )));
                match instance_import::import_instance(&store, &candidate, &cancel, |progress| {
                    let _ = sender.send(Some((index + 1, total, name.clone(), progress)));
                }) {
                    Ok(instance) => {
                        if let Some(icon) = &candidate.icon {
                            let result = match icon {
                                SourceIcon::Builtin(id) => store
                                    .set_icon(&instance.name, Some(id))
                                    .map_err(|e| e.to_string()),
                                _ => previews::normalized(icon, &renderer).and_then(|png| {
                                    let entry = noxmera_core::icons::IconStore::new(store.clone())
                                        .import_png(&instance.name, &png)?;
                                    store
                                        .set_icon(&instance.name, Some(&entry.id))
                                        .map_err(|e| e.to_string())
                                }),
                            };
                            if let Err(error) = result
                                && errors.len() < 20
                            {
                                errors.push(format!("{name}: Icon: {error}"));
                            }
                        }
                        imported.push(candidate.directory);
                    }
                    Err(error) => {
                        if errors.len() < 20 {
                            errors.push(format!("{name}: {error}"));
                        }
                    }
                }
            }
            let icons = noxmera_core::icons::IconStore::new(store).list().ok();
            (imported, errors, cancel.load(Ordering::Relaxed), icons)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while receiver.changed().await.is_ok() {
                let value = receiver.borrow_and_update().clone();
                if let Some((index, total, name, progress)) = value {
                    let _ = this.update(cx, |this, cx| {
                        this.batch = (index, total);
                        this.current = name;
                        this.progress = Some(progress);
                        cx.notify();
                    });
                }
            }
            let (imported, errors, cancelled, icons) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.copying = false;
                this.progress = None;
                if let Some(icons) = icons {
                    if cx
                        .try_global::<crate::instance_icons::IconLibrary>()
                        .is_none()
                    {
                        crate::instance_icons::init(this.store.clone(), vec![], cx);
                    }
                    crate::instance_icons::replace(icons, cx);
                }
                let count = imported.len();
                for path in imported {
                    this.statuses.insert(path.clone(), ImportStatus::Recorded);
                    this.imported.insert(path);
                }
                this.selected
                    .retain(|i| !this.imported.contains(&this.report.instances[*i].directory));
                let status = if cancelled {
                    tr(cx, "Cancelled", "Cancelado")
                } else {
                    tr(cx, "Finished", "Finalizado")
                };
                this.message = Some(format!(
                    "{status} | {}: {count}{}",
                    tr(cx, "Imported", "Importadas"),
                    if errors.is_empty() {
                        String::new()
                    } else {
                        format!("\n{}", errors.join("\n"))
                    }
                ));
                if count > 0 {
                    cx.emit(Imported);
                }
                if this.refresh_pending {
                    this.refresh_pending = false;
                    this.refresh(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

pub(crate) fn progress_label(state: &ImportProgress, cx: &gpui::App) -> String {
    let (scale, unit) = if state.total_bytes >= 1024 * 1024 * 1024 {
        (1073741824., "GiB")
    } else if state.total_bytes >= 1024 * 1024 {
        (1048576., "MiB")
    } else if state.total_bytes >= 1024 {
        (1024., "KiB")
    } else {
        (1., "B")
    };
    format!(
        "{:.1} / {:.1} {unit} | {:.0}% | {} / {} {}",
        state.copied_bytes as f64 / scale,
        state.total_bytes as f64 / scale,
        state.fraction() * 100.,
        state.copied_files,
        state.total_files,
        tr(cx, "files", "archivos")
    )
}
impl ImportPanel {
    /// ←→ (h/l) one card, ↑↓ (k/j) one row; Space or Enter select the card,
    /// like a click.
    fn cards_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.report.instances.len();
        if !self.cards_focus.is_focused(window) || self.busy || count == 0 {
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let columns = self.columns.max(1);
        let last = count - 1;
        let at = self.cursor.unwrap_or(0).min(last);
        let next = match event.keystroke.key.as_str() {
            "left" | "h" => at.saturating_sub(1),
            "right" | "l" => (at + 1).min(last),
            "up" | "k" => at.saturating_sub(columns),
            "down" | "j" => (at + columns).min(last),
            "home" => 0,
            "end" => last,
            "space" | "enter" => {
                if !self.selected.insert(at) {
                    self.selected.remove(&at);
                }
                at
            }
            _ => return,
        };
        self.cursor = Some(next);
        self.scroll
            .scroll_to_item(next / columns, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
}
impl Render for ImportPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let view = cx.entity().downgrade();
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let mut root = div()
            .id("instance-import")
            .relative()
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                if let Some(path) = crate::app::importable_archive(paths.paths()) {
                    this.import_archive(path, cx);
                    cx.stop_propagation();
                }
            }))
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .min_w_0();
        root = root.child(
            gpui::canvas(
                move |bounds, window, cx| {
                    let width = bounds.size.width.to_f64() as f32;
                    let _ = view.update(cx, |this, cx| {
                        if (this.view_width - width).abs() > 1. {
                            this.view_width = width;
                            cx.defer_in(window, |_, _, cx| cx.notify());
                        }
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        if !crate::platform::OWN_TITLEBAR {
            root = root.child(
                div()
                    .text_size(crate::ui::typography::xl())
                    .child(tr(cx, "Import", "Importar")),
            );
        }
        root = root.child(
            div()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(palette.muted))
                .child(tr(
                    cx,
                    "Close Minecraft before importing. Originals are kept.",
                    "Cierra Minecraft antes de importar. Se conservan los originales.",
                )),
        );
        // Narrow windows keep the source buttons on one row with short labels.
        let compact = self.view_width < 640.;
        let mut sources = crate::ui::zone::zone(div(), &self.sources_focus)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .flex_shrink_0();
        for (index, source) in Source::ALL.into_iter().enumerate() {
            let label = source.short_label();
            sources = sources.child(
                button(
                    ("import-source", index),
                    if compact {
                        label.to_owned()
                    } else {
                        format!("{} {label}", tr(cx, "Import from", "Importar de"))
                    },
                    self.busy,
                    move |this, _, cx| this.choose_source(source, cx),
                    cx,
                )
                .bg(rgb(if self.view == Some(ImportView::Launcher(source)) {
                    palette.selection
                } else {
                    palette.elevated
                })),
            );
        }
        sources = sources.child(
            button(
                "import-source-zip",
                if compact {
                    "ZIP".to_owned()
                } else {
                    tr(cx, "Import from ZIP", "Importar de ZIP")
                },
                self.busy,
                |this, _, cx| this.browse_zip(cx),
                cx,
            )
            .bg(rgb(if self.view == Some(ImportView::Zip) {
                palette.selection
            } else {
                palette.elevated
            })),
        );
        sources = sources.child(
            button(
                "import-source-link",
                if compact {
                    tr(cx, "Link", "Enlace")
                } else {
                    tr(cx, "Import from link", "Importar desde enlace")
                },
                self.busy,
                |this, _, cx| this.show_link(cx),
                cx,
            )
            .bg(rgb(if self.view.is_none() && self.link.is_some() {
                palette.selection
            } else {
                palette.elevated
            })),
        );
        root = root.child(sources);
        if self.view.is_none() && self.link.is_some() {
            return root.child(self.link_view(cx));
        }
        if self.view.is_none() {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap_3()
                    .child(div().text_size(crate::ui::typography::lg()).child(tr(
                        cx,
                        "Choose an import source",
                        "Elige el origen de la importación",
                    )))
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(palette.muted))
                            .child(tr(
                                cx,
                                "Launcher folders can be changed in Settings → Imports.",
                                "Puedes cambiar las carpetas en Ajustes → Importaciones.",
                            )),
                    ),
            );
        }
        let label = match self.view.unwrap() {
            ImportView::Launcher(source) => source.label(),
            ImportView::Zip => "ZIP",
        };
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(crate::ui::typography::sm())
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(format!(
                            "{label} | {}: {}",
                            tr(cx, "Detected", "Detectadas"),
                            self.report.instances.len()
                        )),
                )
                .child(
                    button(
                        "import-refresh",
                        tr(cx, "Refresh", "Actualizar"),
                        self.busy,
                        |this, _, cx| this.refresh(cx),
                        cx,
                    )
                    .flex_shrink_0(),
                ),
        );
        let columns = ((self.view_width + 12.) / STEP).floor().max(1.) as usize;
        if columns != self.columns {
            let first = (-self.scroll.0.borrow().base_handle.offset().y.to_f64() / 176.)
                .floor()
                .max(0.) as usize
                * self.columns;
            self.scroll
                .scroll_to_item(first / columns, gpui::ScrollStrategy::Top);
            self.columns = columns;
        }
        let previews_view = cx.entity().downgrade();
        let list = uniform_list(
            "import-list",
            self.report.instances.len().div_ceil(columns),
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                this.previews.visible_rows = range.clone();
                let view = previews_view.clone();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.ensure_previews(this.previews.visible_rows.clone(), this.columns, cx)
                    });
                });
                let palette = theme::palette(cx);
                range
                    .map(|row| {
                        let mut strip = div().h(px(176.)).w_full().flex().gap_3();
                        for column in 0..columns {
                            let index = row * columns + column;
                            let Some(candidate) = this.report.instances.get(index) else {
                                break;
                            };
                            let status = this.statuses.get(&candidate.directory).copied();
                            let selected = this.selected.contains(&index);
                            let reference = match &candidate.icon {
                                Some(SourceIcon::Builtin(id)) => Some(id.as_str()),
                                _ => None,
                            };
                            let fallback = crate::instance_icons::render(
                                reference,
                                candidate.instance.loader.as_deref(),
                                72.,
                                cx,
                            );
                            let artwork = div().size(px(72.)).flex_shrink_0().map(|tile| {
                                if let Some(image) = this.previews.images.get(&index) {
                                    tile.child(
                                        img(image.clone())
                                            .size_full()
                                            .object_fit(gpui::ObjectFit::Contain),
                                    )
                                } else {
                                    tile.child(fallback)
                                }
                            });
                            let tile = control(
                                ("import-card", index),
                                candidate.instance.name.clone(),
                                this.busy,
                                move |this, _, cx| {
                                    if !this.selected.insert(index) {
                                        this.selected.remove(&index);
                                    }
                                    cx.notify();
                                },
                                cx,
                            )
                            .debug_selector(move || format!("import-card-{index}"))
                            .tab_stop(false)
                            .aria_selected(selected)
                            .aria_description(format!(
                                "{} | {}",
                                candidate.instance.version,
                                crate::ui::path_display::display(&candidate.directory)
                            ))
                            .relative()
                            .size(px(CARD))
                            .p_2()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .border_color(rgb(if selected {
                                palette.focus
                            } else {
                                palette.border
                            }))
                            .bg(rgb(if selected {
                                palette.selection
                            } else {
                                palette.panel
                            }))
                            .when(
                                crate::ui::keyboard_focused(&this.cards_focus, window)
                                    && this.cursor.unwrap_or(0) == index,
                                |card| card.border_2().border_color(rgb(palette.focus)),
                            )
                            .child(artwork)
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
                                    .child(candidate.instance.name.clone()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_center()
                                    .text_size(crate::ui::typography::xs())
                                    .truncate()
                                    .text_color(rgb(palette.muted))
                                    .child(format!(
                                        "{} {}",
                                        candidate.instance.version,
                                        candidate.instance.loader.as_deref().unwrap_or("Vanilla")
                                    )),
                            )
                            .when(selected, |tile| {
                                tile.child(
                                    div()
                                        .absolute()
                                        .top(px(2.))
                                        .right(px(4.))
                                        .text_size(crate::ui::typography::xs())
                                        .text_color(rgb(palette.focus))
                                        .child("✓"),
                                )
                            });
                            strip = strip.child(
                                div()
                                    .w(px(CARD))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(tile)
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .text_size(crate::ui::typography::xs())
                                            .truncate()
                                            .text_color(rgb(
                                                if status == Some(ImportStatus::Recorded) {
                                                    palette.action
                                                } else {
                                                    palette.warning
                                                },
                                            ))
                                            .child(if status.is_some() {
                                                format!(
                                                    "{} {}",
                                                    if status == Some(ImportStatus::Recorded) {
                                                        "✓"
                                                    } else {
                                                        "!"
                                                    },
                                                    tr(cx, "Already imported", "Ya importada")
                                                )
                                            } else {
                                                String::new()
                                            }),
                                    ),
                            );
                        }
                        strip
                    })
                    .collect()
            }),
        )
        .with_tracked_scrollbars(&self.scroll)
        .track_focus(&self.cards_focus)
        .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
            this.cards_key(event, window, cx)
        }))
        .w_full()
        .flex_1()
        .min_h_0();
        root = root.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(list),
        );
        if self.busy && !self.copying {
            root = root.child(div().text_size(crate::ui::typography::sm()).child(tr(
                cx,
                "Detecting instances…",
                "Detectando instancias…",
            )));
        } else if self.report.instances.is_empty() {
            let text = if self.view == Some(ImportView::Zip) {
                tr(
                    cx,
                    "Choose a Prism/MultiMC instance ZIP above.",
                    "Elige arriba un ZIP de instancia Prism/MultiMC.",
                )
            } else {
                tr(
                    cx,
                    "No instances found. Check the folder in Settings → Imports.",
                    "No se encontraron instancias. Revisa la carpeta en Ajustes → Importaciones.",
                )
            };
            root = root.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(text),
            );
        }
        if !self.copying && (!self.report.warnings.is_empty() || self.message.is_some()) {
            root = root.child(
                div()
                    .id("import-messages")
                    .max_h(px(48.))
                    .overflow_y_scroll()
                    .with_scrollbars()
                    .text_size(crate::ui::typography::xs())
                    .child(
                        self.message
                            .clone()
                            .unwrap_or_else(|| self.report.warnings.join("\n")),
                    ),
            );
        }
        if self.copying {
            let state = self.progress.clone().unwrap_or_default();
            let fraction = state.fraction();
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(crate::ui::typography::sm())
                    .child(div().truncate().child(format!(
                        "{}/{} | {}",
                        self.batch.0, self.batch.1, self.current
                    )))
                    .child(crate::ui::progress::bar(
                        "import-progress",
                        Some(fraction),
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .truncate()
                            .child(match state.phase {
                                ImportPhase::Inspecting => {
                                    tr(cx, "Checking files…", "Revisando archivos…")
                                }
                                ImportPhase::Publishing => {
                                    tr(cx, "Finishing import…", "Finalizando importación…")
                                }
                                ImportPhase::Copying => progress_label(&state, cx),
                            }),
                    )
                    .when(state.phase == ImportPhase::Copying, |column| {
                        column.child(
                            div()
                                .text_size(crate::ui::typography::xs())
                                .truncate()
                                .child(state.file),
                        )
                    }),
            );
        }
        root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(button(
                    "import-select-all",
                    if self.selected.is_empty() {
                        tr(cx, "Select all", "Seleccionar todas")
                    } else {
                        tr(cx, "Deselect all", "Desmarcar todas")
                    },
                    self.busy || self.report.instances.is_empty(),
                    |this, _, cx| {
                        if this.selected.is_empty() {
                            this.selected.extend(
                                this.report
                                    .instances
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, c)| !this.imported.contains(&c.directory))
                                    .map(|(i, _)| i),
                            );
                        } else {
                            this.selected.clear();
                        }
                        cx.notify();
                    },
                    cx,
                ))
                .child(div().flex_1())
                .when(self.copying, |row| {
                    row.child(button(
                        "import-cancel",
                        crate::i18n::text(cx, "Cancel"),
                        self.cancel.load(Ordering::Relaxed),
                        |this, _, cx| {
                            this.cancel.store(true, Ordering::Relaxed);
                            cx.notify();
                        },
                        cx,
                    ))
                })
                .child(button(
                    "import-start",
                    format!(
                        "{} ({})",
                        tr(cx, "Import selected", "Importar seleccionadas"),
                        self.selected.len()
                    ),
                    self.busy || self.selected.is_empty(),
                    |this, _, cx| this.start(cx),
                    cx,
                )),
        )
        .children(self.render_defender_hint(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::LauncherPaths;
    use std::{fs, path::Path};

    fn fixture(root: &Path, name: &str) -> DetectedInstance {
        let folder = root.join(name);
        fs::create_dir_all(folder.join("mods")).unwrap();
        fs::write(folder.join("mods/example.jar"), b"fixture").unwrap();
        fs::write(
            folder.join("minecraftinstance.json"),
            format!(r#"{{"name":"{name}","gameVersion":"1.21.1","baseModLoader":null}}"#),
        )
        .unwrap();
        instance_import::scan(Source::CurseForge, &folder)
            .unwrap()
            .instances
            .remove(0)
    }
    fn init(root: &Path, cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root));
            crate::ui::input::init(cx);
        });
    }
    #[gpui::test]
    fn artwork_cache_follows_visible_cards_and_releases_when_hidden(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        let candidate = fixture(root.path(), "Artwork");
        image::RgbaImage::from_pixel(30, 30, image::Rgba([70, 120, 200, 255]))
            .save(candidate.directory.join("icon.png"))
            .unwrap();
        let candidate = instance_import::scan(Source::CurseForge, &candidate.directory)
            .unwrap()
            .instances
            .remove(0);
        let handle = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            let mut panel = ImportPanel::empty(
                InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera"))),
                cx,
            );
            panel.view = Some(ImportView::Launcher(Source::CurseForge));
            panel.report.instances = vec![candidate; 1000];
            panel
        });
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        draw(cx);
        draw(cx);
        handle
            .read_with(cx, |panel, _| {
                assert!(panel.previews.images.contains_key(&0));
                assert!(panel.previews.images.len() < 40);
            })
            .unwrap();
        handle
            .update(cx, |panel, _, _| {
                panel.scroll.scroll_to_item(100, gpui::ScrollStrategy::Top)
            })
            .unwrap();
        draw(cx);
        handle
            .read_with(cx, |panel, _| {
                assert!(!panel.previews.images.contains_key(&0));
                assert!(!panel.previews.images.is_empty());
                assert!(panel.previews.images.len() <= 128);
            })
            .unwrap();
        handle
            .update(cx, |panel, _, cx| panel.visible(false, cx))
            .unwrap();
        cx.run_until_parked();
        handle
            .read_with(cx, |panel, _| assert!(panel.previews.images.is_empty()))
            .unwrap();
    }
    #[gpui::test]
    fn import_panel_keeps_list_and_actions_visible_at_main_window_minimum(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        let candidate = fixture(root.path(), "Fixture");
        // The panel at the main window's minimum. The launcher's own 48 px title bar
        // (Windows, macOS) is inside that minimum; a native one stays outside, and the
        // panel shows its own "Import" title in that room instead.
        let extra = if crate::platform::OWN_TITLEBAR {
            0.
        } else {
            48.
        };
        let window = cx.open_window(gpui::size(px(452.), px(384. + extra)), |_, cx| {
            let mut panel = ImportPanel::empty(
                InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera"))),
                cx,
            );
            panel.view = Some(ImportView::Launcher(Source::CurseForge));
            panel.report.instances = vec![candidate; 1_000];
            panel.report.warnings = vec!["Unsupported custom profile\n".repeat(20)];
            panel
        });
        for copying in [false, true] {
            window
                .update(cx, |this, _, _| {
                    this.copying = copying;
                    this.busy = copying;
                    this.progress = copying.then_some(ImportProgress {
                        phase: ImportPhase::Copying,
                        copied_bytes: 50,
                        total_bytes: 100,
                        copied_files: 5,
                        total_files: 10,
                        file: "mods/fixture.jar".into(),
                    });
                    this.current = "Fixture".into();
                    this.batch = (1, 2);
                })
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
            window
                .read_with(cx, |this, _| {
                    let bounds = this.scroll.0.borrow().base_handle.bounds();
                    assert!(bounds.size.height > px(60.), "{bounds:?}");
                    assert!(bounds.bottom() < px(355. + extra), "{bounds:?}");
                })
                .unwrap();
        }
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(gpui::size(px(900.), px(600.)));
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let first = visual.debug_bounds("import-card-0").unwrap();
        let second = visual.debug_bounds("import-card-1").unwrap();
        assert_eq!(first.size, gpui::size(px(CARD), px(CARD)));
        assert_eq!(second.left() - first.left(), px(STEP));
        window
            .read_with(cx, |this, _| assert!(this.columns >= 5))
            .unwrap();
        window
            .update(cx, |this, _, _| {
                this.copying = false;
                this.busy = false;
                this.report = ScanReport::default();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
    #[gpui::test]
    fn source_buttons_filter_profiles_and_settings_changes_apply_without_restart(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        let prism = root.path().join("Prism");
        let prism_instance = prism.join("instances/Prism profile");
        fs::create_dir_all(prism_instance.join("minecraft")).unwrap();
        fs::write(
            prism_instance.join("instance.cfg"),
            "InstanceType=OneSix\nname=Prism profile\niconKey=Portrait\n",
        )
        .unwrap();
        fs::write(
            prism_instance.join("mmc-pack.json"),
            r#"{"formatVersion":1,"components":[{"uid":"net.minecraft","version":"1.21.1"}]}"#,
        )
        .unwrap();
        let curse = root.path().join("CurseForge");
        fs::create_dir_all(prism.join("icons")).unwrap();
        fs::write(prism.join("icons/Portrait.svg"), br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="#1970ff"/></svg>"##).unwrap();
        fixture(&curse, "CF profile");
        let mut prefs = noxmera_core::launcher_settings::LauncherSettings::default();
        prefs.imports.prism = Some(prism);
        prefs.imports.curseforge = Some(curse.clone());
        cx.update(|cx| cx.set_global(crate::settings::Preferences(prefs.clone())));
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        let window = cx.open_window(gpui::size(px(720.), px(480.)), |_, cx| {
            ImportPanel::new(store.clone(), cx)
        });
        window
            .read_with(cx, |this, _| {
                assert!(this.view.is_none());
                assert!(!this.busy);
                assert!(this.report.instances.is_empty());
            })
            .unwrap();
        window
            .update(cx, |this, _, cx| this.choose_source(Source::Prism, cx))
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert_eq!(this.report.instances.len(), 1);
                assert_eq!(this.report.instances[0].source, Source::Prism);
            })
            .unwrap();
        window
            .update(cx, |this, _, cx| {
                this.selected.insert(0);
                this.start(cx);
            })
            .unwrap();
        cx.run_until_parked();
        window.update(cx, |this, _, cx| this.refresh(cx)).unwrap();
        assert!(
            store
                .load("Prism profile")
                .unwrap()
                .instance
                .icon
                .as_deref()
                .is_some_and(|id| id.starts_with("custom:"))
        );
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert_eq!(
                    this.statuses[&this.report.instances[0].directory],
                    ImportStatus::Recorded
                )
            })
            .unwrap();
        window
            .update(cx, |this, _, cx| this.choose_source(Source::CurseForge, cx))
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert_eq!(this.report.instances.len(), 1);
                assert_eq!(this.report.instances[0].source, Source::CurseForge);
            })
            .unwrap();
        fixture(&curse, "New CF profile");
        prefs.imports.curseforge = Some(curse.join("New CF profile"));
        cx.update(|cx| cx.set_global(crate::settings::Preferences(prefs)));
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert_eq!(this.report.instances.len(), 1);
                assert_eq!(this.report.instances[0].instance.name, "New CF profile");
            })
            .unwrap();
        window
            .update(cx, |this, _, cx| this.choose_source(Source::MultiMC, cx))
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert!(this.report.instances.is_empty());
            })
            .unwrap();
    }
    #[gpui::test]
    fn zip_selection_restores_play_time_and_custom_icon_via_the_same_panel(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        let source = InstanceStore::new(LauncherPaths::new(root.path().join("Source")));
        source
            .create(&noxmera_core::Instance::new(
                "ZIP fixture".into(),
                "26.3".into(),
            ))
            .unwrap();
        source.record_play_time("ZIP fixture", 7200).unwrap();
        source.record_play_time("ZIP fixture", 45).unwrap();
        let pixels =
            image::RgbaImage::from_fn(128, 128, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(pixels.clone())
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let source_icons = noxmera_core::icons::IconStore::new(source.clone());
        let icon = source_icons
            .import_png("Exported picture", png.get_ref())
            .unwrap();
        source.set_icon("ZIP fixture", Some(&icon.id)).unwrap();
        let archive = root.path().join("Fixture.zip");
        instance_import::export_zip(
            &source,
            "ZIP fixture",
            &archive,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        fs::remove_file(source_icons.image_path(&icon.id).unwrap()).unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Destination")));
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            let mut panel = ImportPanel::empty(store.clone(), cx);
            panel.view = Some(ImportView::Zip);
            panel.report.instances = vec![instance_import::inspect_zip(&archive).unwrap()];
            panel
        });
        window
            .update(cx, |this, _, cx| {
                this.selected.insert(0);
                this.start(cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert_eq!(this.imported.len(), 1);
            })
            .unwrap();
        assert_eq!(store.load("ZIP fixture").unwrap().instance.version, "26.3");
        assert_eq!(
            store.play_time("ZIP fixture").unwrap(),
            source.play_time("ZIP fixture").unwrap()
        );
        let restored = store.load("ZIP fixture").unwrap().instance.icon.unwrap();
        let path = noxmera_core::icons::IconStore::new(store.clone())
            .image_path(&restored)
            .unwrap();
        assert_eq!(image::open(path).unwrap().to_rgba8(), pixels);
        assert_eq!(
            noxmera_core::icons::IconStore::new(store.clone())
                .list()
                .unwrap()
                .len(),
            1
        );
        // Deleting the copy and coming back to Import clears "Already imported".
        store.delete("ZIP fixture").unwrap();
        window
            .update(cx, |this, _, cx| this.recheck_imported(cx))
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(this.imported.is_empty());
                assert!(this.statuses.is_empty());
            })
            .unwrap();
    }
    #[gpui::test]
    fn import_selection_copies_only_selected_and_retains_result_for_navigation(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        let chosen = fixture(root.path(), "Chosen");
        let original_icon = chosen.directory.join("icon.png");
        image::RgbaImage::from_pixel(40, 40, image::Rgba([20, 160, 60, 255]))
            .save(&original_icon)
            .unwrap();
        let chosen = instance_import::scan(Source::CurseForge, &chosen.directory)
            .unwrap()
            .instances
            .remove(0);
        let original_bytes = fs::read(&original_icon).unwrap();
        let other = fixture(root.path(), "Other");
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            let mut panel = ImportPanel::empty(store.clone(), cx);
            panel.view = Some(ImportView::Launcher(Source::CurseForge));
            panel.report.instances = vec![chosen, other];
            panel
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(this.previews.images.contains_key(&0));
                assert!(this.previews.images.len() <= 128);
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let card = visual.debug_bounds("import-card-0").unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            let position = card.center();
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        window
            .update(cx, |this, _, cx| {
                assert!(this.selected.contains(&0));
                this.start(cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                assert_eq!(this.imported.len(), 1);
                assert!(this.selected.is_empty());
                assert!(this.message.as_ref().unwrap().contains('1'));
            })
            .unwrap();
        assert!(store.load("Chosen").is_ok());
        let icon = store.load("Chosen").unwrap().instance.icon.unwrap();
        let icon_path = noxmera_core::icons::IconStore::new(store.clone())
            .image_path(&icon)
            .unwrap();
        assert!(icon_path.is_file());
        assert_eq!(image::image_dimensions(icon_path).unwrap(), (128, 128));
        assert_eq!(fs::read(original_icon).unwrap(), original_bytes);
        assert!(store.load("Other").is_err());
        assert_eq!(
            fs::read(store.directory("Chosen").unwrap().join("mods/example.jar")).unwrap(),
            b"fixture"
        );
    }
    /// Import → ZIP: a modpack file goes to its catalog (event), an instance ZIP
    /// joins this panel's list.
    #[gpui::test]
    fn modpack_files_go_to_their_catalog_and_instance_zips_stay(cx: &mut gpui::TestAppContext) {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        let write = |name: &str, entry: &str| {
            let path = root.path().join(name);
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            zip.start_file(entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"{}").unwrap();
            zip.finish().unwrap();
            path
        };
        let mrpack = write("pack.mrpack", "modrinth.index.json");
        let curseforge = write("pack.zip", "manifest.json");
        let other = write("other.zip", "readme.txt");
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Data")));
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            ImportPanel::empty(store.clone(), cx)
        });
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        let panel = window.root(cx).unwrap();
        cx.update(|cx| {
            cx.subscribe(&panel, move |_, event: &ModpackFile, _| {
                seen.borrow_mut().push((event.0.clone(), event.1));
            })
            .detach();
        });
        window
            .update(cx, |this, _, cx| {
                this.add_archive(mrpack.clone(), cx);
                this.add_archive(curseforge.clone(), cx);
                this.add_archive(other.clone(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        use noxmera_core::mod_catalog::modpack::LocalModpack;
        assert_eq!(
            *events.borrow(),
            [
                (mrpack, LocalModpack::Modrinth),
                (curseforge, LocalModpack::CurseForge)
            ]
        );
        window
            .read_with(cx, |this, _| {
                assert_eq!(this.archives, std::slice::from_ref(&other))
            })
            .unwrap();
    }

    #[gpui::test]
    fn defender_hint_asks_before_launcher_import_and_remembers_dont_show(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        cx.update(|cx| {
            cx.set_global(crate::settings::Preferences(
                noxmera_core::launcher_settings::LauncherSettings::default(),
            ))
        });
        let chosen = fixture(root.path(), "Chosen");
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            let mut panel = ImportPanel::empty(store.clone(), cx);
            panel.view = Some(ImportView::Launcher(Source::CurseForge));
            panel.report.instances = vec![chosen];
            panel.selected.insert(0);
            panel.defender.status = defender_hint::Status::Active;
            panel
        });
        window.update(cx, |this, _, cx| this.start(cx)).unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(this.defender.dialog.is_some());
                assert!(!this.busy);
            })
            .unwrap();
        assert!(store.load("Chosen").is_err(), "nothing copied yet");
        // The dialog and its buttons fit the main window minimum.
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        for selector in [
            "defender-hint-skip",
            "defender-hint-guide",
            "defender-hint-hide",
        ] {
            let bounds = visual.debug_bounds(selector).unwrap();
            assert!(bounds.origin.x >= px(0.) && bounds.origin.y >= px(0.));
            assert!(bounds.bottom() <= px(440.) && bounds.right() <= px(640.));
        }
        window
            .update(cx, |this, _, cx| {
                this.defender.dialog.as_mut().unwrap().hide = true;
                this.finish_defender_hint(cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, cx| {
                assert!(this.defender.dialog.is_none());
                assert_eq!(this.imported.len(), 1);
                assert!(!this.needs_defender_hint(cx));
                assert!(
                    !cx.global::<crate::settings::Preferences>()
                        .0
                        .warn_defender_import
                );
            })
            .unwrap();
        assert!(store.load("Chosen").is_ok());
        let saved =
            noxmera_core::launcher_settings::LauncherSettings::load(store.paths().root()).unwrap();
        assert!(!saved.warn_defender_import);
    }

    #[gpui::test]
    fn defender_guide_waits_before_opening_then_only_offers_done(cx: &mut gpui::TestAppContext) {
        use defender_hint::Stage;
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        cx.update(|cx| {
            cx.set_global(crate::settings::Preferences(
                noxmera_core::launcher_settings::LauncherSettings::default(),
            ))
        });
        let chosen = fixture(root.path(), "Chosen");
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            let mut panel = ImportPanel::empty(store.clone(), cx);
            panel.view = Some(ImportView::Launcher(Source::CurseForge));
            panel.report.instances = vec![chosen];
            panel.selected.insert(0);
            panel.defender.status = defender_hint::Status::Active;
            panel
        });
        window
            .update(cx, |this, _, cx| {
                this.start(cx);
                this.show_defender_steps(cx);
                // Locked while the steps are read: nothing opens yet.
                this.open_windows_security(cx);
                assert_eq!(
                    this.defender.dialog.as_ref().unwrap().stage,
                    Stage::Steps { ready: false }
                );
            })
            .unwrap();
        cx.executor()
            .advance_clock(defender_hint::READ_DELAY - std::time::Duration::from_millis(100));
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert_eq!(
                    this.defender.dialog.as_ref().unwrap().stage,
                    Stage::Steps { ready: false }
                );
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let open = visual.debug_bounds("defender-hint-open").unwrap();
        assert!(open.bottom() <= px(440.) && open.right() <= px(640.));
        window
            .update(cx, |this, _, cx| {
                assert_eq!(
                    this.defender.dialog.as_ref().unwrap().stage,
                    Stage::Steps { ready: true }
                );
                this.open_windows_security(cx);
                assert_eq!(this.defender.dialog.as_ref().unwrap().stage, Stage::Opened);
            })
            .unwrap();
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some(crate::ui::path_display::display(
                &std::env::current_exe().unwrap()
            ))
        );
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        assert!(visual.debug_bounds("defender-hint-done").is_some());
        assert!(visual.debug_bounds("defender-hint-open").is_none());
        window
            .update(cx, |this, _, cx| this.finish_defender_hint(cx))
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |this, cx| {
                assert!(this.defender.dialog.is_none());
                assert_eq!(this.imported.len(), 1);
                assert!(
                    !cx.global::<crate::settings::Preferences>()
                        .0
                        .warn_defender_import
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn defender_hint_skips_zip_imports_and_inactive_defender(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), cx);
        cx.update(|cx| {
            cx.set_global(crate::settings::Preferences(
                noxmera_core::launcher_settings::LauncherSettings::default(),
            ))
        });
        let store = InstanceStore::new(LauncherPaths::new(root.path().join("Noxmera")));
        let window = cx.open_window(gpui::size(px(640.), px(440.)), |_, cx| {
            ImportPanel::empty(store.clone(), cx)
        });
        window
            .update(cx, |this, _, cx| {
                this.view = Some(ImportView::Launcher(Source::Prism));
                for status in [
                    defender_hint::Status::Unknown,
                    defender_hint::Status::Inactive,
                ] {
                    this.defender.status = status;
                    assert!(!this.needs_defender_hint(cx));
                }
                this.defender.status = defender_hint::Status::Active;
                assert!(this.needs_defender_hint(cx));
                this.view = Some(ImportView::Zip);
                assert!(!this.needs_defender_hint(cx));
            })
            .unwrap();
    }
}
