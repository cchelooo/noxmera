//! Crash assistant: after a session ends, a short notice over the console says in plain
//! words why Minecraft closed, with the best fix if one is clearly better. `window` has
//! all of them, `fixes` decides and `causes` words it. The editor owns the work, so
//! closing the window loses nothing. Mojang's 429, which is not a crash, is told here too.
use super::{InstanceEditor, Section};
use crate::{
    i18n::{localized_format, tr},
    theme,
    ui::button::{accent_button, button},
};
use fixes::{Action, Details, Fix, Options, icon_of_id};
use gpui::{Context, RenderImage, Role, Task, Window, WindowHandle, div, prelude::*, px, rgb};
use noxmera_core::{
    crash_analysis::{Analysis, Cause, Download, find_download},
    last_good::{self, Choice},
    mod_catalog::{self, CatalogApi, Compatibility, DownloadControl, DownloadProgress},
    mods::ModStore,
};
use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc};

mod causes;
mod fixes;
mod window;

#[derive(Default)]
pub(super) struct Crash {
    /// What the last session left: its crash cause or a Mojang 429 notice.
    analysis: Option<Analysis>,
    failed: bool,
    /// Catalog releases for the mods that are missing.
    downloads: Vec<Download>,
    /// The catalog has not answered yet.
    searching: bool,
    details: Option<Arc<Details>>,
    icons: HashMap<String, Arc<RenderImage>>,
    window: Option<WindowHandle<window::CrashWindow>>,
    working: bool,
    control: Option<DownloadControl>,
    progress: Option<DownloadProgress>,
    /// What the last fix did, or why it could not.
    status: Option<String>,
    /// Something was not as in the last session that closed well.
    changed: bool,
    look: Option<Task<()>>,
    read: Option<Task<()>>,
    fix: Option<Task<()>>,
    check: Option<Task<()>>,
}
/// What the notice says.
#[derive(Clone)]
pub(super) struct Told {
    analysis: Analysis,
    failed: bool,
    downloads: Vec<Download>,
    searching: bool,
    details: Option<Arc<Details>>,
    icons: HashMap<String, Arc<RenderImage>>,
    status: Option<String>,
}
impl Crash {
    /// Takes what the notice says and puts `told` in its place. Without a notice there is
    /// nothing to take: all of it starts with the analysis (`analyze_exit`).
    fn tell(&mut self, told: Option<Told>) -> Option<Told> {
        let old = self.analysis.take().map(|analysis| Told {
            analysis,
            failed: std::mem::take(&mut self.failed),
            downloads: std::mem::take(&mut self.downloads),
            searching: std::mem::take(&mut self.searching),
            details: self.details.take(),
            icons: std::mem::take(&mut self.icons),
            status: self.status.take(),
        });
        if let Some(told) = told {
            self.analysis = Some(told.analysis);
            self.failed = told.failed;
            self.downloads = told.downloads;
            self.searching = told.searching;
            self.details = told.details;
            self.icons = told.icons;
            self.status = told.status;
        }
        old
    }
    /// There is a notice on the console.
    pub(super) fn is_told(&self) -> bool {
        self.analysis.is_some()
    }
    #[cfg(test)]
    pub(super) fn is_explained(&self) -> bool {
        self.look.is_some()
    }
}
enum Done {
    /// It was so already.
    Nothing,
    /// What to tell in the mods list, and the change that it can undo.
    Changed(String, Option<u32>),
    /// Nothing was installed: other mods would stop working.
    WouldBreak,
}
type Work = Pin<Box<dyn Future<Output = Result<Done, String>>>>;
/// What will no longer be missing after a fix.
#[derive(Default)]
struct Solved {
    /// Mods that are back or downloaded, by ID.
    ids: Vec<String>,
    /// Files that no longer ask for anything.
    off: Vec<String>,
}

