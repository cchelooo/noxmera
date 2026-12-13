//! Temporary, window-scoped raw input. No global keyboard hook or polling.
use gpui::{Bounds, MouseButton, NavigationDirection, Pixels, Point, prelude::*};
use std::{cell::Cell, rc::Rc};

/// Result of one key recording. As in Minecraft, Escape unbinds; mouse buttons are
/// bindable, so cancelling needs its own target (the Cancel link) or losing focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Captured {
    Key(String),
    Clear,
    Cancel,
}

/// Window position of the Cancel link while recording, in logical pixels. Clicks
/// inside it cancel instead of binding a mouse button.
#[derive(Clone, Default)]
pub struct CancelArea(Rc<Cell<Option<Bounds<Pixels>>>>);
impl CancelArea {
    pub fn set(&self, bounds: Option<Bounds<Pixels>>) {
        self.0.set(bounds);
    }
    pub fn contains(&self, position: Point<Pixels>) -> bool {
        self.0
            .get()
            .is_some_and(|bounds| bounds.contains(&position))
    }
}

/// Underlined Cancel link for a key recording; it records its own bounds.
pub fn cancel_link(
    id: impl Into<gpui::ElementId>,
    area: &CancelArea,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let area = area.clone();
    let label = crate::i18n::text(cx, "Cancel");
    gpui::div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .text_size(crate::ui::typography::sm())
        .underline()
        .cursor_pointer()
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .child(label)
        .child(
            gpui::canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
}

/// Minecraft's value for a key with nothing assigned.
pub const UNBOUND: &str = "key.keyboard.unknown";

pub fn mouse_key(button: MouseButton) -> String {
    mouse_number(match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::Navigate(NavigationDirection::Back) => 3,
        MouseButton::Navigate(NavigationDirection::Forward) => 4,
    })
}
fn mouse_number(zero_based: usize) -> String {
    match zero_based {
        0 => "key.mouse.left".into(),
        1 => "key.mouse.right".into(),
        2 => "key.mouse.middle".into(),
        n => format!("key.mouse.{}", n + 1),
    }
}

pub fn key_label(value: &str, cx: &gpui::App) -> String {
    if value == "key.keyboard.unknown" {
        return crate::i18n::text(cx, "Unassigned").to_string();
    }
    if let Some(mouse) = value.strip_prefix("key.mouse.") {
        return format!("MOUSE {}", mouse.replace('.', " ").to_uppercase());
    }
    value
        .strip_prefix("key.keyboard.")
        .unwrap_or(value)
        .replace('.', " ")
        .to_uppercase()
}

pub fn keyboard_key(key: &str) -> Option<String> {
    let key = match key {
        "space" => "space",
        "backspace" => "backspace",
        "return" | "enter" => "enter",
        "tab" => "tab",
        "ctrl" | "control" => "left.control",
        "alt" => "left.alt",
        "shift" => "left.shift",
        "cmd" | "super" => "left.win",
        "pageup" => "page.up",
        "pagedown" => "page.down",
        "-" => "minus",
        "=" => "equal",
        "[" => "left.bracket",
        "]" => "right.bracket",
        ";" => "semicolon",
        "'" => "apostrophe",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        "\\" => "backslash",
        "`" => "grave.accent",
        value => value,
    };
    let value = format!("key.keyboard.{}", key.to_lowercase());
    noxmera_core::minecraft_settings::valid_key(&value).then_some(value)
}

