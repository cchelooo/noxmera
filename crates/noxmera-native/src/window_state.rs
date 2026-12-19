//! Window sizes by role, stored in logical pixels; no positions, instance names or idle polling.
use gpui::AppContext;
use gpui::{
    App, Bounds, Context, DisplayId, Entity, Global, Pixels, Render, Size, Task, Window,
    WindowBounds, WindowHandle, WindowId, WindowOptions, px, size,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const LIMIT: u64 = 32768;
const KEYS: &[&str] = &[
    "main",
    "settings",
    "editor",
    "instance-icons",
    "java-manager",
    "java-download",
    "content-download",
    "download-confirm",
    "pack-merge",
    "world-datapacks",
    "minecraft-settings",
    "sodium-mods-settings",
    "xaero-settings",
    "jei-settings",
    "rei-settings",
    "emi-settings",
    "keyboard-shortcuts",
];
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct SavedSize {
    width: f32,
    height: f32,
    maximized: bool,
}
impl SavedSize {
    fn valid(self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && (160. ..=16384.).contains(&self.width)
            && (120. ..=16384.).contains(&self.height)
    }
}
#[derive(Serialize, Deserialize)]
struct Saved {
    schema: u32,
    sizes: BTreeMap<String, SavedSize>,
}
pub struct WindowState {
    path: PathBuf,
    sizes: BTreeMap<String, SavedSize>,
    dirty: bool,
}
impl Global for WindowState {}
/// Live locations are separate from persisted sizes. Bounds notifications run
/// after GPUI updates the display on move (including a change of DPI). Keeping
/// the ID also works while the event's window is temporarily leased out of App.
#[derive(Default)]
struct WindowLocations {
    displays: HashMap<WindowId, DisplayId>,
    main: Option<WindowId>,
}
impl Global for WindowLocations {}
fn source_display(cx: &App) -> Option<DisplayId> {
    let locations = cx.try_global::<WindowLocations>()?;
    cx.active_window()
        .and_then(|window| locations.displays.get(&window.window_id()).copied())
        .or_else(|| {
            locations
                .main
                .and_then(|id| locations.displays.get(&id).copied())
        })
}
impl WindowState {
    pub fn load(root: &Path) -> Self {
        let path = root.join("window-sizes.json");
        let read = (|| {
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > LIMIT {
                return None;
            }
            let mut bytes = vec![];
            fs::File::open(&path)
                .ok()?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() as u64 > LIMIT {
                return None;
            }
            let saved: Saved = serde_json::from_slice(&bytes).ok()?;
            if saved.schema != 1 || saved.sizes.len() > 64 {
                return None;
            }
            Some(
                saved
                    .sizes
                    .into_iter()
                    .filter(|(k, v)| KEYS.contains(&k.as_str()) && v.valid())
                    .collect(),
            )
        })();
        Self {
            path,
            sizes: read.unwrap_or_default(),
            dirty: false,
        }
    }
    fn record(&mut self, key: &str, bounds: WindowBounds) -> bool {
        let rect = bounds.get_bounds();
        let next = SavedSize {
            width: f32::from(rect.size.width),
            height: f32::from(rect.size.height),
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
        };
        if !KEYS.contains(&key) || !next.valid() || self.sizes.get(key) == Some(&next) {
            return false;
        }
        self.sizes.insert(key.into(), next);
        self.dirty = true;
        true
    }
    fn flush(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.file_type().is_symlink() || !m.is_file())
        {
            return Err("Invalid window sizes file".into());
        }
        let parent = self.path.parent().ok_or("Missing window sizes directory")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(&Saved {
            schema: 1,
            sizes: self.sizes.clone(),
        })
        .map_err(|e| e.to_string())?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        temporary.write_all(&bytes).map_err(|e| e.to_string())?;
        temporary.as_file().sync_all().map_err(|e| e.to_string())?;
        temporary.persist(&self.path).map_err(|e| e.to_string())?;
        self.dirty = false;
        Ok(())
    }
}
pub fn flush(cx: &mut App) {
    if let Err(error) = cx.global_mut::<WindowState>().flush() {
        log::warn!("Window sizes: {error}");
    }
}
fn restore(key: &str, options: &mut WindowOptions, cx: &App) {
    let saved = cx
        .try_global::<WindowState>()
        .and_then(|s| s.sizes.get(key))
        .copied();
    let requested = options
        .display_id
        .or_else(|| (key != "main").then(|| source_display(cx)).flatten());
    let display = requested
        .and_then(|id| cx.displays().into_iter().find(|display| display.id() == id))
        .or_else(|| cx.primary_display());
    if saved.is_none() && requested.is_none() {
        return;
    }
    options.display_id = display.as_ref().map(|display| display.id());
    let available = display
        .map(|d| d.visible_bounds())
        .unwrap_or(Bounds::new(Default::default(), size(px(1920.), px(1080.))));
    place(options, saved, available);
}
fn place(options: &mut WindowOptions, saved: Option<SavedSize>, available: Bounds<Pixels>) {
    let max = size(
        (available.size.width - px(32.)).max(px(160.)),
        (available.size.height - px(64.)).max(px(120.)),
    );
    let minimum = options.window_min_size.unwrap_or(size(px(160.), px(120.)));
    let minimum = Size {
        width: minimum.width.min(max.width),
        height: minimum.height.min(max.height),
    };
    options.window_min_size = Some(minimum);
    let initial = options
        .window_bounds
        .unwrap_or(WindowBounds::Windowed(Bounds::new(
            Default::default(),
            size(px(900.), px(700.)),
        )));
    let desired = saved.map_or(initial.get_bounds().size, |saved| {
        size(px(saved.width), px(saved.height))
    });
    let restored = size(
        desired.width.max(minimum.width).min(max.width),
        desired.height.max(minimum.height).min(max.height),
    );
    let bounds = Bounds::new(
        available.origin + ((available.size - restored) / 2.).into(),
        restored,
    );
    options.window_bounds = Some(
        if saved.map_or(matches!(initial, WindowBounds::Maximized(_)), |saved| {
            saved.maximized
        }) {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        },
    );
}
struct Tracker {
    key: &'static str,
    task: Option<Task<()>>,
    #[cfg(target_os = "windows")]
    icon: crate::platform::WindowIcon,
}
impl Tracker {
    fn capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "windows")]
        self.icon.sync(window, cx);
        let id = window.window_handle().window_id();
        let display = window.display(cx).map(|display| display.id());
        let locations = cx.global_mut::<WindowLocations>();
        if self.key == "main" {
            locations.main = Some(id);
        }
        if let Some(display) = display {
            locations.displays.insert(id, display);
        } else {
            locations.displays.remove(&id);
        }
        if !cx.has_global::<WindowState>() {
            return;
        }
        if !cx
            .global_mut::<WindowState>()
            .record(self.key, window.window_bounds())
        {
            return;
        }
        self.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |_, cx| flush(cx));
        }));
    }
}
/// Windows asked for that do not exist yet, by role and title.
#[derive(Default)]
struct Opening(HashSet<(&'static str, gpui::SharedString)>);
impl Global for Opening {}
/// Whether a window is about to appear (of one role, or any).
pub fn opening(role: Option<&str>, cx: &App) -> bool {
    cx.try_global::<Opening>().is_some_and(|opening| {
        opening
            .0
            .iter()
            .any(|(key, _)| role.is_none_or(|role| *key == role))
    })
}
/// Opens a production window. GPUI 0.3 creates windows on a later foreground
/// turn, so `opened` receives the handle (or the error) once the window exists.
/// More input can arrive before that (a double click): a second request for the
/// same role and title is ignored, without calling its `opened`. Callers that
/// prepare something for the new window first ask `opening`.
pub fn open<T: Render + 'static>(
    key: &'static str,
    cx: &mut App,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<T> + 'static,
    opened: impl FnOnce(Result<WindowHandle<T>, String>, &mut App) + 'static,
) {
    let title = options.titlebar.as_ref().and_then(|bar| bar.title.clone());
    let pending = (key, title.unwrap_or_default());
    if !cx.default_global::<Opening>().0.insert(pending.clone()) {
        return;
    }
    let task = request(key, cx, options, build);
    cx.spawn(async move |cx| {
        let result = task.await.map_err(|e| e.to_string());
        cx.update(|cx| {
            cx.default_global::<Opening>().0.remove(&pending);
            opened(result, cx)
        });
    })
    .detach();
}
/// [`open`] for a view that keeps the new window: `opened` runs on that view once
/// the window exists, and not at all if the view was released meanwhile.
pub fn open_in<O: 'static, T: Render + 'static>(
    key: &'static str,
    cx: &mut gpui::Context<O>,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<T> + 'static,
    opened: impl FnOnce(&mut O, Result<WindowHandle<T>, String>, &mut gpui::Context<O>) + 'static,
) {
    let owner = cx.entity().downgrade();
    open(key, cx, options, build, move |result, cx| {
        let _ = owner.update(cx, |this, cx| opened(this, result, cx));
    });
}
/// Test helper: lets a pending window request run and returns its window.
#[cfg(test)]
pub(crate) fn finish<T: 'static>(
    cx: &mut gpui::TestAppContext,
    task: gpui::Task<gpui::Result<T>>,
) -> T {
    use futures::FutureExt;
    cx.run_until_parked();
    task.now_or_never()
        .expect("window request still pending")
        .unwrap()
}
fn request<T: Render + 'static>(
    key: &'static str,
    cx: &mut App,
    mut options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<T> + 'static,
) -> gpui::Task<gpui::Result<WindowHandle<T>>> {
    restore(key, &mut options, cx);
    crate::platform::titlebar_options(&mut options);
    if !cx.has_global::<WindowLocations>() {
        cx.set_global(WindowLocations::default());
    }
    #[cfg(target_os = "windows")]
    let initial_size = match options.window_bounds {
        Some(WindowBounds::Windowed(bounds)) => Some(bounds.size),
        _ => None,
    };
    cx.open_window(options, move |window, cx| {
        let view = build(window, cx);
        // Windows can scale SetWindowPlacement again when creation first lands
        // on a monitor with a different DPI. Now that the window has reached its
        // target display, GPUI's queued resize uses its final scale factor.
        #[cfg(target_os = "windows")]
        if let Some(initial_size) = initial_size
            && !window.is_maximized()
            && !window.is_fullscreen()
            && window.bounds().size != initial_size
        {
            window.resize(initial_size);
        }
        let id = window.window_handle().window_id();
        {
            let tracker = cx.new(|cx| {
                cx.observe_window_bounds(window, |this: &mut Tracker, window, cx| {
                    this.capture(window, cx)
                })
                .detach();
                #[cfg(target_os = "windows")]
                cx.observe_global_in::<crate::theme::Theme>(
                    window,
                    |this: &mut Tracker, window, cx| {
                        this.icon.sync(window, cx);
                    },
                )
                .detach();
                #[cfg(target_os = "windows")]
                cx.observe_global_in::<crate::logo::Artwork>(
                    window,
                    |this: &mut Tracker, window, cx| {
                        this.icon.sync(window, cx);
                    },
                )
                .detach();
                #[cfg(target_os = "windows")]
                cx.observe_global_in::<crate::shell_icons::Ready>(
                    window,
                    |this: &mut Tracker, window, cx| {
                        this.icon.sync(window, cx);
                    },
                )
                .detach();
                Tracker {
                    key,
                    task: None,
                    #[cfg(target_os = "windows")]
                    icon: Default::default(),
                }
            });
            tracker.update(cx, |this, cx| this.capture(window, cx));
            cx.observe_release(&view, move |_, cx| {
                tracker.update(cx, |this, _| this.task = None);
                let locations = cx.global_mut::<WindowLocations>();
                locations.displays.remove(&id);
                if locations.main == Some(id) {
                    locations.main = None;
                }
                if cx.has_global::<WindowState>() {
                    flush(cx);
                }
            })
            .detach();
        }
        view
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn child_placement_uses_target_work_area_including_negative_origins_and_small_displays() {
        for (x, y, width, height) in [
            (-1920., 40., 1920., 1000.),
            (2560., -900., 1280., 680.),
            (0., 0., 640., 400.),
        ] {
            let area = Bounds::new(gpui::point(px(x), px(y)), size(px(width), px(height)));
            for saved in [
                None,
                Some(SavedSize {
                    width: 16000.,
                    height: 16000.,
                    maximized: true,
                }),
            ] {
                let mut options = WindowOptions {
                    window_min_size: Some(size(px(720.), px(440.))),
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1100.), px(740.)),
                    ))),
                    ..Default::default()
                };
                place(&mut options, saved, area);
                let bounds = options.window_bounds.unwrap();
                assert_eq!(
                    matches!(bounds, WindowBounds::Maximized(_)),
                    saved.is_some()
                );
                let rect = bounds.get_bounds();
                assert_eq!(rect.center(), area.center());
                assert!(rect.origin.x >= area.origin.x && rect.origin.y >= area.origin.y);
                assert!(rect.size.width <= area.size.width && rect.size.height <= area.size.height);
                let minimum = options.window_min_size.unwrap();
                assert!(minimum.width <= rect.size.width && minimum.height <= rect.size.height);
            }
        }
    }
    #[gpui::test]
    fn active_parent_location_is_available_during_update_and_removed_on_close(
        cx: &mut gpui::TestAppContext,
    ) {
        let parent = cx.update(|cx| {
            request("main", cx, WindowOptions::default(), |_, cx| {
                cx.new(|_| Probe)
            })
        });
        let parent = finish(cx, parent);
        cx.update_window(parent.into(), |_, window, cx| {
            window.activate_window();
            let id = window.window_handle().window_id();
            let primary = window.display(cx).unwrap().id();
            assert_eq!(source_display(cx), Some(primary));
            // A moved window replaces its live display without persisting it.
            let secondary = DisplayId::new(900);
            cx.global_mut::<WindowLocations>()
                .displays
                .insert(id, secondary);
            assert_eq!(source_display(cx), Some(secondary));
            let mut options = WindowOptions::default();
            // A disconnected display safely falls back to the primary.
            restore("settings", &mut options, cx);
            assert_eq!(
                options.display_id,
                cx.primary_display().map(|display| display.id())
            );
            assert!(options.window_bounds.is_some());
            // GPUI's movement notification refreshes the location even if size is unchanged.
            window.bounds_changed(cx);
            assert_eq!(source_display(cx), Some(primary));
        })
        .unwrap();
        // The child's placement is decided while the parent is the active window.
        let child = cx
            .update_window(parent.into(), |_, _, cx| {
                request("settings", cx, WindowOptions::default(), |_, cx| {
                    cx.new(|_| Probe)
                })
            })
            .unwrap();
        let child = finish(cx, child);
        cx.update_window(parent.into(), |_, window, cx| {
            child
                .update(cx, |_, child, cx| {
                    assert_eq!(
                        child.window_bounds().get_bounds().center(),
                        window.display(cx).unwrap().visible_bounds().center()
                    );
                    child.remove_window();
                })
                .unwrap();
            window.remove_window();
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let locations = cx.global::<WindowLocations>();
            assert!(locations.displays.is_empty());
            assert!(locations.main.is_none());
        });
    }
    #[gpui::test]
    fn a_double_request_opens_one_window_and_other_titles_open_their_own(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc};
        let handles = Rc::new(RefCell::new(Vec::new()));
        let ask = |title: &'static str, cx: &mut App| {
            let handles = handles.clone();
            let options = WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            open(
                "editor",
                cx,
                options,
                |_, cx| cx.new(|_| Probe),
                move |handle, _| handles.borrow_mut().push(handle.unwrap()),
            );
        };
        cx.update(|cx| {
            assert!(!opening(None, cx));
            ask("Editor: A", cx);
            ask("Editor: A", cx);
            ask("Editor: B", cx);
            assert!(opening(Some("editor"), cx) && !opening(Some("settings"), cx));
        });
        cx.run_until_parked();
        assert_eq!(handles.borrow().len(), 2, "One window per title");
        cx.update(|cx| {
            assert_eq!(cx.windows().len(), 2);
            assert!(!opening(None, cx));
            // Once it exists, asking again is a new request.
            ask("Editor: A", cx);
        });
        cx.run_until_parked();
        assert_eq!(handles.borrow().len(), 3);
    }
    #[test]
    fn roles_keep_sizes_separate_and_ignore_minimized_or_invalid_bounds() {
        let root = tempfile::tempdir().unwrap();
        let mut state = WindowState::load(root.path());
        let bounds = Bounds::new(gpui::point(px(1.), px(2.)), size(px(910.), px(610.)));
        assert!(state.record("editor", WindowBounds::Windowed(bounds)));
        state.record(
            "download-confirm",
            WindowBounds::Maximized(Bounds::new(Default::default(), size(px(700.), px(500.)))),
        );
        assert!(!state.record(
            "editor",
            WindowBounds::Windowed(Bounds::new(Default::default(), size(px(0.), px(0.))))
        ));
        state.flush().unwrap();
        let loaded = WindowState::load(root.path());
        assert_eq!(loaded.sizes["editor"].width, 910.);
        assert!(loaded.sizes["download-confirm"].maximized);
        assert!(!loaded.sizes.contains_key("settings"));
        fs::write(root.path().join("window-sizes.json"), b"broken").unwrap();
        assert!(WindowState::load(root.path()).sizes.is_empty());
    }
    struct Probe;
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
            gpui::div()
        }
    }
    #[gpui::test]
    fn resize_is_debounced_and_close_flushes_then_reopens_at_saved_size(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let defaults = || WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                size(px(760.), px(620.)),
            ))),
            ..Default::default()
        };
        let handle = cx.update(|cx| {
            cx.set_global(WindowState::load(root.path()));
            request("settings", cx, defaults(), |_, cx| cx.new(|_| Probe))
        });
        let handle = finish(cx, handle);
        cx.executor().advance_clock(Duration::from_millis(501));
        cx.run_until_parked();
        cx.simulate_window_resize(handle.into(), size(px(860.), px(660.)));
        cx.run_until_parked();
        assert_eq!(WindowState::load(root.path()).sizes["settings"].width, 760.);
        cx.executor().advance_clock(Duration::from_millis(501));
        cx.run_until_parked();
        assert_eq!(WindowState::load(root.path()).sizes["settings"].width, 860.);
        cx.simulate_window_resize(handle.into(), size(px(900.), px(680.)));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(WindowState::load(root.path()).sizes["settings"].width, 900.);
        let reopened = cx.update(|cx| {
            cx.set_global(WindowState::load(root.path()));
            request("settings", cx, defaults(), |_, cx| cx.new(|_| Probe))
        });
        let reopened = finish(cx, reopened);
        cx.update_window(reopened.into(), |_, window, _| {
            assert_eq!(
                window.window_bounds().get_bounds().size,
                size(px(900.), px(680.))
            );
        })
        .unwrap();
    }
    #[gpui::test]
    fn restore_keeps_defaults_first_time_and_clamps_oversized_maximized_restore_rect(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            let mut state = WindowState::load(root.path());
            state.record(
                "editor",
                WindowBounds::Maximized(Bounds::new(
                    Default::default(),
                    size(px(16000.), px(16000.)),
                )),
            );
            cx.set_global(state);
            let mut options = WindowOptions::default();
            restore("settings", &mut options, cx);
            assert!(options.window_bounds.is_none());
            restore("editor", &mut options, cx);
            let bounds = options.window_bounds.unwrap();
            assert!(matches!(bounds, WindowBounds::Maximized(_)));
            let display = cx.primary_display().unwrap().bounds().size;
            assert!(bounds.get_bounds().size.width < display.width);
            assert!(bounds.get_bounds().size.height < display.height);
        });
    }
}
