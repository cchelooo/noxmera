//! Before launching a modpack whose "Missing Mods Checker" list names files that
//! only exist on CurseForge: explain it, download what CurseForge allows and pick
//! the rest up from the Downloads folder after the user gets them in the browser.
//! Minecraft starts once nothing is missing (or when the user chooses to play).
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{runtime::NetworkRuntime, theme, ui::button::button};
use gpui::{App, Context, Render, Role, Task, Window, div, prelude::*, px, rgb};
use noxmera_core::{
    InstanceStore,
    mod_catalog::{
        CatalogApi,
        checker_files::{self, CheckerDownload, CheckerFile},
    },
};
use std::time::Duration;

type Launch = Box<dyn FnOnce(&mut App)>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Resolving,
    Ready,
    Downloading {
        done: usize,
        total: usize,
    },
    /// Waiting for browser downloads to appear in the Downloads folder.
    Waiting,
}

pub struct CheckerWindow {
    focus: gpui::FocusHandle,
    store: InstanceStore,
    name: String,
    runtime: NetworkRuntime,
    pending: Vec<CheckerFile>,
    items: Vec<CheckerDownload>,
    phase: Phase,
    message: Option<String>,
    launch: Option<Launch>,
    /// This window, so finishing can close it outside its own render.
    handle: Option<gpui::AnyWindowHandle>,
    task: Option<Task<()>>,
    watch: Option<Task<()>>,
}

/// A green that reads on dark and light themes (the palette has no success color).
pub(crate) fn success(palette: &theme::Palette) -> u32 {
    let background = palette.background;
    let luminance = ((background >> 16) & 0xff) + ((background >> 8) & 0xff) + (background & 0xff);
    if luminance < 3 * 0x80 {
        0x4ade80
    } else {
        0x15803d
    }
}

use crate::i18n::tr;

/// Files the instance's checker list still needs; empty when there is no list.
pub fn pending(store: &InstanceStore, name: &str) -> Vec<CheckerFile> {
    store
        .directory(name)
        .ok()
        .and_then(|directory| checker_files::pending_checker_files(&directory).ok())
        .unwrap_or_default()
}

/// Open the window for `name`; `launch` starts the game without checking again.
pub fn open(
    store: InstanceStore,
    name: String,
    pending: Vec<CheckerFile>,
    runtime: NetworkRuntime,
    launch: Launch,
    cx: &mut App,
) {
    let title: gpui::SharedString = format!(
        "{}: {name}",
        tr(
            cx,
            "Missing CurseForge files",
            "Faltan archivos de CurseForge"
        )
    )
    .into();
    let bounds = gpui::Bounds::centered(None, gpui::size(px(620.), px(520.)), cx);
    crate::window_state::open(
        "checker-files",
        cx,
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            window_min_size: Some(gpui::size(px(460.), px(360.))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title),
                appears_transparent: crate::platform::OWN_TITLEBAR,
                ..Default::default()
            }),
            app_id: Some("com.noxmera.native".into()),
            ..Default::default()
        },
        move |window, cx| {
            crate::platform::configure_window(window);
            let handle = Some(window.window_handle());
            let view =
                cx.new(|cx| CheckerWindow::new(store, name, pending, runtime, launch, handle, cx));
            // The CurseForge lookup starts with the real window only (tests stay offline).
            view.update(cx, |this, cx| this.resolve(cx));
            let focus = view.read(cx).focus.clone();
            focus.focus(window, cx);
            view
        },
        |result, _| {
            if let Err(error) = result {
                log::warn!("Could not open the CurseForge files window: {error}");
            }
        },
    );
}

