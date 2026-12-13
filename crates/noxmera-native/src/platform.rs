//! Small platform-specific presentation choices shared by the native windows.

#[cfg(target_os = "windows")]
mod icon;
#[cfg(target_os = "windows")]
pub use icon::WindowIcon;
pub mod display;
#[cfg(target_os = "windows")]
mod single;
#[cfg(target_os = "windows")]
pub use single::{Startup, single_instance};

/// Opens a file with its default program. A Windows without one for that type (custom
/// installs often have no image viewer) shows the "Open with" dialog instead of
/// silently doing nothing, which is what `App::open_url` does there.
pub fn open_file(path: &std::path::Path, cx: &mut gpui::App) -> Result<(), String> {
    #[cfg(all(target_os = "windows", not(test)))]
    {
        let _ = cx;
        open_file_windows(path)
    }
    // Tests read the opened URL from GPUI instead of launching a real program.
    #[cfg(any(not(target_os = "windows"), test))]
    {
        let url = gpui::http_client::Url::from_file_path(path)
            .map_err(|_| "Windows could not open this file".to_owned())?;
        cx.open_url(url.as_str());
        Ok(())
    }
}

#[cfg(all(target_os = "windows", not(test)))]
fn open_file_windows(path: &std::path::Path) -> Result<(), String> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::UI::{
        Shell::{SE_ERR_ASSOCINCOMPLETE, SE_ERR_NOASSOC, ShellExecuteW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };
    let wide = |value: &OsStr| value.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let file = wide(path.as_os_str());
    let run = |verb: &str| {
        let verb = wide(OsStr::new(verb));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        let code = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // Codes above 32 mean success (Win32 ShellExecute convention).
        code as isize
    };
    let code = run("open");
    if code > 32 {
        return Ok(());
    }
    if (code == SE_ERR_NOASSOC as isize || code == SE_ERR_ASSOCINCOMPLETE as isize)
        && (run("openas") > 32
            || std::process::Command::new("rundll32.exe")
                .arg("shell32.dll,OpenAs_RunDLL")
                .arg(path)
                .spawn()
                .is_ok())
    {
        return Ok(());
    }
    log::warn!("Could not open a file with Windows (ShellExecute code {code})");
    Err("Windows could not open this file".into())
}

/// Keep the installer from replacing/removing this app while it tracks a game.
/// This unowned, non-inheritable mutex does not restrict concurrent launchers.
#[cfg(target_os = "windows")]
pub fn installation_guard() -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::FromRawHandle;
    // SAFETY: a static, terminated name; default security and no initial owner.
    let handle = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(
            std::ptr::null(),
            0,
            windows_sys::w!("Local\\NoxmeraLauncher.Running"),
        )
    };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: CreateMutexW returned a new handle owned exclusively by this guard.
    Ok(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle) })
}

/// Keyboard/accessibility close must follow WM_CLOSE just like the native button,
/// so a Java download can cancel/clean up and a blocked parent stays open.
#[cfg(target_os = "windows")]
pub fn request_window_close(window: &mut gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        // SAFETY: this HWND belongs to the live GPUI window; posting delegates
        // close handling to its UI thread and existing should-close callback.
        unsafe {
            PostMessageW(handle.hwnd.get() as *mut std::ffi::c_void, WM_CLOSE, 0, 0);
        }
        return;
    }
    // Test windows have no native handle or native should-close callback.
    window.remove_window();
}

/// Wrap only standalone views. Embedded managers keep their parent's chrome.
pub fn window_frame<T: 'static>(
    title: gpui::SharedString,
    sidebar: Option<(gpui::SharedString, f32)>,
    body: impl gpui::IntoElement,
    window: &gpui::Window,
    cx: &mut gpui::Context<T>,
) -> gpui::AnyElement {
    #[cfg(target_os = "windows")]
    use gpui::prelude::*;
    #[cfg(target_os = "windows")]
    {
        let p = crate::theme::palette(cx);
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .bg(gpui::rgb(p.background))
            .text_color(gpui::rgb(p.text))
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::BODY_SIZE,
            ))
            .child(crate::ui::titlebar::secondary(title, sidebar, window, cx))
            .child(
                gpui::div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(body),
            )
            .into_any_element()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (title, sidebar, window, cx);
        body.into_any_element()
    }
}

/// This event-driven launcher needs fewer queued frames than a continuous renderer.
/// Use double buffering on macOS to save one full-resolution drawable per window.
pub fn configure_window(window: &gpui::Window) {
    #[cfg(target_os = "macos")]
    mac::configure_window(window);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;
    use objc2_quartz_core::CAMetalLayer;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub fn configure_window(window: &gpui::Window) {
        let Some(_main_thread) = MainThreadMarker::new() else {
            return;
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: this borrowed view belongs to the live GPUI window, and AppKit
        // layer access is confined to the main thread. Check its class before use.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        if let Some(layer) = view.layer()
            && let Some(layer) = layer.downcast_ref::<CAMetalLayer>()
        {
            layer.setMaximumDrawableCount(2);
            debug_assert_eq!(layer.maximumDrawableCount(), 2);
        }
    }
}
