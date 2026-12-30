//! Small platform-specific presentation choices shared by the native windows.

#[cfg(target_os = "windows")]
mod icon;
#[cfg(target_os = "windows")]
pub use icon::WindowIcon;
#[cfg(target_os = "windows")]
mod placement;
#[cfg(target_os = "windows")]
pub use placement::shown_bounds;
/// Where the window is, as it has to be asked for to have it there again.
#[cfg(not(target_os = "windows"))]
pub fn shown_bounds(window: &gpui::Window) -> gpui::WindowBounds {
    window.window_bounds()
}
pub mod display;

/// The launcher draws its own 48 px title bar (`ui::titlebar`) over a transparent
/// native one: caption buttons on Windows, the traffic lights on macOS. Elsewhere the
/// native title bar stays, and screens show their own title inside instead.
pub const OWN_TITLEBAR: bool = cfg!(any(target_os = "windows", target_os = "macos"));

/// Width of the main window's sidebar before text scaling. macOS adds room for the
/// traffic lights, which share the title bar's sidebar part with the app's name.
pub const SIDEBAR_WIDTH: f32 = if cfg!(target_os = "macos") {
    248.
} else {
    220.
};
/// What the traffic lights take from the title bar's left edge, with a gap after them.
pub const TRAFFIC_LIGHTS_ROOM: f32 = 92.;

/// Where GPUI places the traffic lights, centred in the 48 px title bar.
#[cfg(target_os = "macos")]
pub const TRAFFIC_LIGHTS: gpui::Point<gpui::Pixels> = gpui::Point {
    x: gpui::px(18.),
    y: gpui::px(17.),
};

/// macOS: a transparent title bar puts the traffic lights over the launcher's own
/// bar, which then moves the window itself (`ui::titlebar`). AppKit would otherwise
/// drag only its 28 px strip and delay clicks there.
pub fn titlebar_options(options: &mut gpui::WindowOptions) {
    #[cfg(target_os = "macos")]
    if let Some(titlebar) = options.titlebar.as_mut()
        && titlebar.appears_transparent
    {
        titlebar.traffic_light_position = Some(TRAFFIC_LIGHTS);
        options.app_owns_titlebar_drag = true;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = options;
}
/// Whether the person turned the system's own animations off (Windows: Settings →
/// Accessibility → Visual effects → Animation effects).
pub fn animations_disabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut animated: windows_sys::core::BOOL = 1;
        // SAFETY: this query writes one BOOL through the pointer, which is `animated`.
        let answered = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animated).cast(), 0)
        };
        answered != 0 && animated == 0
    }
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    false
}
/// Where deleted files go, with the name each system shows for it.
pub fn trash(cx: &gpui::App) -> &'static str {
    let (english, spanish) = if cfg!(target_os = "windows") {
        ("Recycle Bin", "papelera de reciclaje")
    } else {
        ("Trash", "papelera")
    };
    if crate::i18n::is_english(cx) {
        english
    } else {
        spanish
    }
}

#[cfg(target_os = "windows")]
mod single;
#[cfg(target_os = "windows")]
pub use single::{Startup, single_instance};

/// Opens a file with its default program. A Windows without one for that type (custom
/// installs often have no image viewer) shows the "Open with" dialog instead of
/// silently doing nothing, which is what `App::open_url` does there. Await the task
/// outside any `update`: it answers once Windows has.
pub fn open_file(path: &std::path::Path, cx: &mut gpui::App) -> gpui::Task<Result<(), String>> {
    #[cfg(all(target_os = "windows", not(test)))]
    {
        // ShellExecute runs a message loop and expects COM. Inside a GPUI update it
        // re-enters GPUI ("RefCell already borrowed") and nothing opens, so it gets a
        // thread of its own.
        let path = path.to_path_buf();
        let (sender, receiver) = futures::channel::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("open-file".into())
            .spawn(move || {
                let _ = sender.send(open_file_windows(&path));
            });
        if spawned.is_err() {
            return gpui::Task::ready(Err("Windows could not open this file".into()));
        }
        cx.background_executor().spawn(async move {
            receiver
                .await
                .unwrap_or_else(|_| Err("Windows could not open this file".into()))
        })
    }
    // Tests read the opened URL from GPUI instead of launching a real program.
    #[cfg(any(not(target_os = "windows"), test))]
    {
        let Ok(url) = gpui::http_client::Url::from_file_path(path) else {
            return gpui::Task::ready(Err("Could not open this file".to_owned()));
        };
        cx.open_url(url.as_str());
        gpui::Task::ready(Ok(()))
    }
}

#[cfg(all(target_os = "windows", not(test)))]
fn open_file_windows(path: &std::path::Path) -> Result<(), String> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::{
        Shell::{SE_ERR_ASSOCINCOMPLETE, SE_ERR_NOASSOC, ShellExecuteW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };
    // SAFETY: this thread is ours and ends after the call; balanced below.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    struct Com(bool);
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: pairs with the successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }
    let _com = Com(com.is_ok());
    let wide = |value: &OsStr| value.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let file = wide(path.as_os_str());
    // The default verb, as Explorer's double-click: some programs register only
    // "edit" (Paint on Windows LTSC), and asking those for "open" fails with NOASSOC.
    let run = |verb: Option<&str>| {
        let verb = verb.map(|verb| wide(OsStr::new(verb)));
        // SAFETY: the strings are NUL-terminated and outlive the call; a null verb
        // means the default one.
        let code = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ref().map_or(std::ptr::null(), |verb| verb.as_ptr()),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // Codes above 32 mean success (Win32 ShellExecute convention).
        code as isize
    };
    let code = run(None);
    if code > 32 {
        return Ok(());
    }
    // "Open with" in a process of its own: this thread ends at once, and a dialog it
    // owned would go with it.
    if (code == SE_ERR_NOASSOC as isize || code == SE_ERR_ASSOCINCOMPLETE as isize)
        && (std::process::Command::new("rundll32.exe")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .spawn()
            .is_ok()
            || run(Some("openas")) > 32)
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

/// Without Windows' WM_CLOSE, the caption's close drops the window directly.
#[cfg(not(target_os = "windows"))]
pub fn request_window_close(window: &mut gpui::Window) {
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
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    use gpui::prelude::*;
    #[cfg(any(target_os = "windows", target_os = "macos"))]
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
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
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