impl CheckerWindow {
    fn new(
        store: InstanceStore,
        name: String,
        pending: Vec<CheckerFile>,
        runtime: NetworkRuntime,
        launch: Launch,
        handle: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            store,
            name,
            runtime,
            pending,
            items: Vec::new(),
            phase: Phase::Resolving,
            message: None,
            launch: Some(launch),
            handle,
            task: None,
            watch: None,
        }
    }

    fn resolve(&mut self, cx: &mut Context<Self>) {
        let api = CatalogApi::new(self.store.paths());
        let pending = self.pending.clone();
        let mut request = self
            .runtime
            .spawn(async move { api.resolve_checker_files(pending).await });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "CurseForge request interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(items) => {
                        log::info!(
                            "CurseForge files: {} pending, {} resolved, {} automatic",
                            this.pending.len(),
                            items.len(),
                            items.iter().filter(|item| item.automatic).count()
                        );
                        this.items = items;
                        this.phase = Phase::Ready;
                        // Files downloaded with "Open" are picked up right away too.
                        this.start_watch(cx);
                    }
                    Err(error) => {
                        this.phase = Phase::Ready;
                        this.message = Some(crate::i18n::message(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Listed files CurseForge did not resolve (lookup failed or file gone):
    /// still missing, offered only as a link to their page.
    fn unresolved(&self) -> Vec<&CheckerFile> {
        self.pending
            .iter()
            .filter(|file| {
                !self
                    .items
                    .iter()
                    .any(|item| item.file.file_id == file.file_id)
            })
            .collect()
    }

    fn remaining(&self) -> Vec<&CheckerDownload> {
        match self.store.directory(&self.name) {
            Ok(directory) => checker_files::remaining_checker_files(&directory, &self.items),
            Err(_) => self.items.iter().collect(),
        }
    }

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(launch) = self.launch.take() {
            cx.defer(launch);
        }
        window.remove_window();
    }

    /// Browser-only files still missing. "Download and play" waits for them: it
    /// downloads the rest and starts the game, so they come first.
    fn browser_missing(&self) -> usize {
        self.remaining()
            .iter()
            .filter(|item| !item.automatic)
            .count()
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready || self.items.is_empty() || self.browser_missing() > 0 {
            return;
        }
        let Ok(directory) = self.store.directory(&self.name) else {
            return;
        };
        let items = self.items.clone();
        let total = items.iter().filter(|item| item.automatic).count();
        self.phase = Phase::Downloading { done: 0, total };
        self.message = None;
        let (sender, mut progress) = tokio::sync::watch::channel(0usize);
        let mut request = self.runtime.spawn(async move {
            checker_files::download_checker_files(&directory, &items, |done, _, _| {
                let _ = sender.send(done);
            })
            .await
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            loop {
                tokio::select! {
                    changed = progress.changed() => {
                        if changed.is_err() { break; }
                        let done = *progress.borrow_and_update();
                        if this.update(cx, |this, cx| {
                            this.phase = Phase::Downloading { done, total };
                            cx.notify();
                        }).is_err() { return; }
                    }
                    _ = &mut request.handle => break,
                }
            }
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(count)) => {
                        log::info!("CurseForge files: downloaded {count}");
                        this.after_downloads(cx);
                    }
                    // Back to Ready: the button retries what is still missing.
                    Ok(Err(error)) => {
                        this.phase = Phase::Ready;
                        this.message = Some(crate::i18n::message(cx, &error));
                    }
                    Err(_) => {
                        this.phase = Phase::Ready;
                        this.message = Some("La descarga se interrumpió".into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Close this window, then start the game (outside any render or update of it).
    fn finish(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Ready;
        self.watch = None;
        let launch = self.launch.take();
        let handle = self.handle;
        cx.defer(move |cx| {
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            if let Some(launch) = launch {
                launch(cx);
            }
        });
    }

    /// Open the browser for what CurseForge does not allow and watch Downloads.
    fn after_downloads(&mut self, cx: &mut Context<Self>) {
        let remaining: Vec<_> = self.remaining().into_iter().cloned().collect();
        self.phase = Phase::Waiting;
        if remaining.is_empty() && self.unresolved().is_empty() {
            self.finish(cx);
            return;
        }
        for item in remaining.iter().filter(|item| !item.automatic) {
            cx.open_url(&item.file.page);
        }
        self.start_watch(cx);
        cx.notify();
    }

    fn start_watch(&mut self, cx: &mut Context<Self>) {
        let Ok(directory) = self.store.directory(&self.name) else {
            return;
        };
        let downloads = self.store.paths().downloads();
        let items = self.items.clone();
        self.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let (directory, downloads, items) =
                    (directory.clone(), downloads.clone(), items.clone());
                let placed = cx
                    .background_executor()
                    .spawn(async move {
                        checker_files::adopt_checker_files(&downloads, &directory, &items)
                    })
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        if let Ok(placed) = &placed
                            && !placed.is_empty()
                        {
                            log::info!(
                                "CurseForge files: picked up {} from Downloads",
                                placed.len()
                            );
                        }
                        cx.notify();
                        let done = this.remaining().is_empty() && this.unresolved().is_empty();
                        // After "Download and play", the last arrival starts the game.
                        if done && this.phase == Phase::Waiting {
                            this.finish(cx);
                        }
                        !done
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }
}

impl Render for CheckerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let remaining = self.remaining();
        let unresolved: Vec<CheckerFile> = if self.phase == Phase::Resolving {
            vec![]
        } else {
            self.unresolved().into_iter().cloned().collect()
        };
        let ready_to_play =
            self.phase != Phase::Resolving && remaining.is_empty() && unresolved.is_empty();
        let browser = remaining.iter().filter(|item| !item.automatic).count();
        let manual = browser + unresolved.len();
        let intro = tr(
            cx,
            "This modpack needs files that are only on CurseForge, so Modrinth could not include them. Files whose authors only allow browser downloads come first: download each with Open and Noxmera picks it up from your Downloads folder. Then Download and play gets the rest for you.",
            "Este modpack necesita archivos que solo están en CurseForge, por eso Modrinth no pudo incluirlos. Primero van los que sus autores solo permiten bajar desde el navegador: descárgalos con Abrir y Noxmera los recoge de tu carpeta Descargas. Después, Descargar y jugar baja el resto por ti.",
        );
        let status = match self.phase {
            Phase::Resolving => tr(
                cx,
                "Looking them up on CurseForge…",
                "Buscándolos en CurseForge…",
            ),
            Phase::Downloading { done, total } => {
                if crate::i18n::is_english(cx) {
                    format!("Downloading {done}/{total}…")
                } else {
                    format!("Descargando {done}/{total}…")
                }
            }
            Phase::Waiting => {
                let folder = crate::ui::path_display::display(&self.store.paths().downloads());
                if crate::i18n::is_english(cx) {
                    format!(
                        "Download the {manual} file(s) left in the browser pages that opened. Waiting for them in {folder}…"
                    )
                } else {
                    format!(
                        "Descarga los {manual} archivo(s) que faltan en las páginas que se abrieron. Esperándolos en {folder}…"
                    )
                }
            }
            Phase::Ready if ready_to_play => tr(cx, "Everything is in place.", "Ya está todo."),
            Phase::Ready if browser > 0 => {
                let automatic = remaining.len() - browser;
                if crate::i18n::is_english(cx) {
                    format!(
                        "{} missing. First download the {browser} marked Browser with Open; Download and play gets the other {automatic} once they are in.",
                        remaining.len() + unresolved.len()
                    )
                } else {
                    format!(
                        "Faltan {}. Primero descarga los {browser} marcados como Navegador con Abrir; Descargar y jugar baja los otros {automatic} cuando estén.",
                        remaining.len() + unresolved.len()
                    )
                }
            }
            Phase::Ready => {
                let automatic = remaining.iter().filter(|item| item.automatic).count();
                if crate::i18n::is_english(cx) {
                    format!(
                        "{} missing: {automatic} download automatically, {manual} need your browser.",
                        remaining.len() + unresolved.len()
                    )
                } else {
                    format!(
                        "Faltan {}: {automatic} se descargan solos y {manual} necesitan tu navegador.",
                        remaining.len() + unresolved.len()
                    )
                }
            }
        };
        let mut list = div()
            .id("checker-files-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .with_scrollbars()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border));
        for (index, file) in unresolved.iter().enumerate() {
            let page = file.page.clone();
            list = list.child(
                div()
                    .id(("checker-unresolved", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(file.display_name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.warning))
                            .child(tr(cx, "Manual", "Manual")),
                    )
                    .child(button(
                        ("checker-open-unresolved", index),
                        tr(cx, "Open", "Abrir"),
                        false,
                        move |_: &mut Self, _, cx| cx.open_url(&page),
                        cx,
                    )),
            );
        }
        // Every file keeps its row (browser ones first, so they are never below
        // the fold); a placed file shows "Downloaded" instead of its action.
        let mut ordered: Vec<&CheckerDownload> = self.items.iter().collect();
        ordered.sort_by_key(|item| item.automatic);
        let done_color = success(&p);
        for (index, item) in ordered.iter().enumerate() {
            let page = item.file.page.clone();
            let done = !remaining
                .iter()
                .any(|missing| missing.file.file_id == item.file.file_id);
            let (label, color) = match (done, item.automatic) {
                (true, _) => (tr(cx, "Downloaded ✓", "Descargado ✓"), done_color),
                (false, true) => (tr(cx, "Automatic", "Automático"), p.muted),
                (false, false) => (tr(cx, "Browser", "Navegador"), p.warning),
            };
            list = list.child(
                div()
                    .id(("checker-file", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .min_h(px(48.))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(if done { p.muted } else { p.text }))
                            .child(item.file.display_name.clone()),
                    )
                    .child(
                        div()
                            .id(("checker-state", index))
                            .role(Role::Status)
                            .flex_shrink_0()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(color))
                            .child(label),
                    )
                    .when(!item.automatic && !done, |row| {
                        row.child(button(
                            ("checker-open", index),
                            tr(cx, "Open", "Abrir"),
                            false,
                            move |_: &mut Self, _, cx| cx.open_url(&page),
                            cx,
                        ))
                    }),
            );
        }
        if self.phase == Phase::Resolving {
            list = list.child(div().p_3().child(crate::ui::progress::loading(
                "checker-resolving",
                tr(
                    cx,
                    "Looking them up on CurseForge…",
                    "Buscándolos en CurseForge…",
                ),
                cx,
            )));
        }
        let busy = matches!(self.phase, Phase::Resolving | Phase::Downloading { .. });
        let progress = match self.phase {
            Phase::Downloading { done, total } if total > 0 => {
                Some(Some(done as f32 / total as f32))
            }
            Phase::Downloading { .. } | Phase::Waiting => Some(None),
            _ => None,
        };
        let mut actions = div().flex().flex_wrap().justify_end().gap_2();
        actions = actions.child(button(
            "checker-cancel",
            tr(cx, "Cancel", "Cancelar"),
            false,
            |_: &mut Self, window, _| window.remove_window(),
            cx,
        ));
        if ready_to_play {
            actions = actions.child(button(
                "checker-play",
                tr(cx, "Play", "Jugar"),
                false,
                |this: &mut Self, window, cx| this.play(window, cx),
                cx,
            ));
        } else {
            actions = actions
                .child(button(
                    "checker-play-anyway",
                    tr(cx, "Play without them", "Jugar sin ellos"),
                    busy,
                    |this: &mut Self, window, cx| this.play(window, cx),
                    cx,
                ))
                .child(
                    button(
                        "checker-install",
                        tr(cx, "Download and play", "Descargar y jugar"),
                        busy || self.phase == Phase::Waiting
                            || self.items.is_empty()
                            || browser > 0,
                        |this: &mut Self, _, cx| this.install(cx),
                        cx,
                    )
                    .debug_selector(|| "checker-install".into()),
                );
        }
        let body = div()
            .id("checker-files")
            .debug_selector(|| "checker-files".into())
            .role(Role::Dialog)
            .track_focus(&self.focus)
            .on_action(|_: &crate::CloseWindow, window, _| window.remove_window())
            .on_key_down(crate::shortcuts::close_on_escape)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(intro),
            )
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .child(crate::i18n::shown(cx, &status)),
            )
            .children(
                progress.map(|fraction| crate::ui::progress::bar("checker-progress", fraction, cx)),
            )
            .child(list)
            .children(self.message.clone().map(|message| {
                crate::ui::motion::notice(
                    &message,
                    div()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(p.danger))
                        .child(crate::i18n::text(cx, message.as_str())),
                    cx,
                )
            }))
            .child(actions);
        crate::platform::window_frame(
            tr(
                cx,
                "Missing CurseForge files",
                "Faltan archivos de CurseForge",
            )
            .into(),
            None,
            body,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn window_lists_missing_files_and_never_launches_on_its_own_while_unresolved(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        store
            .create(&noxmera_core::Instance::new("Pack".into(), "1.20.1".into()))
            .unwrap();
        let directory = store.directory("Pack").unwrap();
        std::fs::create_dir_all(directory.join("config")).unwrap();
        std::fs::write(
            directory.join("config/missing_mods_checker.json"),
            r#"[{"displayName":"Balm","pattern":"balm.jar","url":"https://www.curseforge.com/minecraft/mc-mods/balm-fabric/download/7420614","destination":"mods"}]"#,
        )
        .unwrap();
        let found = pending(&store, "Pack");
        assert_eq!(found.len(), 1);
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            cx.set_global(crate::settings::Preferences(Default::default()));
            crate::ui::input::init(cx);
        });
        let launched = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = launched.clone();
        let runtime = NetworkRuntime::new().unwrap();
        let window = cx.open_window(gpui::size(px(620.), px(520.)), |_, cx| {
            CheckerWindow::new(
                store.clone(),
                "Pack".into(),
                found,
                runtime,
                Box::new(move |_| flag.set(true)),
                None,
                cx,
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(window.into(), cx)
                .debug_bounds("checker-files")
                .is_some()
        );
        window
            .read_with(cx, |this, _| {
                assert_eq!(
                    this.remaining().len() + this.unresolved().len(),
                    1,
                    "unresolved files count as missing"
                );
            })
            .unwrap();
        assert!(!launched.get());
        // A resolved browser-only file that arrives keeps its row as "Downloaded".
        window
            .update(cx, |this, _, cx| {
                let file = this.pending[0].clone();
                this.items = vec![CheckerDownload {
                    target: "balm.jar".into(),
                    descriptor: noxmera_core::mod_catalog::DownloadFile {
                        name: "balm.jar".into(),
                        url: String::new(),
                        size: 1,
                        sha1: "0".repeat(40),
                    },
                    automatic: false,
                    file,
                }];
                cx.notify();
            })
            .unwrap();
        // "Download and play" waits for the browser-only file: nothing starts.
        window
            .update(cx, |this, _, cx| {
                assert_eq!(this.remaining().len(), 1);
                assert_eq!(this.browser_missing(), 1);
                this.phase = Phase::Ready;
                this.install(cx);
                assert_eq!(this.phase, Phase::Ready);
                assert!(this.task.is_none());
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        std::fs::create_dir_all(directory.join("mods")).unwrap();
        std::fs::write(directory.join("mods/balm.jar"), b"x").unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .read_with(cx, |this, _| {
                assert!(this.remaining().is_empty() && this.unresolved().is_empty());
            })
            .unwrap();
        assert!(
            !launched.get(),
            "only the user's Play or Download and play launches"
        );
        // "Download and play" with nothing left: close and launch once.
        window
            .update(cx, |this, _, cx| this.after_downloads(cx))
            .unwrap();
        cx.run_until_parked();
        assert!(launched.get());
    }
}
