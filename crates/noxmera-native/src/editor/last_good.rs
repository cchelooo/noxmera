//! «Ayer funcionaba»: after a crash, what changed since the last session that closed well,
//! and the way back: a window with a row per change, opened from the crash notice. The
//! editor owns the work, so closing the window loses nothing.
use super::{InstanceEditor, conflicts::short, settings_view::tr};
use crate::{
    i18n::localized_format,
    theme,
    ui::{
        button::{accent_button, button, compact_button},
        scrollbars::ScrollbarExt as _,
    },
};
use chrono::{Local, TimeZone};
use gpui::{
    Context, FocusHandle, Focusable, RenderImage, Role, ScrollHandle, Subscription, Task,
    WeakEntity, Window, WindowHandle, div, prelude::*, px, rgb,
};
use noxmera_core::{
    InstanceDocument, InstanceSettings,
    last_good::{self, Choice, Comparison, Kind, ModDifference, SettingDifference},
};
use std::sync::Arc;

/// Rows drawn; the way back covers the rest too.
const MAX_ROWS: usize = 100;
/// Names told in a line.
const NAMES: usize = 3;

#[derive(Default)]
pub(super) struct LastGood {
    window: Option<WindowHandle<LastGoodWindow>>,
    found: Option<Arc<Comparison>>,
    /// Files the crash report points at.
    suspects: Vec<String>,
    working: bool,
    status: Option<String>,
    /// Something returned from here, and it can be taken back.
    undo: bool,
    look: Option<Task<()>>,
    task: Option<Task<()>>,
}

enum Change {
    /// What returns, with its name when it is only one thing.
    Return(Choice, Option<String>),
    Undo,
}

