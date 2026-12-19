//! Memory slider bound to the existing numeric draft, without a second value to synchronize.
use crate::{theme, ui::input::TextInput};
use gpui::{
    App, Bounds, Context, Div, Entity, FocusHandle, MouseButton, Pixels, Role, SharedString,
    Stateful, canvas, div, prelude::*, px, relative, rgb,
};
use noxmera_core::memory::STEP;
use std::{cell::Cell, rc::Rc, sync::OnceLock};

/// Physical RAM of this computer in MiB, read once.
pub(crate) fn system_mib() -> Option<u64> {
    static TOTAL: OnceLock<Option<u64>> = OnceLock::new();
    *TOTAL.get_or_init(read_total)
}
#[cfg(target_os = "windows")]
fn read_total() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: MEMORYSTATUSEX is plain data; dwLength is set before the call.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0)
        .then_some(status.ullTotalPhys / (1024 * 1024))
}
#[cfg(target_os = "macos")]
fn read_total() -> Option<u64> {
    let mut bytes: u64 = 0;
    let mut length = std::mem::size_of::<u64>();
    // SAFETY: a NUL-terminated name and an output buffer of the size passed; hw.memsize
    // is a 64-bit integer on every macOS the launcher builds for.
    let status = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && length == std::mem::size_of::<u64>() && bytes > 0)
        .then_some(bytes / (1024 * 1024))
}
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn read_total() -> Option<u64> {
    None
}
/// The largest memory offered: this computer's RAM in whole steps (16 GiB if unknown).
pub(crate) fn ceiling() -> u32 {
    system_mib().map_or(16_384, |total| {
        (total.min(u64::from(u32::MAX)) as u32 / STEP * STEP).max(STEP)
    })
}
/// A typed value rounded up to the next step (7000 → 7168) and kept between one step and
/// this computer's RAM (2000000 becomes the RAM).
pub(crate) fn normalize(value: u64) -> u32 {
    let ceiling = ceiling();
    let rounded = value
        .div_ceil(u64::from(STEP))
        .saturating_mul(u64::from(STEP));
    rounded.clamp(u64::from(STEP), u64::from(ceiling)) as u32
}
/// [`normalize`] for the text field when it loses focus; other text stays as typed.
pub(crate) fn normalize_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(normalize(text.parse::<u64>().unwrap_or(u64::MAX)).to_string())
}
/// Steps for one wheel event: a mouse notch is one step, like pressing + or −
/// (Windows sends a notch as several lines); a touchpad's small deltas add up in
/// `carry` until they make a step. Positive means up.
pub(crate) fn wheel_steps(
    event: &gpui::ScrollEvent,
    line_height: gpui::Pixels,
    carry: &Cell<f32>,
) -> i32 {
    match event.delta {
        gpui::ScrollDelta::Lines(delta) => {
            carry.set(0.);
            if delta.y == 0. {
                0
            } else {
                // Lines per notch is a system setting (3 by default); never less than one.
                let notches = (delta.y.abs() / 3.).round().max(1.) as i32;
                notches * delta.y.signum() as i32
            }
        }
        gpui::ScrollDelta::Pixels(delta) => {
            let total = carry.get() + f32::from(delta.y) / (f32::from(line_height) * 3.);
            let steps = total.trunc();
            carry.set(total - steps);
            steps as i32
        }
    }
}
/// One step up or down from `value`, onto the steps: 6000 goes to 6144 or 5632.
pub(crate) fn stepped(value: u32, up: bool) -> u32 {
    let next = if up {
        (value / STEP + 1).saturating_mul(STEP)
    } else {
        value.div_ceil(STEP).saturating_sub(1).saturating_mul(STEP)
    };
    next.clamp(STEP, ceiling())
}

#[derive(Clone)]
pub(crate) struct MemorySlider {
    input: Entity<TextInput>,
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Rc<Cell<Option<Drag>>>,
    /// Wheel movement not yet turned into a step (touchpads send small deltas).
    wheel: Rc<Cell<f32>>,
}