#[cfg(target_os = "macos")]
mod mac {
    use super::mouse_number;
    use block2::RcBlock;
    use futures::channel::oneshot;
    use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
    use objc2_app_kit::{
        NSEvent, NSEventMask, NSEventType, NSView, NSVisualEffectBlendingMode,
        NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{cell::RefCell, ptr::NonNull};

    pub struct Capture {
        monitor: Retained<AnyObject>,
        content: Retained<NSView>,
        blur: Vec<Retained<NSVisualEffectView>>,
    }
    impl Capture {
        pub fn start(
            window: &gpui::Window,
            cancel: &super::CancelArea,
        ) -> Option<(Self, oneshot::Receiver<super::Captured>)> {
            use super::Captured;
            let mtm = MainThreadMarker::new()?;
            let RawWindowHandle::AppKit(handle) =
                HasWindowHandle::window_handle(window).ok()?.as_raw()
            else {
                return None;
            };
            // SAFETY: the borrowed AppKit handle belongs to this live GPUI window.
            // Retain its NSView instead of guessing the application's current key window.
            let native_view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            let window = native_view.window()?;
            let window_number = window.windowNumber();
            let content = window.contentView()?;
            let (sender, receiver) = oneshot::channel();
            let sender = RefCell::new(Some(sender));
            let cancel = cancel.clone();
            let view = content.clone();
            let callback = RcBlock::new(move |event: NonNull<NSEvent>| {
                // SAFETY: AppKit supplies a live NSEvent for this local callback.
                let native = unsafe { event.as_ref() };
                if native.windowNumber() != window_number || sender.borrow().is_none() {
                    return event.as_ptr();
                }
                let key = match native.r#type() {
                    NSEventType::LeftMouseDown => {
                        // AppKit counts from the bottom-left corner; GPUI from the top-left.
                        let location = native.locationInWindow();
                        let height = view.bounds().size.height;
                        let position = gpui::point(
                            gpui::px(location.x as f32),
                            gpui::px((height - location.y) as f32),
                        );
                        Some(if cancel.contains(position) {
                            Captured::Cancel
                        } else {
                            Captured::Key(mouse_number(0))
                        })
                    }
                    NSEventType::RightMouseDown | NSEventType::OtherMouseDown => Some(
                        Captured::Key(mouse_number(native.buttonNumber().max(0) as usize)),
                    ),
                    NSEventType::KeyDown if !native.isARepeat() => {
                        if native.keyCode() == 53 {
                            Some(Captured::Clear)
                        } else {
                            mac_key(native.keyCode())
                                .map(|k| Captured::Key(format!("key.keyboard.{k}")))
                        }
                    }
                    NSEventType::FlagsChanged => {
                        let code = native.keyCode();
                        let flags = native.modifierFlags().0;
                        let pressed = match code {
                            56 => flags & 0x2 != 0,
                            60 => flags & 0x4 != 0,
                            59 => flags & 0x1 != 0,
                            62 => flags & 0x2000 != 0,
                            58 => flags & 0x20 != 0,
                            61 => flags & 0x40 != 0,
                            55 => flags & 0x8 != 0,
                            54 => flags & 0x10 != 0,
                            57 => true, // Caps Lock toggles on both presses.
                            _ => false,
                        };
                        pressed
                            .then(|| {
                                mac_key(code).map(|k| Captured::Key(format!("key.keyboard.{k}")))
                            })
                            .flatten()
                    }
                    _ => None,
                };
                if let Some(key) = key {
                    if let Some(sender) = sender.borrow_mut().take() {
                        let _ = sender.send(key);
                    }
                    return std::ptr::null_mut(); // Do not also activate a background control/shortcut.
                }
                event.as_ptr()
            });
            let mask = NSEventMask::KeyDown
                | NSEventMask::FlagsChanged
                | NSEventMask::LeftMouseDown
                | NSEventMask::RightMouseDown
                | NSEventMask::OtherMouseDown;
            // SAFETY: callback returns the supplied live event or null. AppKit copies
            // the block; the retained token is removed in Drop on the main thread.
            let monitor =
                unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &callback) }?;
            let mut blur = Vec::new();
            for _ in 0..4 {
                let view = NSVisualEffectView::initWithFrame(mtm.alloc(), NSRect::ZERO);
                view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
                view.setMaterial(NSVisualEffectMaterial::HUDWindow);
                view.setState(NSVisualEffectState::Active);
                content.addSubview(&view);
                blur.push(view);
            }
            Some((
                Self {
                    monitor,
                    content,
                    blur,
                },
                receiver,
            ))
        }
        /// Four non-overlapping native blur regions leave the GPUI dialog sharp.
        pub fn layout(&self, width: f32, height: f32) {
            let bounds = self.content.bounds();
            let w = bounds.size.width;
            let h = bounds.size.height;
            let center_w = f64::from(width).min(w);
            let center_h = f64::from(height).min(h);
            let x = (w - center_w) / 2.;
            let y = (h - center_h) / 2.;
            let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
            let frames = [
                rect(0., 0., w, y),
                rect(0., y + center_h, w, y),
                rect(0., y, x, center_h),
                rect(x + center_w, y, x, center_h),
            ];
            for (view, frame) in self.blur.iter().zip(frames) {
                view.setFrame(frame);
            }
        }
    }
    impl Drop for Capture {
        fn drop(&mut self) {
            // SAFETY: token is exactly the one returned by NSEvent registration.
            unsafe {
                NSEvent::removeMonitor(&self.monitor);
            }
            for view in &self.blur {
                view.removeFromSuperview();
            }
        }
    }
    // Apple virtual key codes are physical; Minecraft's GLFW bindings are too.
    fn mac_key(code: u16) -> Option<&'static str> {
        Some(match code {
            0 => "a",
            1 => "s",
            2 => "d",
            3 => "f",
            4 => "h",
            5 => "g",
            6 => "z",
            7 => "x",
            8 => "c",
            9 => "v",
            10 => "world.1",
            11 => "b",
            12 => "q",
            13 => "w",
            14 => "e",
            15 => "r",
            16 => "y",
            17 => "t",
            18 => "1",
            19 => "2",
            20 => "3",
            21 => "4",
            22 => "6",
            23 => "5",
            24 => "equal",
            25 => "9",
            26 => "7",
            27 => "minus",
            28 => "8",
            29 => "0",
            30 => "right.bracket",
            31 => "o",
            32 => "u",
            33 => "left.bracket",
            34 => "i",
            35 => "p",
            36 => "enter",
            37 => "l",
            38 => "j",
            39 => "apostrophe",
            40 => "k",
            41 => "semicolon",
            42 => "backslash",
            43 => "comma",
            44 => "slash",
            45 => "n",
            46 => "m",
            47 => "period",
            48 => "tab",
            49 => "space",
            50 => "grave.accent",
            51 => "backspace",
            54 => "right.win",
            55 => "left.win",
            56 => "left.shift",
            57 => "caps.lock",
            58 => "left.alt",
            59 => "left.control",
            60 => "right.shift",
            61 => "right.alt",
            62 => "right.control",
            64 => "f17",
            65 => "keypad.decimal",
            67 => "keypad.multiply",
            69 => "keypad.add",
            71 => "num.lock",
            75 => "keypad.divide",
            76 => "keypad.enter",
            78 => "keypad.subtract",
            79 => "f18",
            80 => "f19",
            81 => "keypad.equal",
            82 => "keypad.0",
            83 => "keypad.1",
            84 => "keypad.2",
            85 => "keypad.3",
            86 => "keypad.4",
            87 => "keypad.5",
            88 => "keypad.6",
            89 => "keypad.7",
            90 => "f20",
            91 => "keypad.8",
            92 => "keypad.9",
            96 => "f5",
            97 => "f6",
            98 => "f7",
            99 => "f3",
            100 => "f8",
            101 => "f9",
            103 => "f11",
            105 => "f13",
            106 => "f16",
            107 => "f14",
            109 => "f10",
            111 => "f12",
            113 => "f15",
            114 => "insert",
            115 => "home",
            116 => "page.up",
            117 => "delete",
            118 => "f4",
            119 => "end",
            120 => "f2",
            121 => "page.down",
            122 => "f1",
            123 => "left",
            124 => "right",
            125 => "down",
            126 => "up",
            _ => return None,
        })
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn physical_keys_include_sides_and_keypad() {
            assert_eq!(mac_key(60), Some("right.shift"));
            assert_eq!(mac_key(59), Some("left.control"));
            assert_eq!(mac_key(76), Some("keypad.enter"));
            assert_eq!(mac_key(48), Some("tab"));
            assert_eq!(mac_key(63), None); // Fn is handled by the OS, not a GLFW key.
        }
    }
}
#[cfg(target_os = "macos")]
pub use mac::Capture;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::Capture;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mouse_bindings_use_minecraft_one_based_extra_buttons() {
        assert_eq!(mouse_number(0), "key.mouse.left");
        assert_eq!(
            mouse_key(MouseButton::Navigate(NavigationDirection::Back)),
            "key.mouse.4"
        );
        assert_eq!(
            mouse_key(MouseButton::Navigate(NavigationDirection::Forward)),
            "key.mouse.5"
        );
        assert_eq!(mouse_number(7), "key.mouse.8");
    }
}