/// `ayer a las 22:14`.
pub(super) fn day(when: u64, now: chrono::DateTime<Local>, cx: &gpui::App) -> String {
    let time = i64::try_from(when).ok();
    let Some(time) = time.and_then(|time| Local.timestamp_opt(time, 0).single()) else {
        return String::new();
    };
    let clock = time.format("%H:%M");
    let days = now.date_naive().signed_duration_since(time.date_naive());
    match days.num_days() {
        0 => localized_format!(cx, "today at {clock}", "hoy a las {clock}"),
        1 => localized_format!(cx, "yesterday at {clock}", "ayer a las {clock}"),
        _ => {
            let date = time.format("%d/%m/%Y");
            localized_format!(cx, "{date} at {clock}", "el {date} a las {clock}")
        }
    }
}
/// The whole versions when the short ones would read the same.
fn versions(before: &str, after: &str) -> String {
    let (old, new) = (short(before), short(after));
    if old == new {
        format!("{before} → {after}")
    } else {
        format!("{old} → {new}")
    }
}
pub(super) fn told(item: &ModDifference, cx: &gpui::App) -> String {
    let version = |side: &Option<last_good::Side>| {
        let version = side.as_ref().map(|side| side.entry.version.clone());
        version.unwrap_or_default()
    };
    let (before, after) = (version(&item.before), version(&item.after));
    match item.kind {
        Kind::Updated if item.before.is_none() => tr(cx, "Updated", "Actualizado").to_string(),
        Kind::Updated => {
            let versions = versions(&before, &after);
            localized_format!(cx, "Updated: {versions}", "Actualizado: {versions}")
        }
        Kind::Downgraded => {
            let versions = versions(&before, &after);
            localized_format!(
                cx,
                "Older version: {versions}",
                "Versión más antigua: {versions}"
            )
        }
        Kind::Added => tr(cx, "New: it was not there", "Nuevo: antes no estaba").to_string(),
        Kind::Repeated => tr(
            cx,
            "Repeated: this mod was already in another file",
            "Repetido: este mod ya estaba en otro archivo",
        )
        .to_string(),
        Kind::Enabled => tr(cx, "Enabled: it was off", "Activado: antes no lo estaba").to_string(),
        Kind::Removed => tr(cx, "No longer there", "Ya no está").to_string(),
        Kind::Disabled => tr(cx, "Disabled", "Desactivado").to_string(),
    }
}
fn action(kind: Kind, cx: &gpui::App) -> gpui::SharedString {
    match kind {
        Kind::Updated | Kind::Downgraded => tr(cx, "Go back", "Volver"),
        Kind::Added | Kind::Repeated | Kind::Enabled => tr(cx, "Disable", "Desactivar"),
        Kind::Removed => tr(cx, "Recover", "Recuperar"),
        Kind::Disabled => tr(cx, "Enable", "Activar"),
    }
}
fn setting_told(setting: &SettingDifference, cx: &gpui::App) -> String {
    match setting {
        SettingDifference::LoaderVersion { before, after } => {
            localized_format!(
                cx,
                "Loader: {before} → {after}",
                "Loader: {before} → {after}"
            )
        }
        SettingDifference::Java { .. } => tr(cx, "Another Java", "Otro Java").to_string(),
        SettingDifference::Memory { before, after } => {
            let memory = |value: &Option<u32>| {
                value.map_or_else(
                    || tr(cx, "the general one", "la general").to_string(),
                    |value| format!("{value} MB"),
                )
            };
            let (before, after) = (memory(before), memory(after));
            localized_format!(
                cx,
                "Maximum RAM: {before} → {after}",
                "RAM máxima: {before} → {after}"
            )
        }
        SettingDifference::JavaArguments => {
            tr(cx, "Other Java arguments", "Otros argumentos de Java").to_string()
        }
    }
}
fn settings_name(cx: &gpui::App) -> String {
    tr(cx, "Instance settings", "Ajustes de la instancia").to_string()
}
fn files_name(count: usize, cx: &gpui::App) -> String {
    if count == 1 {
        tr(cx, "1 mod settings file", "1 archivo de ajustes de mods").to_string()
    } else {
        localized_format!(
            cx,
            "{count} mod settings files",
            "{count} archivos de ajustes de mods"
        )
    }
}
/// The first names, and how many more there are.
pub(super) fn some(names: &[String], total: usize, cx: &gpui::App) -> String {
    let first = names.iter().take(NAMES).cloned().collect::<Vec<_>>();
    let first = first.join(", ");
    match total.saturating_sub(NAMES) {
        0 => first,
        more => localized_format!(cx, "{first} and {more} more", "{first} y {more} más"),
    }
}
/// All of it in a line, for a crash whose cause is not known.
pub(super) fn summary(found: &Comparison, now: chrono::DateTime<Local>, cx: &gpui::App) -> String {
    let when = day(found.when, now, cx);
    if let Some((before, after)) = &found.moved {
        return localized_format!(
            cx,
            "The last session that closed well ({when}) was with {before}, and now it is {after}.",
            "La última partida que cerró bien ({when}) fue con {before}, y ahora es {after}."
        );
    }
    if found.is_empty() {
        return localized_format!(
            cx,
            "No mod or setting has changed since the last session that closed well ({when}).",
            "No cambió ningún mod ni ajuste desde la última partida que cerró bien ({when})."
        );
    }
    let names = names(found, cx);
    let names = some(&names, names.len(), cx);
    localized_format!(
        cx,
        "Changed since the last session that closed well ({when}): {names}.",
        "Cambió desde la última partida que cerró bien ({when}): {names}."
    )
}
/// All that changed, by name.
pub(super) fn names(found: &Comparison, cx: &gpui::App) -> Vec<String> {
    let pack = found
        .pack
        .as_ref()
        .map(|_| tr(cx, "the modpack", "el modpack").to_string());
    let mods = found.mods.iter().map(|m| m.name().to_owned());
    let mut names: Vec<_> = pack.into_iter().chain(mods).collect();
    if !found.settings.is_empty() {
        names.push(settings_name(cx).to_lowercase());
    }
    if !found.files.is_empty() {
        names.push(files_name(found.files.len(), cx));
    }
    names
}

