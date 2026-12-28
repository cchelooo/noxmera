//! How big each kind of window was and where it was closed, by role and in logical pixels;
//! no instance names or idle polling.
use gpui::AppContext;
use gpui::{
    App, Bounds, Context, DisplayId, Entity, Global, Pixels, PlatformDisplay, Point, Render, Size,
    Task, Window, WindowBounds, WindowHandle, WindowId, WindowOptions, point, px, size,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
const LIMIT: u64 = 32768;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SavedWindow {
    width: f32,
    height: f32,
    maximized: bool,
    /// Launchers before 1.4.0 only wrote the size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
}
/// The corner of a window, counted from the one of its monitor: where that monitor is among
/// the others may change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    display: String,
    x: f32,
    y: f32,
}
impl Place {
    fn of(corner: Point<Pixels>, display: &dyn PlatformDisplay) -> Option<Self> {
        let from = corner - display.bounds().origin;
        let place = Self {
            display: display.uuid().ok()?.to_string(),
            x: f32::from(from.x),
            y: f32::from(from.y),
        };
        place.valid().then_some(place)
    }
    fn valid(&self) -> bool {
        let near = |value: f32| value.is_finite() && value.abs() <= 16384.;
        near(self.x) && near(self.y) && self.display.len() <= 64
    }
    fn is_on(&self, display: &dyn PlatformDisplay) -> bool {
        display
            .uuid()
            .is_ok_and(|id| id.to_string() == self.display)
    }
}
impl SavedWindow {
    fn valid(&self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && (160. ..=16384.).contains(&self.width)
            && (120. ..=16384.).contains(&self.height)
    }
}
#[derive(Serialize, Deserialize)]
struct Saved {
    schema: u32,
    sizes: BTreeMap<String, SavedWindow>,
}
pub struct WindowState {
    path: PathBuf,
    sizes: BTreeMap<String, SavedWindow>,
    dirty: bool,
}
impl Global for WindowState {}
/// The windows that are open, apart from what is saved. Asking here also works while the
/// window of an event is temporarily leased out of App.
#[derive(Default)]
struct OpenWindows(HashMap<WindowId, OpenWindow>);
struct OpenWindow {
    key: &'static str,
    display: Option<DisplayId>,
    corner: Point<Pixels>,
}
impl Global for OpenWindows {}
fn source_display(cx: &App) -> Option<DisplayId> {
    let open = &cx.try_global::<OpenWindows>()?.0;
    let active = cx.active_window();
    let active = active.and_then(|window| open.get(&window.window_id())?.display);
    active.or_else(|| open.values().find(|window| window.key == "main")?.display)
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
                    .filter(|(_, saved)| saved.valid())
                    .map(|(key, mut saved)| {
                        saved.place = saved.place.filter(Place::valid);
                        (key, saved)
                    })
                    .collect(),
            )
        })();
        Self {
            path,
            sizes: read.unwrap_or_default(),
            dirty: false,
        }
    }
    fn record(&mut self, key: &str, bounds: WindowBounds, place: Option<Place>) -> bool {
        let rect = bounds.get_bounds();
        let next = SavedWindow {
            width: f32::from(rect.size.width),
            height: f32::from(rect.size.height),
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
            place,
        };
        if !next.valid() || self.sizes.get(key) == Some(&next) {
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
/// Decides where a window opens: where one of its kind was closed, or else in the middle of
/// the monitor of the active one. `true` when it goes to one side of another that is open.
fn restore(key: &str, options: &mut WindowOptions, cx: &App) -> bool {
    let saved = cx.try_global::<WindowState>();
    let saved = saved.and_then(|state| state.sizes.get(key)).cloned();
    let displays = cx.displays();
    let place = saved.as_ref().and_then(|saved| saved.place.as_ref());
    let home = place.filter(|_| options.display_id.is_none());
    let home = home.and_then(|place| {
        let mut displays = displays.iter();
        let display = displays.find(|display| place.is_on(&***display))?;
        let corner = display.bounds().origin + point(px(place.x), px(place.y));
        Some((display.clone(), corner))
    });
    let (display, mut corner) = match home {
        Some((display, corner)) => (Some(display), Some(corner)),
        None => {
            let requested = options
                .display_id
                .or_else(|| (key != "main").then(|| source_display(cx)).flatten());
            if saved.is_none() && requested.is_none() {
                return false;
            }
            let mut displays = displays.into_iter();
            let display = displays.find(|display| Some(display.id()) == requested);
            (display.or_else(|| cx.primary_display()), None)
        }
    };
    let mut beside = false;
    if let (Some(corner), Some(open)) = (&mut corner, cx.try_global::<OpenWindows>()) {
        let same = |a: Pixels, b: Pixels| f32::from(a - b).abs() < 8.;
        for _ in 0..open.0.len() {
            let mut others = open.0.values().filter(|window| window.key == key);
            if others.any(|other| same(other.corner.x, corner.x) && same(other.corner.y, corner.y))
            {
                *corner += point(px(32.), px(32.));
                beside = true;
            }
        }
    }
    options.display_id = display.as_ref().map(|display| display.id());
    let available = display
        .map(|d| d.visible_bounds())
        .unwrap_or(Bounds::new(Default::default(), size(px(1920.), px(1080.))));
    place_in(options, saved.as_ref(), corner, available);
    beside
}
fn place_in(
    options: &mut WindowOptions,
    saved: Option<&SavedWindow>,
    corner: Option<Point<Pixels>>,
    available: Bounds<Pixels>,
) {
    let initial = options
        .window_bounds
        .unwrap_or(WindowBounds::Windowed(Bounds::new(
            Default::default(),
            size(px(900.), px(700.)),
        )));
    let desired = saved.map_or(initial.get_bounds().size, |saved| {
        size(px(saved.width), px(saved.height))
    });
    // What was there fits again, up to the edges: it may be half of the screen.
    let corner = corner.filter(|_| {
        desired.width <= available.size.width + px(1.)
            && desired.height <= available.size.height + px(1.)
    });
    let max = if corner.is_some() {
        available.size
    } else {
        size(
            (available.size.width - px(32.)).max(px(160.)),
            (available.size.height - px(64.)).max(px(120.)),
        )
    };
    let minimum = options.window_min_size.unwrap_or(size(px(160.), px(120.)));
    let minimum = Size {
        width: minimum.width.min(max.width),
        height: minimum.height.min(max.height),
    };
    options.window_min_size = Some(minimum);
    let restored = size(
        desired.width.max(minimum.width).min(max.width),
        desired.height.max(minimum.height).min(max.height),
    );
    let middle = available.origin + ((available.size - restored) / 2.).into();
    let corner = corner.map_or(middle, |corner| within_reach(corner, restored, available));
    let bounds = Bounds::new(corner, restored);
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
/// The same corner, unless the title bar or more than half of the window would be out of
/// the monitor: GPUI puts those somewhere else.
fn within_reach(corner: Point<Pixels>, size: Size<Pixels>, area: Bounds<Pixels>) -> Point<Pixels> {
    let half = size / 2.;
    let last = area.bottom_right() - point(half.width + px(1.), half.height + px(1.));
    point(
        corner.x.min(last.x).max(area.left() - half.width),
        corner.y.min(last.y).max(area.top()),
    )
}
struct Tracker {
    key: &'static str,
    task: Option<Task<()>>,
    /// It was opened to one side of another one. That step is not the player's, so it is not
    /// saved: each time it would go further.
    beside: bool,
    untouched: Option<(WindowBounds, Option<Place>)>,
    /// What to save when it closes: another one of its kind may have saved its own since.
    last: Option<(WindowBounds, Option<Place>)>,
    #[cfg(target_os = "windows")]
    icon: crate::platform::WindowIcon,
}
impl Tracker {
    fn capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "windows")]
        self.icon.sync(window, cx);
        let bounds = crate::platform::shown_bounds(window);
        let corner = bounds.get_bounds().origin;
        let display = window.display(cx);
        cx.global_mut::<OpenWindows>().0.insert(
            window.window_handle().window_id(),
            OpenWindow {
                key: self.key,
                display: display.as_ref().map(|display| display.id()),
                corner,
            },
        );
        let place = display.and_then(|display: Rc<_>| Place::of(corner, &*display));
        self.save(bounds, place, cx);
    }
    fn save(&mut self, bounds: WindowBounds, place: Option<Place>, cx: &mut Context<Self>) {
        let now = (bounds, place);
        if std::mem::take(&mut self.beside) {
            self.untouched = Some(now);
            return;
        }
        if self.untouched.as_ref() == Some(&now) {
            return;
        }
        self.untouched = None;
        self.last = Some(now);
        if !self.write_down(cx) {
            return;
        }
        self.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |_, cx| flush(cx));
        }));
    }
    fn write_down(&self, cx: &mut Context<Self>) -> bool {
        let Some((bounds, place)) = self.last.clone() else {
            return false;
        };
        cx.has_global::<WindowState>()
            && cx
                .global_mut::<WindowState>()
                .record(self.key, bounds, place)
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
    let beside = restore(key, &mut options, cx);
    crate::platform::titlebar_options(&mut options);
    cx.default_global::<OpenWindows>();
    cx.open_window(options, move |window, cx| {
        let view = build(window, cx);
        let id = window.window_handle().window_id();
        {
            let tracker = cx.new(|cx| {
                cx.observe_window_bounds(window, |this: &mut Tracker, window, cx| {
                    this.capture(window, cx)
                })
                .detach();
                // GPUI knows about a new monitor after the move that took it there.
                cx.observe_window_display(window, |this: &mut Tracker, window, cx| {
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
                    beside,
                    untouched: None,
                    last: None,
                    #[cfg(target_os = "windows")]
                    icon: Default::default(),
                }
            });
            tracker.update(cx, |this, cx| this.capture(window, cx));
            cx.observe_release(&view, move |_, cx| {
                tracker.update(cx, |this, cx| {
                    this.task = None;
                    this.write_down(cx);
                });
                cx.global_mut::<OpenWindows>().0.remove(&id);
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
                Some(SavedWindow {
                    width: 16000.,
                    height: 16000.,
                    maximized: true,
                    place: None,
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
                // Where it was says nothing when it does not fit any more.
                let corner = saved.is_some().then_some(area.origin);
                place_in(&mut options, saved.as_ref(), corner, area);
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
            let open = &mut cx.global_mut::<OpenWindows>().0;
            open.get_mut(&id).unwrap().display = Some(secondary);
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
            assert!(cx.global::<OpenWindows>().0.is_empty());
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
        assert!(state.record("editor", WindowBounds::Windowed(bounds), None));
        state.record(
            "download-confirm",
            WindowBounds::Maximized(Bounds::new(Default::default(), size(px(700.), px(500.)))),
            None,
        );
        assert!(!state.record(
            "editor",
            WindowBounds::Windowed(Bounds::new(Default::default(), size(px(0.), px(0.)))),
            None,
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
                None,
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

    /// Where the window is now, from the corner of the only monitor there is in tests.
    fn corner(handle: WindowHandle<Probe>, cx: &mut gpui::TestAppContext) -> (f32, f32) {
        let at = |_: gpui::AnyView, window: &mut Window, _: &mut App| {
            let corner = window.window_bounds().get_bounds().origin;
            (f32::from(corner.x), f32::from(corner.y))
        };
        cx.update_window(handle.into(), at).unwrap()
    }
    fn opens(key: &'static str, cx: &mut gpui::TestAppContext) -> WindowHandle<Probe> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(560.), px(240.)),
                size(px(800.), px(600.)),
            ))),
            ..Default::default()
        };
        let window = cx.update(|cx| request(key, cx, options, |_, cx| cx.new(|_| Probe)));
        finish(cx, window)
    }
    fn closes(handle: WindowHandle<Probe>, cx: &mut gpui::TestAppContext) {
        cx.update_window(handle.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
    /// The player leaves a window at this corner.
    fn leaves(key: &str, x: f32, y: f32, cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let display = cx.primary_display().unwrap();
            let corner = point(px(x), px(y));
            let bounds = Bounds::new(corner, size(px(800.), px(600.)));
            let place = Place::of(corner, &*display);
            let state = cx.global_mut::<WindowState>();
            state.record(key, WindowBounds::Windowed(bounds), place);
        });
    }
    #[gpui::test]
    fn any_window_opens_where_it_was_closed(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(WindowState::load(root.path())));
        let first = opens("a-window-of-tomorrow", cx);
        assert_eq!(
            corner(first, cx),
            (560., 240.),
            "the first time, in the middle"
        );
        closes(first, cx);
        leaves("a-window-of-tomorrow", 37., 5., cx);
        cx.update(|cx| {
            flush(cx);
            cx.set_global(WindowState::load(root.path()));
        });
        for _ in 0..3 {
            let again = opens("a-window-of-tomorrow", cx);
            assert_eq!(corner(again, cx), (37., 5.));
            closes(again, cx);
        }
        // Another kind has its own place.
        let other = opens("settings", cx);
        assert_eq!(corner(other, cx), (560., 240.));
        closes(other, cx);
        // Its monitor is not connected: in the middle of the one there is.
        let state = root.path().join("window-sizes.json");
        let text = fs::read_to_string(&state).unwrap();
        let monitor = cx.update(|cx| cx.primary_display().unwrap().uuid().unwrap().to_string());
        fs::write(&state, text.replace(&monitor, "another")).unwrap();
        cx.update(|cx| cx.set_global(WindowState::load(root.path())));
        let elsewhere = opens("a-window-of-tomorrow", cx);
        assert_eq!(corner(elsewhere, cx), (560., 240.));
    }
    #[gpui::test]
    fn two_windows_of_a_kind_do_not_hide_each_other_nor_walk_away(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(WindowState::load(root.path())));
        leaves("editor", 100., 50., cx);
        for _ in 0..3 {
            let windows = [(); 3].map(|_| opens("editor", cx));
            let corners = windows.map(|window| corner(window, cx));
            assert_eq!(corners, [(100., 50.), (132., 82.), (164., 114.)]);
            for window in windows {
                closes(window, cx);
            }
        }
        // The last one to close says where, even if another one moved after it.
        let window = opens("editor", cx);
        leaves("editor", 500., 200., cx);
        closes(window, cx);
        let window = opens("editor", cx);
        assert_eq!(corner(window, cx), (100., 50.));
    }
    #[test]
    fn a_window_that_would_be_out_of_reach_is_brought_back() {
        let area = Bounds::new(point(px(-1920.), px(40.)), size(px(1920.), px(1000.)));
        let own = size(px(800.), px(600.));
        let at = |x: f32, y: f32| {
            let corner = within_reach(point(px(x), px(y)), own, area);
            (f32::from(corner.x), f32::from(corner.y))
        };
        assert_eq!(at(-1500., 300.), (-1500., 300.));
        // Partly outside, as it was left.
        assert_eq!(at(-2200., 700.), (-2200., 700.));
        assert_eq!(at(-9000., -500.), (-2320., 40.));
        assert_eq!(at(9000., 9000.), (-401., 739.));
        // Half of the screen, from edge to edge.
        let mut options = WindowOptions::default();
        let half = SavedWindow {
            width: 960.,
            height: 1000.,
            maximized: false,
            place: None,
        };
        place_in(&mut options, Some(&half), Some(area.origin), area);
        let bounds = options.window_bounds.unwrap().get_bounds();
        assert_eq!(bounds, Bounds::new(area.origin, size(px(960.), px(1000.))));
    }
    #[test]
    fn sizes_saved_without_a_place_are_kept_and_a_broken_place_is_not() {
        let root = tempfile::tempdir().unwrap();
        let size = r#""width":900.0,"height":700.0,"maximized":false"#;
        let broken = r#""place":{"display":"x","x":-32000.0,"y":-32000.0}"#;
        let text = format!(
            r#"{{"schema":1,"sizes":{{"editor":{{{size}}},"settings":{{{size},{broken}}}}}}}"#
        );
        fs::write(root.path().join("window-sizes.json"), text).unwrap();
        let sizes = WindowState::load(root.path()).sizes;
        for key in ["editor", "settings"] {
            assert_eq!((sizes[key].width, sizes[key].place.clone()), (900., None));
        }
    }
}
