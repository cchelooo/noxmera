//! Let the launcher decide when it is safe to exit after its windows close.
// Must match AppUserModelID on both installer shortcuts. WindowOptions.app_id
// is not implemented by GPUI's Windows window backend.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const APP_ID: &str = "com.noxmera.native";

pub(crate) fn configure(cx: &mut gpui::App) {
    // Set the process identity before opening any launcher windows, so Windows
    // can associate them with the installed shortcuts and their taskbar group.
    #[cfg(target_os = "windows")]
    cx.set_app_identity(APP_ID, "Noxmera Launcher");
    // GPUI defaults to LastWindowClosed on Windows/Linux, after calling our
    // window-closed observers. That would override quit_if_idle's running check.
    cx.set_quit_mode(gpui::QuitMode::Explicit);
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    #[gpui::test]
    fn startup_identity_matches_both_installed_shortcuts(cx: &mut gpui::TestAppContext) {
        cx.update(super::configure);
        assert_eq!(
            cx.app_identity(),
            Some((super::APP_ID.into(), "Noxmera Launcher".into()))
        );
        let installer = include_str!("../../../packaging/windows/Noxmera.iss");
        let shortcuts: Vec<_> = installer
            .lines()
            .filter(|line| line.starts_with("Name:") && line.contains("AppUserModelID:"))
            .collect();
        assert_eq!(shortcuts.len(), 2);
        for shortcut in shortcuts {
            assert!(shortcut.contains(&format!("AppUserModelID: \"{}\"", super::APP_ID)));
        }
    }
}