impl InstanceEditor {
    /// Leaves behind what was told about the last session.
    pub(super) fn forget_crash(&mut self, cx: &mut gpui::App) {
        for image in std::mem::take(&mut self.crash.icons).into_values() {
            crate::images::release(image, cx);
        }
        // Its window closes when it sees that there is nothing to tell.
        self.crash = Crash {
            window: self.crash.window.take(),
            ..Default::default()
        };
    }
    fn keep_logos(&mut self, logos: impl IntoIterator<Item = fixes::Logo>, cx: &mut Context<Self>) {
        for (key, icon) in logos {
            let image = Arc::new(RenderImage::new([image::Frame::new(icon)]));
            if let Some(old) = self.crash.icons.insert(key, image) {
                crate::images::release(old, cx);
            }
        }
    }

    /// Read what the session that just ended left behind, in the background.
    pub(crate) fn analyze_exit(&mut self, failed: bool, cx: &mut Context<Self>) {
        // The notice always describes the latest session only.
        self.forget_crash(cx);
        self.forget_last_good();
        // Its exit code says that it failed, but the player ended it.
        let failed = failed && !self.game.was_killed(&self.name);
        let Ok(directory) = self.store.directory(&self.name) else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { noxmera_core::crash_analysis::analyze(&directory, failed) });
        self.crash.look = Some(cx.spawn(async move |this, cx| {
            let analysis = work.await;
            let search = this.update(cx, |this, cx| {
                if analysis.is_empty() {
                    return None;
                }
                log::info!(
                    "Crash assistant: cause={} suspects={} missing={} rate_limited={}",
                    analysis.cause.as_ref().map_or("none", Cause::kind),
                    analysis.suspects.len(),
                    analysis.missing.len(),
                    analysis.mojang_rate_limited
                );
                this.crash.failed = analysis.failed(failed);
                let missing = !analysis.missing.is_empty();
                let files = analysis.suspects.iter().filter_map(|s| s.file.clone());
                let files = files.collect();
                this.crash.analysis = Some(analysis);
                if this.crash.failed {
                    this.look_back(Some(files), cx);
                }
                cx.notify();
                // GPUI tests stay offline and deterministic: no Modrinth lookup there.
                this.crash.searching = missing && !cfg!(test);
                this.crash.searching.then(|| this.search_missing())
            });
            let Ok(Some(mut request)) = search else {
                return;
            };
            let found = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.crash.searching = false;
                match found {
                    Ok(Ok((found, logos))) => {
                        // What it had says more than what the catalog shows.
                        let own = |key: &String| this.crash.icons.contains_key(key);
                        let logos: Vec<_> =
                            logos.into_iter().filter(|(key, _)| !own(key)).collect();
                        this.keep_logos(logos, cx);
                        this.crash.downloads = found;
                    }
                    Ok(Err(error)) => log::warn!("Crash assistant lookup failed: {error}"),
                    Err(_) => {}
                }
                cx.notify();
            });
        }));
    }
    /// Looks for the missing mods on Modrinth, to offer them.
    #[allow(clippy::type_complexity)]
    fn search_missing(
        &self,
    ) -> crate::runtime::Request<Result<(Vec<Download>, Vec<fixes::Logo>), String>> {
        let (store, name) = (self.store.clone(), self.name.clone());
        let analysis = self.crash.analysis.as_ref();
        let missing = analysis.map(|analysis| analysis.missing.clone());
        self.runtime.spawn(async move {
            let instance = store.load(&name).map_err(|e| e.to_string())?.instance;
            let compatibility = Compatibility::from_instance(&instance);
            let api = CatalogApi::new(store.paths());
            let mods = store.directory(&name).ok().map(|d| d.join("mods"));
            let (mut found, mut logos) = (vec![], vec![]);
            for item in missing.unwrap_or_default() {
                match find_download(&api, &compatibility, &item, mods.as_deref()).await {
                    Ok(Some(download)) => {
                        if let Some(url) = &download.choice.icon
                            && let Ok(icon) = crate::images::catalog_icon(url).await
                        {
                            logos.push((icon_of_id(&item.id), icon));
                        }
                        found.push(download);
                    }
                    Ok(None) => log::info!("Crash assistant: no catalog match for {}", item.id),
                    Err(error) => log::warn!("Crash assistant lookup failed: {error}"),
                }
            }
            Ok((found, logos))
        })
    }
    /// The mods may have changed: what is no longer so is not told any more.
    pub(super) fn refresh_crash(&mut self, cx: &mut Context<Self>) {
        let (Some(before), Some(editor)) = (self.crash.analysis.clone(), &self.editor) else {
            return;
        };
        let instance = &editor.document.instance;
        let (Some(loader), minecraft) = (instance.loader.clone(), instance.version.clone()) else {
            return;
        };
        let Ok(directory) = self.store.directory(&self.name) else {
            return;
        };
        let mut now = before.clone();
        let work = cx.background_executor().spawn(async move {
            let holds = now.still_holds(&directory.join("mods"), &loader, &minecraft);
            (holds, now)
        });
        self.crash.check = Some(cx.spawn(async move |this, cx| {
            let (holds, now) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.crash.working || this.crash.analysis.as_ref() != Some(&before) {
                    return;
                }
                if !holds {
                    this.leave_crash_behind(cx);
                } else if now != before {
                    this.crash.analysis = Some(now);
                    this.read_crash(cx);
                }
                cx.notify();
            });
        }));
    }
    /// The notice goes away without a launch: the player is told that it can be tried,
    /// unless it is already opening.
    fn leave_crash_behind(&mut self, cx: &mut Context<Self>) {
        self.forget_crash(cx);
        if self.crash_blocked() {
            return;
        }
        self.message = Some(tr(
            cx,
            "What made Minecraft close has changed. You can launch it again.",
            "Lo que hizo que Minecraft se cerrara ya cambió. Puedes volver a abrirlo.",
        ));
    }
    /// The settings were saved: `launch` when they are those of Java or its memory.
    pub(super) fn crash_settings_saved(&mut self, launch: bool, cx: &mut Context<Self>) {
        let cause = self.crash.analysis.as_ref().and_then(|a| a.cause.as_ref());
        if launch && matches!(cause, Some(Cause::JavaTooOld { .. } | Cause::OutOfMemory)) {
            self.leave_crash_behind(cx);
        }
    }
    /// Reads again the mods that the crash talks about, once it is known what changed.
    pub(super) fn read_crash(&mut self, cx: &mut Context<Self>) {
        let Some(analysis) = self.crash.analysis.clone().filter(|_| self.crash.failed) else {
            return;
        };
        let changed = self
            .since_last_good()
            .is_some_and(|found| !found.is_empty());
        if self.crash.changed && !changed && !self.crash.working {
            // All is as in the session that closed well: this crash is of something else.
            return self.leave_crash_behind(cx);
        }
        self.crash.changed |= changed;
        let found = self.since_last_good().cloned();
        let mods = ModStore::new(self.store.clone(), self.name.clone());
        let work = cx
            .background_executor()
            .spawn(async move { fixes::read(&mods, &analysis, found.as_deref()) });
        self.crash.read = Some(cx.spawn(async move |this, cx| {
            let (details, logos) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.keep_logos(logos, cx);
                this.crash.details = Some(Arc::new(details));
                cx.notify();
            });
        }));
    }
    fn crash_options(&self, cx: &gpui::App) -> Options {
        let (Some(analysis), Some(details)) = (&self.crash.analysis, &self.crash.details) else {
            return Options::default();
        };
        fixes::options(
            analysis,
            details,
            &self.crash.downloads,
            self.crash.searching,
            self.since_last_good().map(|found| &**found),
            cx,
        )
    }
    fn crash_blocked(&self) -> bool {
        self.busy || self.launching || self.game.is_active(&self.name)
    }

    /// Does what the button says. When nothing else is missing, Minecraft opens.
    fn fix_crash(&mut self, fix: Fix, cx: &mut Context<Self>) {
        if self.crash_blocked() {
            return;
        }
        let missing = self.crash.analysis.as_ref();
        let missing = missing.map_or(&[][..], |analysis| &analysis.missing);
        let (store, name) = (self.store.clone(), self.name.clone());
        let game = self.game.clone();
        let mods = ModStore::new(store.clone(), name.clone());
        match fix {
            Fix::Changes => self.open_last_good(cx),
            Fix::Repair(files) => self.find_versions(files, cx),
            // The notice, which is in the window of the settings, goes there by itself.
            Fix::Settings(_) => {}
            Fix::Return(changes) => {
                let details = self.crash.details.clone();
                let back = |id: &String| {
                    let change = details.as_ref()?.change_of(id)?;
                    changes.iter().find(|item| item.name() == change.name())
                };
                let ids = missing.iter().map(|item| &item.id);
                let solved = Solved {
                    ids: ids.filter(|id| back(id).is_some()).cloned().collect(),
                    ..Default::default()
                };
                let told: Vec<_> = changes.iter().map(|item| item.name().to_owned()).collect();
                let told = causes::listed(&told, cx);
                let text = localized_format!(
                    cx,
                    "{told}: as in the last session that closed well.",
                    "{told}: como en la última partida que cerró bien."
                );
                let work = cx.background_executor().spawn(async move {
                    let _reservation = game.reserve_modification(&name)?;
                    // The player may have done it by hand since.
                    let now = last_good::compare(&store, &name)?.unwrap_or_default();
                    let same = |item: &last_good::ModDifference| {
                        changes.iter().any(|change| {
                            (change.kind, change.name(), change.file())
                                == (item.kind, item.name(), item.file())
                        })
                    };
                    let left: Vec<_> = now.mods.into_iter().filter(same).collect();
                    if left.is_empty() {
                        return Ok(Done::Nothing);
                    }
                    let done = last_good::restore(&store, &name, &Choice::Mods(left))?;
                    Ok(Done::Changed(text, done.change))
                });
                self.run_fix(solved, Box::pin(work), None, cx);
            }
            Fix::Disable(files) => {
                let solved = Solved {
                    off: files.clone(),
                    ..Default::default()
                };
                let english = crate::i18n::is_english(cx);
                let work = cx.background_executor().spawn(async move {
                    let _reservation = game.reserve_modification(&name)?;
                    let folder = store.directory(&name).map_err(|e| e.to_string())?;
                    let there = |file: &String| folder.join("mods").join(file).exists();
                    let files: Vec<_> = files.into_iter().filter(there).collect();
                    if files.is_empty() {
                        return Ok(Done::Nothing);
                    }
                    let count = mods.disable_change(files)?;
                    let undo = mods.last_change().ok().flatten().map(|change| change.id);
                    let text = if english {
                        format!("Mods disabled: {count}.")
                    } else {
                        format!("Mods desactivados: {count}.")
                    };
                    Ok(Done::Changed(text, undo))
                });
                self.run_fix(solved, Box::pin(work), None, cx);
            }
            Fix::Enable(ids) => {
                let details = self.crash.details.as_ref();
                let files = details.map_or_else(Vec::new, |details| details.files_off(&ids));
                let count = files.len();
                let text =
                    localized_format!(cx, "Mods enabled: {count}.", "Mods activados: {count}.");
                let work = cx.background_executor().spawn(async move {
                    let _reservation = game.reserve_modification(&name)?;
                    let folder = store.directory(&name).map_err(|e| e.to_string())?;
                    // The player may have done it by hand since.
                    let there = |file: &String| folder.join("mods").join(file).exists();
                    let files: Vec<_> = files.into_iter().filter(there).collect();
                    if files.is_empty() {
                        return Ok(Done::Nothing);
                    }
                    mods.enable_change(files)?;
                    let undo = mods.last_change().ok().flatten().map(|change| change.id);
                    Ok(Done::Changed(text, undo))
                });
                let solved = Solved {
                    ids,
                    ..Default::default()
                };
                self.run_fix(solved, Box::pin(work), None, cx);
            }
            Fix::Download(ids) => {
                let own = self.crash.downloads.iter();
                let choices: Vec<_> = own
                    .filter(|download| ids.contains(&download.missing.id))
                    .map(|download| download.choice.clone())
                    .collect();
                let control = DownloadControl::default();
                self.crash.control = Some(control.clone());
                let (sender, progress) = tokio::sync::watch::channel(None);
                let english = crate::i18n::is_english(cx);
                let mut request = self.runtime.spawn(async move {
                    let instance = store.load(&name).map_err(|e| e.to_string())?.instance;
                    let compatibility = Compatibility::from_instance(&instance);
                    let api = CatalogApi::new(store.paths());
                    let plan = api
                        .plan(store.clone(), name, compatibility, choices)
                        .await?;
                    let progress = Arc::new(move |value| {
                        let _ = sender.send(Some(value));
                    });
                    let installed =
                        mod_catalog::install_missing(api, plan, store, game, control, progress);
                    let Some(count) = installed.await? else {
                        return Ok(Done::WouldBreak);
                    };
                    let undo = tokio::task::spawn_blocking(move || mods.last_change()).await;
                    let undo = undo.ok().and_then(|change| change.ok().flatten());
                    log::info!("Crash assistant installed {count} file(s)");
                    let text = if english {
                        format!("Files installed: {count}.")
                    } else {
                        format!("Archivos instalados: {count}.")
                    };
                    Ok(Done::Changed(text, undo.map(|change| change.id)))
                });
                let work = async move {
                    let result = (&mut request.handle).await;
                    result.unwrap_or_else(|_| Err("La descarga se interrumpió".into()))
                };
                let solved = Solved {
                    ids,
                    ..Default::default()
                };
                self.run_fix(solved, Box::pin(work), Some(progress), cx);
            }
        }
        cx.notify();
    }
    fn run_fix(
        &mut self,
        solved: Solved,
        work: Work,
        progress: Option<tokio::sync::watch::Receiver<Option<DownloadProgress>>>,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.message = None;
        self.crash.working = true;
        self.crash.status = None;
        self.crash.progress = None;
        self.crash.fix = Some(cx.spawn(async move |this, cx| {
            let follow = async {
                let Some(mut progress) = progress else {
                    return;
                };
                while progress.changed().await.is_ok() {
                    let value = progress.borrow_and_update().clone();
                    let _ = this.update(cx, |this, cx| {
                        this.crash.progress = value;
                        cx.notify();
                    });
                }
            };
            let (_, result) = futures::future::join(follow, work).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.crash.working = false;
                this.crash.control = None;
                this.crash.progress = None;
                match result {
                    Ok(done) => this.fixed(solved, done, cx),
                    Err(error) => {
                        this.crash.status = Some(crate::i18n::catalog_error(cx, &error));
                        // The mods may be others than those it was offered for.
                        this.refresh_crash(cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// The conflicts window looks for versions that work together and shows them before
    /// anything changes.
    fn find_versions(&mut self, files: Vec<String>, cx: &mut Context<Self>) {
        self.schedule_review(cx);
        self.open_conflicts(cx);
        self.repair_conflicts(files, cx);
    }
    /// The files that ask for these missing mods.
    fn asking_for(&self, ids: &[String]) -> Vec<String> {
        let missing = self.crash.analysis.iter().flat_map(|a| &a.missing);
        let asked = missing.filter(|item| ids.contains(&item.id));
        let files = asked.flat_map(|item| item.askers.iter().filter_map(|a| a.file.clone()));
        let mut files: Vec<_> = files.collect();
        files.sort();
        files.dedup();
        files
    }
    fn fixed(&mut self, solved: Solved, done: Done, cx: &mut Context<Self>) {
        match done {
            Done::Nothing => {}
            Done::Changed(text, undo) => {
                self.crash.status = Some(text.clone());
                self.mods
                    .update(cx, |mods, cx| mods.changed(text, undo, cx));
                self.schedule_review(cx);
            }
            Done::WouldBreak => {
                self.crash.status = Some(tr(
                    cx,
                    "That version would break other mods. Nothing was changed.",
                    "Esa versión rompería otros mods. No se cambió nada.",
                ));
                return self.find_versions(self.asking_for(&solved.ids), cx);
            }
        }
        if let Some(analysis) = &mut self.crash.analysis
            && !analysis.missing.is_empty()
        {
            for item in &mut analysis.missing {
                let off = |file: &Option<String>| {
                    file.as_ref().is_some_and(|file| solved.off.contains(file))
                };
                item.askers.retain(|asker| !off(&asker.file));
            }
            analysis
                .missing
                .retain(|item| !item.askers.is_empty() && !solved.ids.contains(&item.id));
            if !analysis.missing.is_empty() {
                // Opening now would only fail again.
                self.read_crash(cx);
                self.look_back(None, cx);
                return;
            }
        }
        // Tests cannot run a real launch.
        #[cfg(test)]
        {
            self.resumed_launches += 1;
            self.forget_crash(cx);
        }
        #[cfg(not(test))]
        self.launch(cx);
    }

    fn crash_notes(&self, cx: &gpui::App) -> (String, String) {
        self.crash
            .analysis
            .as_ref()
            .map_or_else(Default::default, |analysis| {
                let details = self.crash.details.as_deref();
                let (title, mut line) = causes::headline(analysis, details, cx);
                // Without a cause to act on, whether something changed is the best lead.
                if matches!(analysis.cause, Some(Cause::Unknown { .. }))
                    && let Some(found) = self.since_last_good()
                {
                    let changes = super::last_good::summary(found, chrono::Local::now(), cx);
                    line = format!("{}. {changes}", line.trim_end_matches('.'));
                }
                (title, line)
            })
    }
    /// What the work under way is doing.
    fn crash_progress(&self, cx: &gpui::App) -> Option<String> {
        self.crash.working.then(|| match &self.crash.progress {
            Some(value) => crate::mod_browser::progress_label(value, cx),
            None => tr(cx, "Fixing it…", "Arreglándolo…"),
        })
    }
    fn cancel_fix(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = &self.crash.control {
            control.abort();
        }
        cx.notify();
    }
    fn can_cancel_fix(&self) -> bool {
        let control = self.crash.control.as_ref();
        control.is_some_and(DownloadControl::can_abort)
    }
    fn open_report(&mut self, cx: &mut Context<Self>) {
        let report = self.crash.analysis.as_ref();
        let Some(report) = report.and_then(|analysis| analysis.report.clone()) else {
            return;
        };
        let opening = crate::platform::open_file(&report, cx);
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = opening.await {
                    log::warn!("Crash report: {error}");
                }
            })
            .detach();
    }

    fn best_fix(&self, best: Action, blocked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let Action { label, fix } = best;
        accent_button(
            "crash-assistant-fix",
            label,
            blocked,
            move |this: &mut Self, window: &mut Window, cx| match &fix {
                Fix::Settings(page) => {
                    this.show_settings_page(*page, cx);
                    this.open_section(Section::Settings, window, cx);
                }
                fix => this.fix_crash(fix.clone(), cx),
            },
            cx,
        )
        .debug_selector(|| "crash-assistant-fix".into())
    }
    /// The notice as it comes and goes.
    pub(super) fn crash_notice(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let slot = crate::ui::closing::Slot {
            swap: |this: &mut Self, told| this.crash.tell(told),
            closing: |this| &mut this.crash_leaving,
        };
        crate::ui::closing::bar(self, "crash-notice", slot, 12., window, cx, |this, cx| {
            this.crash_card(cx)
        })
    }
    /// The notice over the console: what happened, and one way out.
    fn crash_card(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let analysis = self.crash.analysis.as_ref()?;
        let p = theme::palette(cx);
        let (failed, blocked) = (self.crash.failed, self.crash_blocked());
        let options = self.crash_options(cx);
        let (title, line) = self.crash_notes(cx);
        let small = |id: &'static str, text: String, color: u32| {
            div()
                .id(id)
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(color))
                .child(text)
        };
        let working = self.crash_progress(cx);
        let first = options.rows.get(options.main.unwrap_or_default());
        let tile = first.map(|row| {
            let icon = row.icon.as_ref();
            let icon = icon.and_then(|icon| self.crash.icons.get(icon));
            crate::images::catalog_tile(&row.name, icon, px(32.), cx)
        });
        let limited = analysis.mojang_rate_limited && analysis.cause.is_some();
        let texts = div()
            .flex_1()
            .min_w(px(240.))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .child(title.clone()),
            )
            .child(match (working, self.crash.status.clone()) {
                (Some(text), _) => small("crash-assistant-working", text, p.muted),
                (None, Some(text)) => small("crash-assistant-status", text, p.warning),
                (None, None) => small("crash-assistant-cause", line.clone(), p.muted),
            })
            .when(limited, |texts| {
                let (title, line) = causes::rate_limit(analysis, cx);
                texts.child(small(
                    "crash-assistant-429",
                    format!("{title}. {line}"),
                    p.muted,
                ))
            });

        let mut buttons = div().flex().flex_wrap().gap_2();
        // Until both answer, a button could change under the pointer.
        let wanted = !analysis.missing.is_empty();
        let looking = failed
            && (self.crash.details.is_none()
                || wanted && self.crash.searching && options.best.is_none());
        let changes = self
            .since_last_good()
            .is_some_and(|found| found.count() > 0);
        if self.can_cancel_fix() {
            buttons = buttons.child(button(
                "crash-assistant-cancel",
                tr(cx, "Cancel", "Cancelar"),
                false,
                |this: &mut Self, _, cx| this.cancel_fix(cx),
                cx,
            ));
        } else if looking {
            buttons = buttons.child(button(
                "crash-assistant-looking",
                tr(cx, "Looking for a fix…", "Buscando arreglo…"),
                true,
                |_: &mut Self, _, _| {},
                cx,
            ));
        } else {
            let alone = options.best.is_none();
            let go = |id: &'static str, label: String, main: bool, cx: &mut Context<Self>| {
                let open = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    if id == "crash-assistant-options" {
                        this.open_crash(cx)
                    } else {
                        this.open_last_good(cx)
                    }
                };
                crate::ui::button::action_button(id, label, false, main, open, cx)
                    .debug_selector(move || id.into())
            };
            if !options.rows.is_empty() {
                let label = tr(cx, "See options", "Ver opciones");
                buttons = buttons.child(go("crash-assistant-options", label, alone, cx));
            } else {
                if analysis.report.is_some() {
                    buttons = buttons.child(button(
                        "crash-assistant-report",
                        tr(cx, "Open crash report", "Abrir informe de error"),
                        false,
                        |this: &mut Self, _, cx| this.open_report(cx),
                        cx,
                    ));
                }
                if failed && changes {
                    let label = tr(cx, "See changes", "Ver cambios");
                    buttons = buttons.child(go("crash-assistant-changes", label, alone, cx));
                }
            }
            if let Some(best) = options.best {
                buttons = buttons.child(self.best_fix(best, blocked, cx));
            }
        }
        Some(
            div()
                .id("crash-assistant")
                .debug_selector(|| "crash-assistant".into())
                .role(Role::Alert)
                .aria_label(format!("{title}. {line}"))
                .flex_shrink_0()
                .flex()
                .items_start()
                .gap_2()
                .p_3()
                .border_1()
                .border_color(rgb(if failed { p.danger } else { p.warning }))
                .bg(rgb(p.panel))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .children(tile)
                        .child(texts)
                        .child(buttons),
                )
                .child(
                    button(
                        "crash-assistant-hide",
                        "×",
                        self.crash.working,
                        |this: &mut Self, _, cx| {
                            this.forget_crash(cx);
                            cx.notify();
                        },
                        cx,
                    )
                    .aria_label(tr(cx, "Hide", "Ocultar"))
                    .border_0()
                    .bg(rgb(p.panel)),
                ),
        )
    }
}

#[cfg(test)]
mod tests;
