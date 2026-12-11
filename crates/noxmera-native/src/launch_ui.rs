//! Shared launch lifecycle presentation for library and editor launch buttons.
use gpui::{AsyncApp, Global, WeakEntity};
use noxmera_core::instance_options::LaunchSettings;
#[derive(Clone)]
pub struct LauncherRoot(pub WeakEntity<crate::app::Launcher>);
impl Global for LauncherRoot {}
#[derive(Clone)]
pub struct GameProcesses(pub noxmera_core::game::GameLauncher);
impl Global for GameProcesses {}
/// A hidden launcher must finish reaping its games and saving their time.
pub fn quit_if_idle(cx: &mut gpui::App) {
    if cx.windows().is_empty()
        && !crate::window_state::opening(None, cx)
        && !crate::updater::blocks_exit(cx)
        && !cx
            .try_global::<GameProcesses>()
            .is_some_and(|games| games.0.has_running_games())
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
        for handle in cx.windows() {
            if let Some(handle) = handle.downcast::<crate::editor::InstanceEditor>() {
                let _ = handle.update(cx, |editor, window, cx| {
                    if editor.instance_name() == name {
                        editor.present_exit(&settings, &result, window, cx);
                    }
                });
            }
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
