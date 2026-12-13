//! Shared launch lifecycle presentation for library and editor launch buttons.
use gpui::{AsyncApp, Global, WeakEntity};
use noxmera_core::instance_options::LaunchSettings;
use std::collections::HashSet;
#[derive(Clone)]
pub struct LauncherRoot(pub WeakEntity<crate::app::Launcher>);
impl Global for LauncherRoot {}
#[derive(Clone)]
pub struct GameProcesses(pub noxmera_core::game::GameLauncher);
impl Global for GameProcesses {}
/// Instances whose start closed the main window (Game window → «Close launcher
/// window while playing»). Until each of them exits, Noxmera stays alive even with no
/// window, so it can open the main window again.
#[derive(Default)]
struct ClosedForGames(HashSet<String>);
impl Global for ClosedForGames {}
/// Closes the main window for this game; [`exited`] opens it again.
pub fn close_main_window_for(name: String, cx: &mut gpui::App) {
    log::info!("Closing the launcher window while the game runs");
    cx.default_global::<ClosedForGames>().0.insert(name);
    for handle in cx.windows() {
        if handle.downcast::<crate::app::Launcher>().is_some() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
}
/// Forgets that this game closed the main window; whether it had.
fn take_closed_for(name: &str, cx: &mut gpui::App) -> bool {
    cx.try_global::<ClosedForGames>()
        .is_some_and(|closed| closed.0.contains(name))
        && cx.global_mut::<ClosedForGames>().0.remove(name)
}
/// A hidden launcher must finish reaping its games and saving their time.
pub fn quit_if_idle(cx: &mut gpui::App) {
    if cx.windows().is_empty()
        && !crate::window_state::opening(None, cx)
        && !crate::updater::blocks_exit(cx)
        && !cx
            .try_global::<GameProcesses>()
            .is_some_and(|games| games.0.has_running_games())
        && !cx
            .try_global::<ClosedForGames>()
            .is_some_and(|closed| !closed.0.is_empty())
    {
        cx.quit();
    }
}
pub fn started(name: String, settings: LaunchSettings, cx: &mut AsyncApp) {
    log::info!("Minecraft process started");
    cx.update(move |cx| {
        let root = cx.try_global::<LauncherRoot>().cloned();
        if let Some(root) = root {
            let _ = root.0.update(cx, |launcher, cx| {
                launcher.launch_presented(name, settings, cx)
            });
        }
    });
}
pub fn exited(
    name: String,
    settings: LaunchSettings,
    result: Result<i32, String>,
    cx: &mut AsyncApp,
) {
    match &result {
        Ok(code) => log::info!("Minecraft exited with code {code}"),
        Err(error) => log::error!("Minecraft exit: {error}"),
    }
    cx.update(move |cx| {
        let closed = take_closed_for(&name, cx);
        let root = cx.try_global::<LauncherRoot>().cloned();
        if let Some(root) = root
            && root
                .0
                .update(cx, |launcher, cx| {
                    launcher.launch_finished(name.clone(), settings.clone(), result.clone(), cx)
                })
                .is_ok()
        {
            quit_if_idle(cx);
            return;
        }
        let mut editor_open = false;
        for handle in cx.windows() {
            if let Some(handle) = handle.downcast::<crate::editor::InstanceEditor>() {
                let _ = handle.update(cx, |editor, window, cx| {
                    if editor.instance_name() == name {
                        editor_open = true;
                        editor.present_exit(&settings, &result, window, cx);
                    }
                });
            }
        }
        let others = cx
            .try_global::<GameProcesses>()
            .is_some_and(|games| games.0.has_active_games());
        if closed
            && settings
                .exit_presentation(result != Ok(0), others)
                .restore_launcher
        {
            log::info!("Reopening the launcher window after the game");
            // The new window shows the exit as if it had stayed open; an editor that
            // stayed open already did.
            crate::show_main_window(cx, move |cx| {
                if editor_open {
                    // The console stays in front of the launcher that came back.
                    for handle in cx.windows() {
                        if let Some(handle) = handle.downcast::<crate::editor::InstanceEditor>() {
                            let _ = handle.update(cx, |editor, window, _| {
                                if editor.instance_name() == name {
                                    window.activate_window();
                                }
                            });
                        }
                    }
                    return;
                }
                if let Some(root) = cx.try_global::<LauncherRoot>().cloned() {
                    let _ = root.0.update(cx, |launcher, cx| {
                        launcher.launch_finished(name, settings, result, cx)
                    });
                }
            });
            return;
        }
        quit_if_idle(cx);
    });
}

pub fn failed(
    name: String,
    settings: LaunchSettings,
    error: noxmera_core::game::LaunchError,
    cx: &mut AsyncApp,
) {
    log::error!("Minecraft launch failed: {error}");
    cx.update(move |cx| {
        if let Some(root) = cx.try_global::<LauncherRoot>().cloned()
            && root
                .0
                .update(cx, |launcher, cx| {
                    launcher.launch_failed(name.clone(), settings.clone(), error.clone(), cx)
                })
                .is_ok()
        {
            return;
        }
        for handle in cx.windows() {
            if let Some(handle) = handle.downcast::<crate::editor::InstanceEditor>() {
                let _ = handle.update(cx, |editor, window, cx| {
                    if editor.instance_name() == name {
                        if settings.console().show_on_crash {
                            editor.show_console(false, cx);
                        }
                        editor.console_status(error.to_string(), true, cx);
                        if let Some(requirement) = error.java_requirement() {
                            editor.offer_java_download(requirement.clone(), window, cx);
                        }
                    }
                });
            }
        }
    });
}

/// Games still waiting to open the main window again (tests).
#[cfg(test)]
pub(crate) fn closed_for_games(cx: &gpui::App) -> usize {
    cx.try_global::<ClosedForGames>()
        .map_or(0, |closed| closed.0.len())
}
