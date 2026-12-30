#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod accounts;
#[cfg(feature = "alloc-probe")]
mod alloc_probe;
mod app;
mod appearance_packs;
mod application_lifecycle;
mod assets;
mod cat_background;
mod catalog;
mod checker_window;
mod console;
mod create;
mod defender;
mod diagnostics;
mod editor;
mod editor_columns;
mod file_clipboard;
mod folder_watch;
mod global;
mod hardware;
mod i18n;
mod icon_picker;
mod images;
mod instance_archive;
mod instance_icons;
mod instance_import;
mod java_manager;
mod launch_ui;
mod logo;
mod logo_art;
mod low_memory;
mod memory_advice;
mod mod_browser;
mod mod_manager;
mod platform;
mod runtime;
mod schematics;
mod screenshots;
mod servers;
mod settings;
mod share_link;
mod share_window;
#[cfg(target_os = "windows")]
mod shell_icons;
mod shortcuts;
mod shortcuts_window;
mod skin_render;
mod skins;
mod spotlight;
mod sync;
mod theme;
mod ui;
mod updater;
mod updater_helper;
mod window_state;
#[cfg(target_os = "windows")]
mod windows_wmi;
mod worlds;

use app::Launcher;
use gpui::{
    App, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, actions, prelude::*, px,
    size,
};
use noxmera_core::{InstanceStore, LauncherPaths};

actions!(
    noxmera,
    [
        CloseWindow,
        FocusNext,
        FocusPrevious,
        OpenSpotlight,
        ShowShortcuts,
        NewInstance,
        OpenSettings,
        OpenImport,
        ReloadLibrary,
        LaunchInstance,
        EditInstance,
        GoInstances,
        GoSkins,
        GoModrinth,
        GoCurseForge,
        GoGlobal,
        GoImport,
        GoSync
    ]
);

#[cfg(feature = "alloc-probe")]
#[global_allocator]
static ALLOCATOR: alloc_probe::Probe = alloc_probe::Probe;

fn main() {
    #[cfg(feature = "alloc-probe")]
    alloc_probe::start_reporter();
    if let Some(code) = updater_helper::dispatch() {
        std::process::exit(code);
    }
    #[cfg(target_os = "windows")]
    let _installation_guard = match platform::installation_guard() {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("No se pudo preparar el bloqueo del instalador: {error}");
            return;
        }
    };
    let paths = match launcher_paths() {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("{error}");
            return;
        }
    };
    // Windows opens noxmera:// share links with this executable. The link is
    // left in the data folder for whichever launcher handles that folder.
    let share = share_link::from_args();
    if let Some(link) = &share {
        share_link::hand_over(paths.root(), link);
    }
    // One launcher per data folder: a second start shows the running one (which
    // reopens its window if it was closed while a game runs) and exits.
    #[cfg(target_os = "windows")]
    let single_instance = match platform::single_instance(paths.root(), share.is_some()) {
        Ok(platform::Startup::First(guard)) => Some(guard),
        Ok(platform::Startup::Shown) => return,
        Err(error) => {
            eprintln!("No se pudo comprobar si Noxmera ya está abierto: {error}");
            None
        }
    };
    #[cfg(target_os = "windows")]
    let show_requests = single_instance.as_ref().map(|guard| guard.show_requests());
    diagnostics::init(paths.root());
    let theme = theme::Theme::load(paths.root()).unwrap_or_else(|error| {
        log::warn!("Could not load theme: {error}");
        theme::Theme::default_at(paths.root())
    });
    let settings = match noxmera_core::launcher_settings::LauncherSettings::load(paths.root()) {
        Ok(mut settings) => {
            // Once: the default memory fits this computer (half its RAM, at most 7 GiB).
            if settings.fit_memory_default(ui::memory_slider::system_mib())
                && let Err(error) = settings.save(paths.root())
            {
                log::warn!("Could not save the fitted default memory: {error}");
            }
            settings
        }
        Err(error) => {
            log::warn!("Could not load launcher settings: {error}");
            Default::default()
        }
    };
    // Read by the patched renderer when the first window opens. Set by hand, it wins
    // (to compare without touching the settings).
    if std::env::var_os("NOXMERA_RENDERER").is_none() {
        // SAFETY: still one thread that reads the environment; GPUI has not started.
        unsafe { std::env::set_var("NOXMERA_RENDERER", settings.renderer.key()) };
    }
    if std::env::var_os("NOXMERA_MAX_FPS").is_none() {
        // SAFETY: as above.
        unsafe { std::env::set_var("NOXMERA_MAX_FPS", settings.max_fps.to_string()) };
    }
    let assets = assets::Assets::default();
    let mut custom_packs = appearance_packs::CustomPacks::load(paths.root(), assets.clone());
    custom_packs.install();
    let window_state = window_state::WindowState::load(paths.root());
    let store = InstanceStore::new(paths.with_folders(settings.folders.clone()));
    let icon_entries = noxmera_core::icons::IconStore::new(store.clone())
        .list()
        .unwrap_or_else(|error| {
            log::warn!("Could not load icon library: {error}");
            vec![]
        });
    let runtime = runtime::NetworkRuntime::new().expect("No se pudo inicializar la red");
    gpui_platform::application()
        .with_assets(assets)
        .run(move |cx: &mut App| {
            application_lifecycle::configure(cx);
            instance_icons::init(store.clone(), icon_entries, cx);
            cx.set_global(custom_packs);
            cx.set_global(theme.icon_pack.clone());
            cx.set_global(theme);
            logo::init(cx);
            #[cfg(target_os = "windows")]
            shell_icons::init(store.paths().root().to_owned(), cx);
            cx.set_global(window_state);
            cx.set_global(ui::progress::Glides::default());
            cx.on_app_quit(|cx| {
                log::info!("Launcher closed normally");
                window_state::flush(cx);
                async {}
            })
            .detach();
            let check_updates = settings.check_updates;
            let fonts = settings.fonts.clone();
            cx.set_global(settings::Preferences(settings));
            ui::motion::init(cx);
            updater::init(
                store.paths().root().to_owned(),
                runtime.clone(),
                check_updates,
                cx,
            );
            {
                // Startup cleanup of download caches over the chosen limit.
                let paths = store.paths().clone();
                cx.background_executor()
                    .spawn(async move {
                        if let Err(error) = noxmera_core::cache::prune_to_limit(&paths) {
                            log::warn!("Cache: cleanup failed: {error}");
                        }
                    })
                    .detach();
            }
            ui::typography::init(cx);
            ui::typography::apply(&fonts, cx);
            ui::input::init(cx);
            ui::list_search::init(cx);
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, None),
                KeyBinding::new("shift-tab", FocusPrevious, None),
            ]);
            // Search, close window, list search and the shortcuts window itself
            // are configurable (Ctrl+Enter); bound after the fixed keys.
            shortcuts::init(store.paths(), cx);
            cx.on_action(|_: &ShowShortcuts, cx| shortcuts_window::open(cx));
            cx.on_action(|_: &CloseWindow, cx| {
                if let Some(handle) = cx.active_window() {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                }
            });
            cx.on_window_closed(|cx, _| {
                updater::continue_restart(cx);
                launch_ui::quit_if_idle(cx);
            })
            .detach();
            let root = store.paths().root().to_owned();
            cx.set_global(MainWindow { store, runtime });
            let pending_root = root.clone();
            open_main_window(cx, move |result, cx| {
                result.expect("No se pudo abrir la ventana nativa");
                if let Some(link) = share_link::take_pending(&pending_root) {
                    app::open_share(link, cx);
                }
            });
            cx.activate(true);
            #[cfg(target_os = "windows")]
            if let Some(mut requests) = show_requests {
                cx.spawn(async move |cx| {
                    use futures::StreamExt;
                    while requests.next().await.is_some() {
                        let root = root.clone();
                        cx.update(|cx| {
                            show_main_window(cx, move |cx| {
                                if let Some(link) = share_link::take_pending(&root) {
                                    app::open_share(link, cx);
                                }
                            });
                        });
                    }
                })
                .detach();
            }
        });
    #[cfg(target_os = "windows")]
    drop(single_instance);
}