#[derive(Clone, Copy)]
struct Drag {
    start: Pixels,
    offset: Pixels,
}
impl MemorySlider {
    pub fn new(input: Entity<TextInput>, cx: &mut App) -> Self {
        input.update(cx, |input, _| input.set_normalizer(normalize_text));
        Self {
            input,
            focus: cx.focus_handle(),
            bounds: Default::default(),
            drag: Default::default(),
            wheel: Default::default(),
        }
    }
    fn value(&self, cx: &App) -> u32 {
        self.input.read(cx).value().trim().parse().unwrap_or(512)
    }
    fn set(&self, value: u32, cx: &mut App) {
        self.input.update(cx, |input, cx| {
            input.set_value(&value.max(STEP).to_string(), cx)
        });
    }
    fn set_position(&self, x: Pixels, cx: &mut App) {
        let bounds = self.bounds.get();
        if bounds.size.width <= px(0.) {
            return;
        }
        let fraction = ((x - bounds.origin.x - px(6.)) / (bounds.size.width - px(12.)).max(px(1.)))
            .clamp(0., 1.) as f64;
        let maximum = f64::from(ceiling());
        let step = f64::from(STEP);
        let value = step + fraction * (maximum - step);
        let value = (value / step).round() * step;
        self.set(value.clamp(step, maximum) as u32, cx);
    }
    pub fn view<T: 'static>(
        &self,
        id: &'static str,
        index: usize,
        label: SharedString,
        disabled: bool,
        cx: &mut Context<T>,
    ) -> Stateful<Div> {
        let value = self.value(cx);
        // The track goes up to this computer's RAM.
        let maximum = ceiling();
        let amount =
            (value.saturating_sub(STEP) as f32 / (maximum - STEP).max(1) as f32).clamp(0., 1.);
        let palette = theme::palette(cx);
        let color = if disabled {
            palette.disabled
        } else {
            palette.focus
        };
        if disabled {
            self.drag.set(None);
        }
        let pointer = self.clone();
        let keyboard = self.clone();
        let wheel = self.clone();
        let measured = self.bounds.clone();
        let events = self.clone();
        div()
            .id((id, index))
            .debug_selector(move || format!("{id}-{index}"))
            .role(Role::Slider)
            .aria_label(label)
            .aria_description(format!("{value} MiB"))
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_w(px(80.))
            .h(px(crate::ui::input::FIELD_HEIGHT))
            .when(!disabled, |track| {
                track
                    .tab_index(0)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, event: &gpui::MouseDownEvent, window, cx| {
                            pointer.focus.focus(window, cx);
                            let bounds = pointer.bounds.get();
                            let center =
                                bounds.origin.x + px(6.) + (bounds.size.width - px(12.)) * amount;
                            let offset = event.position.x - center;
                            let on_thumb = offset.abs() <= px(6.);
                            pointer.drag.set(Some(Drag {
                                start: event.position.x,
                                offset: if on_thumb { offset } else { px(0.) },
                            }));
                            if !on_thumb {
                                pointer.set_position(event.position.x, cx);
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, _, cx| {
                        let value = match event.keystroke.key.as_str() {
                            "left" | "down" => stepped(keyboard.value(cx), false),
                            "right" | "up" => stepped(keyboard.value(cx), true),
                            "home" => STEP,
                            "end" => ceiling(),
                            _ => return,
                        };
                        keyboard.set(value, cx);
                        cx.stop_propagation();
                    }))
                    // The wheel over the slider: up adds a step, down removes one.
                    .on_scroll(
                        cx.listener(move |_, event: &gpui::ScrollEvent, window, cx| {
                            let steps = wheel_steps(event, window.line_height(), &wheel.wheel);
                            if steps != 0 {
                                let mut value = wheel.value(cx);
                                for _ in 0..steps.unsigned_abs().min(16) {
                                    value = stepped(value, steps > 0);
                                }
                                wheel.set(value, cx);
                            }
                            cx.stop_propagation();
                        }),
                    )
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(18.))
                    .h(px(4.))
                    .bg(rgb(palette.border)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(18.))
                    .w(relative(amount))
                    .h(px(4.))
                    .bg(rgb(color)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(amount))
                    .ml(px(-12. * amount))
                    .top(px(12.))
                    .w(px(12.))
                    .h(px(16.))
                    .bg(rgb(color))
                    .debug_selector(move || format!("{id}-thumb-{index}")),
            )
            .child(
                canvas(
                    move |bounds, _, _| measured.set(bounds),
                    move |_, (), window, _| {
                        if disabled {
                            return;
                        }
                        let moving = events.clone();
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            if event.pressed_button != Some(MouseButton::Left) {
                                moving.drag.set(None);
                                return;
                            }
                            if let Some(drag) = moving.drag.get() {
                                if event.position.x != drag.start {
                                    moving.set_position(event.position.x - drag.offset, cx);
                                }
                                cx.stop_propagation();
                            }
                        });
                        let releasing = events.clone();
                        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                            if phase.capture()
                                && event.button == MouseButton::Left
                                && let Some(drag) = releasing.drag.replace(None)
                            {
                                if event.position.x != drag.start {
                                    releasing.set_position(event.position.x - drag.offset, cx);
                                }
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        slider: MemorySlider,
        disabled: bool,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .w_full()
                .child(
                    self.slider
                        .view("memory-test", 0, "Memory (MiB)".into(), self.disabled, cx),
                )
                .child(div().w(px(100.)).child(self.slider.input.clone()))
        }
    }

    #[gpui::test]
    fn pointer_keyboard_and_numeric_draft_share_value_without_thumb_jump(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let view = cx.open_window(gpui::size(px(500.), px(120.)), |_, cx| {
            let input = cx.new(|cx| {
                let mut input = TextInput::new("MiB", 16, cx);
                input.set_value("6000", cx);
                input
            });
            Fixture {
                slider: MemorySlider::new(input, cx),
                disabled: false,
            }
        });
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        let value = |cx: &mut gpui::TestAppContext| {
            view.read_with(cx, |this, cx| this.slider.value(cx))
                .unwrap()
        };
        draw(cx);
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        let thumb = visual.debug_bounds("memory-test-thumb-0").unwrap();
        let track = visual.debug_bounds("memory-test-0").unwrap();
        visual.simulate_click(thumb.center(), Default::default());
        assert_eq!(
            value(cx),
            6000,
            "Clicking the thumb preserves an exact typed value"
        );
        cx.simulate_keystrokes(view.into(), "right");
        assert_eq!(
            value(cx),
            6144.min(ceiling()),
            "Keys move onto the 512 MiB steps"
        );
        // The wheel over the slider: up adds a step, down removes one.
        let wheel = |cx: &mut gpui::TestAppContext, lines: f32| {
            cx.update_window(view.into(), |_, window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                        position: track.center(),
                        delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .unwrap();
        };
        let before = value(cx);
        wheel(cx, 1.);
        assert_eq!(value(cx), stepped(before, true));
        wheel(cx, -1.);
        wheel(cx, -1.);
        assert_eq!(value(cx), stepped(before, false));
        // Windows sends one notch as three lines: still one step, like + or −.
        let before = value(cx);
        wheel(cx, 3.);
        assert_eq!(value(cx), stepped(before, true), "one notch is one step");
        draw(cx);
        draw(cx);
        let thumb = visual.debug_bounds("memory-test-thumb-0").unwrap();
        visual.simulate_mouse_down(thumb.center(), MouseButton::Left, Default::default());
        let beyond = gpui::point(track.right() + px(30.), track.center().y);
        visual.simulate_mouse_move(beyond, Some(MouseButton::Left), Default::default());
        visual.simulate_mouse_up(beyond, MouseButton::Left, Default::default());
        assert_eq!(
            value(cx),
            ceiling(),
            "Dragging continues outside the track, up to the RAM"
        );
        cx.simulate_keystrokes(view.into(), "home");
        assert_eq!(value(cx), STEP);
        view.update(cx, |this, _, cx| {
            this.slider
                .input
                .update(cx, |input, cx| input.set_value("32768", cx));
            cx.notify();
        })
        .unwrap();
        draw(cx);
        let thumb = visual.debug_bounds("memory-test-thumb-0").unwrap();
        assert_eq!(
            thumb.right(),
            track.right(),
            "A value above the RAM sits at the end until the field rounds it"
        );
        assert_eq!(value(cx), 32_768);
        view.update(cx, |this, _, cx| {
            this.disabled = true;
            cx.notify();
        })
        .unwrap();
        draw(cx);
        visual.simulate_click(track.center(), Default::default());
        cx.simulate_keystrokes(view.into(), "left");
        assert_eq!(
            value(cx),
            32_768,
            "Busy forms cannot change through the slider"
        );
    }
    #[test]
    fn typed_memory_rounds_up_to_a_step_within_the_ram() {
        assert_eq!(normalize(7000), 7168.min(ceiling()));
        assert_eq!(normalize(7168), 7168.min(ceiling()));
        assert_eq!(normalize(100), STEP);
        assert_eq!(normalize(2_000_000), ceiling());
        assert_eq!(
            normalize_text(" 7000 ").as_deref(),
            Some(normalize(7000).to_string().as_str())
        );
        assert_eq!(
            normalize_text("99999999999999999999999").map(|v| v.parse::<u32>().unwrap()),
            Some(ceiling())
        );
        assert_eq!(normalize_text("7 GB"), None);
        assert_eq!(normalize_text(""), None);
        assert_eq!(stepped(6000, true), 6144.min(ceiling()));
        assert_eq!(stepped(6000, false), 5632);
        assert_eq!(stepped(512, false), STEP);
        assert_eq!(ceiling() % STEP, 0);
    }
}
