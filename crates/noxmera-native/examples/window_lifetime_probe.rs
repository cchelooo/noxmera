//! Opt-in native HWND close regression. Hidden windows and an explicit empty output directory.
#[cfg(windows)]
fn main() {
    use gpui::{AppContext, Context, Render, Window, WindowOptions, div, prelude::*};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    struct Logger;
    static ERRORS: AtomicUsize = AtomicUsize::new(0);
    impl log::Log for Logger {
        fn enabled(&self, m: &log::Metadata<'_>) -> bool {
            m.level() <= log::Level::Error
        }
        fn log(&self, r: &log::Record<'_>) {
            if self.enabled(r.metadata()) {
                if matches!(
                    r.target(),
                    "gpui::window" | "gpui_windows::window" | "gpui_windows::dispatcher"
                ) {
                    ERRORS.fetch_add(1, Ordering::Relaxed);
                }
                eprintln!(
                    "{}: {}\n{}",
                    r.target(),
                    r.args(),
                    std::backtrace::Backtrace::force_capture()
                );
            }
        }
        fn flush(&self) {}
    }
    struct Empty;
    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }
    let root = std::path::PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("New empty output directory"),
    );
    assert!(!root.exists(), "Never use existing data");
    std::fs::create_dir_all(&root).unwrap();
    log::set_logger(&Logger).unwrap();
    log::set_max_level(log::LevelFilter::Error);
    let retained = std::rc::Rc::new(std::cell::RefCell::new(None));
    let captured = retained.clone();
    gpui_platform::application().run(move |cx| {
        *captured.borrow_mut() = Some(cx.foreground_executor().clone());
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        cx.spawn(async move |cx| {
            for index in 0..6 {
                let blocked = std::rc::Rc::new(std::cell::Cell::new(index % 2 == 0));
                let guard = blocked.clone();
                let handle = cx.update(|cx| {
                    cx.open_window(
                        WindowOptions {
                            show: false,
                            focus: false,
                            ..Default::default()
                        },
                        move |window, cx| {
                            window.on_window_should_close(cx, move |_, _| !guard.get());
                            cx.new(|_| Empty)
                        },
                    )
                    .unwrap()
                });
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                handle
                    .update(cx, |_, window, _| {
                        window.resize(gpui::size(gpui::px(320.), gpui::px(220.)));
                        if index % 2 == 0 {
                            if let RawWindowHandle::Win32(h) =
                                HasWindowHandle::window_handle(window).unwrap().as_raw()
                            {
                                unsafe {
                                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                                        h.hwnd.get() as _,
                                        windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                                        0,
                                        0,
                                    );
                                }
                            }
                        } else {
                            // Focus notifications may already be queued when GPUI removes
                            // a visible window (Settings/editor in the memory profiler).
                            if let RawWindowHandle::Win32(h) =
                                HasWindowHandle::window_handle(window).unwrap().as_raw()
                            {
                                unsafe {
                                    windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                                        h.hwnd.get() as _,
                                        windows_sys::Win32::UI::WindowsAndMessaging::WM_ACTIVATE,
                                        0,
                                        0,
                                    );
                                }
                            }
                            window.remove_window();
                        }
                    })
                    .unwrap();
                if index % 2 == 0 {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    cx.update(|cx| {
                        assert_eq!(cx.windows().len(), 1, "Native close guard must block")
                    });
                    blocked.set(false);
                    handle
                        .update(cx, |_, window, _| {
                            if let RawWindowHandle::Win32(h) =
                                HasWindowHandle::window_handle(window).unwrap().as_raw()
                            {
                                unsafe {
                                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                                        h.hwnd.get() as _,
                                        windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                                        0,
                                        0,
                                    );
                                }
                            }
                        })
                        .unwrap();
                }
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                cx.update(|cx| assert!(cx.windows().is_empty()));
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    // Real settings/background workers can still own this executor after quit.
    retained.borrow().as_ref().unwrap().spawn(async {}).detach();
    let errors = ERRORS.load(Ordering::Relaxed);
    std::fs::write(
        root.join("result.json"),
        format!("{{\"cycles\":6,\"errors\":{errors}}}"),
    )
    .unwrap();
    println!("cycles=6 errors={errors}");
    assert_eq!(errors, 0, "Window/dispatcher errors during native close");
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Windows-only probe");
}
