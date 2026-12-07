//! Native hidden-window regression: default loses the worker, fixed saves time.
//! cargo run -p noxmera-native --example close_time_probe -- fixed <empty-root>
#[path = "../src/application_lifecycle.rs"]
mod application_lifecycle;

use gpui::{AppContext, Context, Render, Window, WindowOptions, div, prelude::*, px, size};
use noxmera_core::{Instance, InstanceStore, LauncherPaths, accounts::AccountStore};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let fixed = args.next().expect("default or fixed") == "fixed";
    let root = PathBuf::from(args.next().expect("Explicit empty fixture root"));
    assert!(
        !root.exists(),
        "Use a new fixture directory, never user data"
    );
    std::fs::create_dir_all(&root).unwrap();
    let paths = LauncherPaths::new(&root);
    let instances = InstanceStore::new(paths.clone());
    instances
        .create(&Instance::new("Fixture".into(), "26.2".into()))
        .unwrap();
    let accounts = AccountStore::new(paths);
    let done = Arc::new(AtomicBool::new(false));
    let done_worker = done.clone();
    let (sender, receiver) = futures::channel::oneshot::channel();
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("ping.exe");
        command
            .args(["-n", "5", "127.0.0.1"])
            .creation_flags(0x08000000);
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut c = Command::new("sleep");
        c.arg("4");
        c
    };
    let result = root.join("result.json");
    let done_result = done.clone();
    gpui_platform::application().run(move |cx| {
        if fixed {
            application_lifecycle::configure(cx);
        }
        let done_close = done.clone();
        cx.on_window_closed(move |cx, _| {
            // Same rule as production: don't quit while the process is running.
            if cx.windows().is_empty() && done_close.load(Ordering::Acquire) {
                cx.quit();
            }
        })
        .detach();
        let window = cx
            .open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        size(px(100.), px(100.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Empty),
            )
            .unwrap();
        // Start after native initialization so a slow/cold GPU cannot let the
        // fixture finish before the last-window-close path is exercised.
        std::thread::spawn(move || {
            let mut child = command
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .stdin(Stdio::null())
                .spawn()
                .unwrap();
            let started = Instant::now();
            assert!(child.wait().unwrap().success());
            let seconds = started.elapsed().as_secs();
            assert!(
                accounts
                    .record_instance_session("Fixture", "fixture-account", seconds)
                    .is_empty()
            );
            assert_eq!(
                instances.play_time("Fixture").unwrap().total_seconds,
                seconds
            );
            assert_eq!(
                accounts.played_time("fixture-account").unwrap(),
                Some(seconds)
            );
            done_worker.store(true, Ordering::Release);
            let _ = sender.send(seconds);
        });
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = window.update(cx, |_, w, _| w.remove_window());
        })
        .detach();
        cx.spawn(async move |cx| {
            let seconds = receiver.await.expect("Worker completed");
            assert!(seconds >= 3);
            cx.update(|cx| {
                assert!(cx.windows().is_empty());
                cx.quit();
            });
        })
        .detach();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(12))
                .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let recorded = done_result.load(Ordering::Acquire);
    std::fs::write(
        result,
        format!("{{\"fixed\":{fixed},\"recorded_after_window_close\":{recorded}}}"),
    )
    .unwrap();
    assert!(
        !fixed || recorded,
        "Closing the last native window lost the game time"
    );
    println!("fixed={fixed}, recorded_after_window_close={recorded}");
}