/// What the main window needs, kept so it can be opened again later.
struct MainWindow {
    store: InstanceStore,
    runtime: runtime::NetworkRuntime,
}
impl gpui::Global for MainWindow {}

fn open_main_window(cx: &mut App, opened: impl FnOnce(Result<(), String>, &mut App) + 'static) {
    let MainWindow { store, runtime } = cx.global::<MainWindow>();
    let (store, runtime) = (store.clone(), runtime.clone());
    let bounds = Bounds::centered(None, size(px(960.0), px(640.0)), cx);
    crate::window_state::open(
        "main",
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.0), px(480.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Noxmera Launcher".into()),
                appears_transparent: crate::platform::OWN_TITLEBAR,
                ..Default::default()
            }),
            app_id: Some(application_lifecycle::APP_ID.into()),
            ..Default::default()
        },
        move |window, cx| {
            platform::configure_window(window);
            ui::motion::drawn_by(window, cx);
            cx.new(|cx| Launcher::new(store, runtime, cx))
        },
        move |result, cx| opened(result.map(|_| ()), cx),
    );
}

/// Another start asked to see the launcher, or a game that closed it exited: focus
/// the main window, or open it again when it was closed (the process stayed alive
/// for a running game).
fn show_main_window(cx: &mut App, shown: impl FnOnce(&mut App) + 'static) {
    if !cx.has_global::<MainWindow>() {
        // Tests build the launcher without the main window's setup.
        return;
    }
    if app::focus_main_window(cx) {
        shown(cx);
        return;
    }
    log::info!("Reopening the launcher window on request");
    open_main_window(cx, move |result, cx| match result {
        Ok(()) => shown(cx),
        Err(error) => log::error!("Could not reopen the launcher window: {error}"),
    });
    cx.activate(true);
}

fn launcher_paths() -> Result<LauncherPaths, &'static str> {
    // Explicit override for isolated GUI fixtures or a portable data folder.
    // dirs uses Windows Known Folders, so changing APPDATA cannot isolate tests.
    match std::env::var_os("NOXMERA_DATA_DIR") {
        Some(root) if root.is_empty() => Err("NOXMERA_DATA_DIR no puede estar vacío"),
        Some(root) => std::path::absolute(root)
            .map(LauncherPaths::new)
            .map_err(|_| "NOXMERA_DATA_DIR no se pudo resolver"),
        None => LauncherPaths::discover(),
    }
}