impl InstanceEditor {
    /// Compares again with the last good session; `suspects` are the files that a new
    /// crash points at.
    pub(super) fn look_back(&mut self, suspects: Option<Vec<String>>, cx: &mut Context<Self>) {
        if let Some(suspects) = suspects {
            self.last_good.suspects = suspects;
            self.last_good.status = None;
            self.last_good.undo = false;
        } else if self.last_good.found.is_none() || self.last_good.working {
            return;
        }
        let (store, name) = (self.store.clone(), self.name.clone());
        let work = cx
            .background_executor()
            .spawn(async move { last_good::compare(&store, &name) });
        self.last_good.look = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(found) => {
                        if let Some(found) = &found {
                            log::info!(
                                "Since the last good session: {} mod(s), {} setting(s), {} file(s)",
                                found.mods.len(),
                                found.settings.len(),
                                found.files.len()
                            );
                        }
                        this.last_good.found = found.map(Arc::new);
                    }
                    Err(error) => log::warn!("Last good session: {error}"),
                }
                this.read_crash(cx);
                cx.notify();
            });
        }));
    }
    /// A new session leaves the previous comparison behind.
    pub(super) fn forget_last_good(&mut self) {
        self.last_good.found = None;
        self.last_good.look = None;
    }

    /// What the last comparison found.
    pub(super) fn since_last_good(&self) -> Option<&Arc<Comparison>> {
        self.last_good.found.as_ref()
    }

    pub(super) fn open_last_good(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.last_good.window
            && handle.entity(cx).is_ok()
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
            return;
        }
        let editor = cx.entity();
        let title = window_title(&self.name, cx);
        let bounds = gpui::Bounds::centered(None, gpui::size(px(720.), px(460.)), cx);
        crate::window_state::open_in(
            "last-good",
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
                let view = cx.new(|cx| LastGoodWindow::new(&editor, cx));
                view.focus_handle(cx).focus(window, cx);
                view
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.last_good.window = Some(handle),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }

    fn last_good_blocked(&self) -> bool {
        self.busy || self.launching || self.game.is_active(&self.name)
    }
    fn change_last_good(&mut self, change: Change, cx: &mut Context<Self>) {
        if self.last_good_blocked() {
            return;
        }
        self.busy = true;
        self.last_good.working = true;
        self.last_good.status = None;
        let (store, game, name) = (self.store.clone(), self.game.clone(), self.name.clone());
        let work = cx.background_executor().spawn(async move {
            let _reservation = game.reserve_modification(&name)?;
            let (one, restored) = match change {
                Change::Return(choice, one) => {
                    (one, Some(last_good::restore(&store, &name, &choice)?))
                }
                Change::Undo => {
                    last_good::undo(&store, &name)?;
                    (None, None)
                }
            };
            let found = last_good::compare(&store, &name)?.unwrap_or_default();
            let document = store.load(&name).map_err(|e| e.to_string())?;
            Ok::<_, String>((one, restored, found, document))
        });
        self.last_good.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.last_good.working = false;
                match result {
                    Ok((one, restored, found, document)) => {
                        let left = found.count();
                        let text = match (&restored, one) {
                            (None, _) => tr(
                                cx,
                                "Undone: everything is as it was before going back.",
                                "Deshecho: todo está como antes de volver.",
                            )
                            .to_string(),
                            (Some(_), Some(one)) => localized_format!(
                                cx,
                                "{one}: as in the last session that closed well.",
                                "{one}: como en la última partida que cerró bien."
                            ),
                            (Some(_), None) if left == 0 => tr(
                                cx,
                                "The instance is as in the last session that closed well.",
                                "La instancia está como en la última partida que cerró bien.",
                            )
                            .to_string(),
                            (Some(_), None) => localized_format!(
                                cx,
                                "All that could return did; not the ones left here ({left}).",
                                "Volvió todo lo que se podía; no lo que queda aquí ({left})."
                            ),
                        };
                        // The list can only undo its part.
                        let undo = restored
                            .as_ref()
                            .filter(|done| done.files == 0 && !done.settings)
                            .and_then(|done| done.change);
                        this.last_good.undo = restored.is_some();
                        this.last_good.found = Some(Arc::new(found));
                        this.last_good.status = Some(text.clone());
                        this.mods
                            .update(cx, |mods, cx| mods.changed(text, undo, cx));
                        this.show_document(document, cx);
                        this.schedule_review(cx);
                        this.read_crash(cx);
                    }
                    Err(error) => {
                        this.last_good.status = Some(crate::i18n::catalog_error(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Shows the settings that returned. A form with unsaved changes stays as it is.
    fn show_document(&mut self, document: InstanceDocument, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if editor.document.revision() == document.revision() {
            return;
        }
        if editor.draft == InstanceSettings::from(&editor.document.instance) {
            self.set_document(document, cx);
        } else {
            editor.document = document;
        }
    }
}

fn window_title(name: &str, cx: &gpui::App) -> String {
    localized_format!(cx, "It worked before: {name}", "Ayer funcionaba: {name}")
}

pub(super) struct LastGoodWindow {
    editor: WeakEntity<InstanceEditor>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    found: Option<Arc<Comparison>>,
    /// The logo of each mod, in the order of the comparison.
    icons: Vec<Option<Arc<RenderImage>>>,
    load: Option<Task<()>>,
    _observer: Subscription,
}
impl Focusable for LastGoodWindow {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl LastGoodWindow {
    fn new(editor: &gpui::Entity<InstanceEditor>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.release_icons(cx)).detach();
        let observer = cx.observe(editor, |this, editor, cx| {
            this.show(editor.read(cx).last_good.found.clone(), cx);
            cx.notify();
        });
        let mut this = Self {
            editor: editor.downgrade(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            found: None,
            icons: vec![],
            load: None,
            _observer: observer,
        };
        this.show(editor.read(cx).last_good.found.clone(), cx);
        this
    }
    fn release_icons(&mut self, cx: &mut gpui::App) {
        for image in self.icons.drain(..).flatten() {
            crate::images::release(image, cx);
        }
    }
    fn show(&mut self, found: Option<Arc<Comparison>>, cx: &mut Context<Self>) {
        let same = match (&self.found, &found) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (old, new) => old.is_none() && new.is_none(),
        };
        if same {
            return;
        }
        self.release_icons(cx);
        self.found = found.clone();
        let Some(found) = found else {
            self.load = None;
            return;
        };
        let work = cx.background_executor().spawn(async move {
            let icons = found.mods.iter().take(MAX_ROWS).map(|item| {
                let bytes = item.side().and_then(last_good::Side::icon)?;
                crate::images::decode_icon(bytes, 32).ok()
            });
            icons.collect::<Vec<_>>()
        });
        self.load = Some(cx.spawn(async move |this, cx| {
            let icons = work.await;
            let _ = this.update(cx, |this, cx| {
                this.release_icons(cx);
                let image = |icon| Arc::new(RenderImage::new([image::Frame::new(icon)]));
                this.icons = icons.into_iter().map(|icon| icon.map(image)).collect();
                cx.notify();
            });
        }));
    }
    fn ask(&self, change: Change, cx: &mut Context<Self>) {
        let _ = self
            .editor
            .update(cx, |editor, cx| editor.change_last_good(change, cx));
    }

    fn row(
        &self,
        index: usize,
        title: String,
        notes: Vec<(String, bool)>,
        go: Option<(gpui::SharedString, Choice)>,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = theme::palette(cx);
        let texts: Vec<_> = notes.iter().map(|(text, _)| text.as_str()).collect();
        let label = format!("{title} | {}", texts.join(" | "));
        let image = self.icons.get(index).and_then(Option::as_ref);
        let name = title.clone();
        div()
            .id(("last-good", index))
            .role(Role::ListItem)
            .aria_label(label)
            .flex()
            .items_center()
            .gap_3()
            .p_2()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(crate::images::catalog_tile(&title, image, px(32.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(title))
                    .children(notes.into_iter().map(|(text, warns)| {
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(if warns { p.warning } else { p.muted }))
                            .child(text)
                    })),
            )
            .children(go.map(|(label, choice)| {
                let described = name.clone();
                compact_button(
                    ("last-good-return", index),
                    label,
                    blocked,
                    move |this: &mut Self, _, cx| {
                        this.ask(Change::Return(choice.clone(), Some(name.clone())), cx);
                    },
                    cx,
                )
                .aria_description(described)
            }))
    }
    fn list(
        &self,
        found: &Comparison,
        suspects: &[String],
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = theme::palette(cx);
        let fixed = found.moved.is_none();
        let mut rows = vec![];
        for (index, item) in found.mods.iter().take(MAX_ROWS).enumerate() {
            let mut notes = vec![(told(item, cx), false)];
            if item
                .file()
                .is_some_and(|file| suspects.iter().any(|s| s == file))
            {
                let text = tr(
                    cx,
                    "The crash report points at this mod",
                    "El informe del error señala a este mod",
                );
                notes.push((text.to_string(), true));
            }
            if !item.can_return() {
                let text = tr(
                    cx,
                    "The file it had was not kept: it cannot return from here",
                    "No se conserva el archivo que tenía: no puede volver desde aquí",
                );
                notes.push((text.to_string(), true));
            }
            let go = (fixed && item.can_return())
                .then(|| (action(item.kind, cx), Choice::Mods(vec![item.clone()])));
            rows.push(self.row(index, item.name().to_owned(), notes, go, blocked, cx));
        }
        let more = found.mods.len().saturating_sub(MAX_ROWS);
        // After every mod, so that no logo falls on them.
        let after = found.mods.len();
        if let Some(pack) = &found.pack {
            let (before, now) = (&pack.before, &pack.after);
            let updated = localized_format!(
                cx,
                "Updated: {before} → {now}",
                "Actualizado: {before} → {now}"
            );
            let how = if pack.can_return {
                tr(
                    cx,
                    "It returns with everything else",
                    "Vuelve junto con todo lo demás",
                )
            } else {
                tr(
                    cx,
                    "Its list of files was not kept: only its mods and settings return",
                    "No se conserva su lista de archivos: solo vuelven sus mods y ajustes",
                )
            };
            let notes = vec![(updated, false), (how.to_string(), !pack.can_return)];
            rows.insert(
                0,
                self.row(after + 2, "Modpack".into(), notes, None, blocked, cx),
            );
        }
        let back = || tr(cx, "Go back", "Volver");
        let (settings, files) = (back(), back());
        if !found.settings.is_empty() {
            let lines = found.settings.iter();
            let notes = lines.map(|item| (setting_told(item, cx), false)).collect();
            let go = fixed.then_some((settings, Choice::Settings));
            rows.push(self.row(after, settings_name(cx), notes, go, blocked, cx));
        }
        if !found.files.is_empty() {
            let base = |path: &String| path.rsplit('/').next().unwrap_or(path).to_owned();
            let names: Vec<_> = found.files.iter().take(NAMES).map(base).collect();
            let notes = vec![(some(&names, found.files.len(), cx), false)];
            let title = files_name(found.files.len(), cx);
            let go = fixed.then_some((files, Choice::Files));
            rows.push(self.row(after + 1, title, notes, go, blocked, cx));
        }
        let content = div()
            .flex()
            .flex_col()
            .w_full()
            .children(rows)
            .when(more > 0, |list| {
                list.child(
                    div()
                        .p_2()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(localized_format!(
                            cx,
                            "And {more} more mods",
                            "Y {more} mods más"
                        )),
                )
            });
        div()
            .debug_selector(|| "last-good-list".into())
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(rgb(p.border))
            .overflow_hidden()
            .child(
                div()
                    .id("last-good-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .with_tracked_scrollbars(&self.scroll)
                    .child(content),
            )
    }
}

impl Render for LastGoodWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let Some(editor) = self.editor.upgrade() else {
            window.remove_window();
            return div().into_any_element();
        };
        let (blocked, running, working, mut status, undo, suspects, title) = {
            let editor = editor.read(cx);
            let state = &editor.last_good;
            (
                editor.last_good_blocked(),
                editor.game.is_active(&editor.name),
                state.working,
                state.status.clone(),
                state.undo,
                state.suspects.clone(),
                window_title(&editor.name, cx),
            )
        };
        let launch = crate::global::launch_gate::launch_label(&editor.read(cx).name, cx);
        let launch = crate::i18n::text(cx, launch);
        let small = |id: &'static str, text: String, color: u32| {
            div()
                .id(id)
                .role(Role::Status)
                .aria_label(text.clone())
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(color))
                .child(text)
        };
        let found = self.found.clone().unwrap_or_default();
        let returns = found.moved.is_none()
            && (found.mods.iter().any(ModDifference::can_return)
                || !found.settings.is_empty()
                || !found.files.is_empty());
        let newer = found
            .mods
            .iter()
            .any(|item| matches!(item.kind, Kind::Added | Kind::Repeated | Kind::Enabled));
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
        if found.count() > 0 {
            let when = day(found.when, Local::now(), cx);
            root = root
                .child(div().flex_shrink_0().child(localized_format!(
                    cx,
                    "The last session that closed well was {when}. Changed since then:",
                    "La última partida que cerró bien fue {when}. Desde entonces cambió:"
                )))
                .child(self.list(&found, &suspects, blocked, cx));
        } else {
            // With nothing left to show, what happened is the only text.
            let text = status.take().filter(|_| !working).unwrap_or_else(|| {
                tr(
                    cx,
                    "Nothing is different from the last session that closed well.",
                    "Nada es distinto de la última partida que cerró bien.",
                )
                .to_string()
            });
            root = root.child(
                div()
                    .id("last-good-nothing")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .flex_1()
                    .min_h_0()
                    .child(text),
            );
        }
        if let Some((before, now)) = &found.moved {
            let text = localized_format!(
                cx,
                "It was {before} and now it is {now}: there is no way back from here.",
                "Era {before} y ahora es {now}: desde aquí no se puede volver."
            );
            root = root.child(small("last-good-moved", text, p.warning));
        } else if working {
            let text = tr(cx, "Going back…", "Volviendo…").to_string();
            root = root.child(small("last-good-working", text, p.muted));
        } else if running {
            let text = tr(
                cx,
                "Close Minecraft to go back.",
                "Cierra Minecraft para volver atrás.",
            );
            root = root.child(small("last-good-running", text.to_string(), p.warning));
        } else if let Some(status) = status {
            root = root.child(small("last-good-status", status, p.muted));
        } else if newer && returns {
            let text = if found.pack.as_ref().is_some_and(|pack| pack.can_return) {
                tr(
                    cx,
                    "Mods the modpack brought are removed; yours are only disabled.",
                    "Se quitan los mods que trajo el modpack; los tuyos solo se desactivan.",
                )
            } else {
                tr(
                    cx,
                    "New mods are disabled, not deleted.",
                    "Los mods nuevos se desactivan, no se borran.",
                )
            };
            root = root.child(small("last-good-note", text.to_string(), p.muted));
        }
        let mut footer = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .flex_shrink_0();
        if undo {
            footer = footer.child(
                button(
                    "last-good-undo",
                    tr(cx, "Undo", "Deshacer"),
                    blocked,
                    |this: &mut Self, _, cx| this.ask(Change::Undo, cx),
                    cx,
                )
                .debug_selector(|| "last-good-undo".into()),
            );
        }
        let play = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let _ = this.editor.update(cx, |editor, cx| editor.launch(cx));
            window.remove_window();
        };
        footer = if returns {
            footer
                .when(undo, |row| {
                    row.child(
                        button("last-good-play", launch.clone(), blocked, play, cx)
                            .debug_selector(|| "last-good-play".into()),
                    )
                })
                .child(
                    accent_button(
                        "last-good-all",
                        tr(cx, "Put it all back", "Volver a como estaba"),
                        blocked,
                        |this: &mut Self, _, cx| {
                            this.ask(Change::Return(Choice::Everything, None), cx)
                        },
                        cx,
                    )
                    .debug_selector(|| "last-good-all".into()),
                )
        } else {
            footer.child(
                accent_button("last-good-play", launch, blocked, play, cx)
                    .debug_selector(|| "last-good-play".into()),
            )
        };
        root = root.child(footer);
        crate::platform::window_frame(title.into(), None, root, window, cx).into_any_element()
    }
}

#[cfg(test)]
pub(super) mod tests;
