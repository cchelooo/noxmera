//! A temporary subclass of the settings window, confined to the GPUI UI thread.
use futures::channel::oneshot;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{Cell, RefCell};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SNAPSHOT},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

use super::{CancelArea, Captured};

struct State {
    sender: RefCell<Option<oneshot::Sender<Captured>>>,
    alive: Cell<bool>,
    cancel: CancelArea,
    /// Physical pixels per logical pixel, to compare clicks with the Cancel link.
    scale: f32,
}

pub struct Capture {
    hwnd: HWND,
    state: Box<State>,
}

impl Capture {
    pub fn start(
        window: &gpui::Window,
        cancel: &CancelArea,
    ) -> Option<(Self, oneshot::Receiver<Captured>)> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let hwnd = handle.hwnd.get() as HWND;
        Self::for_hwnd(hwnd, cancel.clone(), window.scale_factor())
    }

    // Called only with a window owned by the current thread.
    fn for_hwnd(
        hwnd: HWND,
        cancel: CancelArea,
        scale: f32,
    ) -> Option<(Self, oneshot::Receiver<Captured>)> {
        let (sender, receiver) = oneshot::channel();
        let state = Box::new(State {
            sender: RefCell::new(Some(sender)),
            alive: Cell::new(true),
            cancel,
            scale,
        });
        let ptr = &*state as *const State as usize;
        // SAFETY: GPUI supplies a live HWND on its owning thread. The boxed state
        // stays at this address until Drop removes this exact subclass.
        if unsafe { SetWindowSubclass(hwnd, Some(capture_message), ptr, ptr) } == 0 {
            return None;
        }
        Some((Self { hwnd, state }, receiver))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if self.state.alive.get() {
            let id = &*self.state as *const State as usize;
            // SAFETY: installed by start on this thread and removed before the
            // state is freed. WM_NCDESTROY marks destroyed HWNDs as no longer live.
            unsafe { RemoveWindowSubclass(self.hwnd, Some(capture_message), id) };
        }
    }
}

unsafe extern "system" fn capture_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: data points to the boxed State owned by the registered Capture.
    // Sending on the oneshot only wakes the GPUI task; it does not free State.
    let state = unsafe { &*(data as *const State) };
    if message == WM_NCDESTROY {
        state.alive.set(false);
        unsafe { RemoveWindowSubclass(hwnd, Some(capture_message), id) };
    }
    let binding = match message {
        WM_KILLFOCUS | WM_NCDESTROY => Some(Captured::Cancel),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if wparam == usize::from(VK_ESCAPE) {
                Some(Captured::Clear) // Escape unbinds, as in Minecraft.
            } else if wparam == usize::from(VK_CONTROL) && precedes_alt_gr(hwnd, lparam) {
                None
            } else {
                let scan = ((lparam >> 16) & 0xff) as u16;
                let extended = lparam & (1 << 24) != 0;
                scan_key(scan, extended).map(|key| Captured::Key(format!("key.keyboard.{key}")))
            }
        }
        // Windows reports Print Screen only when it is released.
        WM_KEYUP | WM_SYSKEYUP if wparam == usize::from(VK_SNAPSHOT) => {
            Some(Captured::Key("key.keyboard.print.screen".into()))
        }
        WM_LBUTTONDOWN => {
            // Client coordinates, signed 16-bit each.
            let x = f32::from((lparam & 0xffff) as u16 as i16) / state.scale;
            let y = f32::from(((lparam >> 16) & 0xffff) as u16 as i16) / state.scale;
            Some(
                if state.cancel.contains(gpui::point(gpui::px(x), gpui::px(y))) {
                    Captured::Cancel
                } else {
                    Captured::Key(super::mouse_number(0))
                },
            )
        }
        WM_RBUTTONDOWN => Some(Captured::Key(super::mouse_number(1))),
        WM_MBUTTONDOWN => Some(Captured::Key(super::mouse_number(2))),
        WM_XBUTTONDOWN => Some(Captured::Key(super::mouse_number(2 + (wparam >> 16)))),
        _ => None,
    };
    if let Some(binding) = binding {
        let sender = state.sender.borrow_mut().take();
        if let Some(sender) = sender {
            let _ = sender.send(binding);
        }
        if !matches!(message, WM_KILLFOCUS | WM_NCDESTROY) {
            return if message == WM_XBUTTONDOWN { 1 } else { 0 };
        }
    }
    // Prevent translated text and key-up menu handling while recording.
    if matches!(message, WM_CHAR | WM_SYSCHAR | WM_KEYUP | WM_SYSKEYUP) {
        return 0;
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Layouts with AltGr (Spanish, German…) send a left Control right before the right Alt.
/// GLFW skips that Control the same way: the next message is the Alt, with the same time.
fn precedes_alt_gr(hwnd: HWND, lparam: LPARAM) -> bool {
    if lparam & (1 << 24) != 0 {
        return false; // The right Control is always a real key.
    }
    // SAFETY: MSG is plain data, and the message is only looked at, never removed.
    unsafe {
        let mut next: MSG = std::mem::zeroed();
        PeekMessageW(&mut next, hwnd, WM_KEYDOWN, WM_SYSKEYDOWN, PM_NOREMOVE) != 0
            && matches!(next.message, WM_KEYDOWN | WM_SYSKEYDOWN)
            && next.wParam == usize::from(VK_MENU)
            && next.lParam & (1 << 24) != 0
            && next.time == GetMessageTime() as u32
    }
}

// Physical PC scan codes, matching GLFW's Windows mapping independently of the
// active keyboard layout. The extended bit distinguishes keypad/navigation and sides.
fn scan_key(scan: u16, extended: bool) -> Option<&'static str> {
    if extended {
        return Some(match scan {
            0x1c => "keypad.enter",
            0x1d => "right.control",
            0x35 => "keypad.divide",
            0x37 => "print.screen",
            0x38 => "right.alt",
            0x45 => "num.lock",
            0x47 => "home",
            0x48 => "up",
            0x49 => "page.up",
            0x4b => "left",
            0x4d => "right",
            0x4f => "end",
            0x50 => "down",
            0x51 => "page.down",
            0x52 => "insert",
            0x53 => "delete",
            0x5b => "left.win",
            0x5c => "right.win",
            0x5d => "menu",
            _ => return None,
        });
    }
    Some(match scan {
        0x01 => "escape",
        0x02 => "1",
        0x03 => "2",
        0x04 => "3",
        0x05 => "4",
        0x06 => "5",
        0x07 => "6",
        0x08 => "7",
        0x09 => "8",
        0x0a => "9",
        0x0b => "0",
        0x0c => "minus",
        0x0d => "equal",
        0x0e => "backspace",
        0x0f => "tab",
        0x10 => "q",
        0x11 => "w",
        0x12 => "e",
        0x13 => "r",
        0x14 => "t",
        0x15 => "y",
        0x16 => "u",
        0x17 => "i",
        0x18 => "o",
        0x19 => "p",
        0x1a => "left.bracket",
        0x1b => "right.bracket",
        0x1c => "enter",
        0x1d => "left.control",
        0x1e => "a",
        0x1f => "s",
        0x20 => "d",
        0x21 => "f",
        0x22 => "g",
        0x23 => "h",
        0x24 => "j",
        0x25 => "k",
        0x26 => "l",
        0x27 => "semicolon",
        0x28 => "apostrophe",
        0x29 => "grave.accent",
        0x2a => "left.shift",
        0x2b => "backslash",
        0x2c => "z",
        0x2d => "x",
        0x2e => "c",
        0x2f => "v",
        0x30 => "b",
        0x31 => "n",
        0x32 => "m",
        0x33 => "comma",
        0x34 => "period",
        0x35 => "slash",
        0x36 => "right.shift",
        0x37 => "keypad.multiply",
        0x38 => "left.alt",
        0x39 => "space",
        0x3a => "caps.lock",
        0x3b => "f1",
        0x3c => "f2",
        0x3d => "f3",
        0x3e => "f4",
        0x3f => "f5",
        0x40 => "f6",
        0x41 => "f7",
        0x42 => "f8",
        0x43 => "f9",
        0x44 => "f10",
        0x45 => "pause",
        0x46 => "scroll.lock",
        0x47 => "keypad.7",
        0x48 => "keypad.8",
        0x49 => "keypad.9",
        0x4a => "keypad.subtract",
        0x4b => "keypad.4",
        0x4c => "keypad.5",
        0x4d => "keypad.6",
        0x4e => "keypad.add",
        0x4f => "keypad.1",
        0x50 => "keypad.2",
        0x51 => "keypad.3",
        0x52 => "keypad.0",
        0x53 => "keypad.decimal",
        0x56 => "world.2",
        0x57 => "f11",
        0x58 => "f12",
        0x64 => "f13",
        0x65 => "f14",
        0x66 => "f15",
        0x67 => "f16",
        0x68 => "f17",
        0x69 => "f18",
        0x6a => "f19",
        0x6b => "f20",
        0x6c => "f21",
        0x6d => "f22",
        0x6e => "f23",
        0x76 => "f24",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_capture_consumes_once_cancels_on_blur_and_detaches() {
        use windows_sys::Win32::UI::Shell::GetWindowSubclass;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a hidden fixture window is created, messaged and destroyed on
        // this test thread. It never captures user input or touches GPUI windows.
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let area = CancelArea::default();
            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            let id = &*capture.state as *const State as usize;
            assert_eq!(
                SendMessageW(hwnd, WM_KEYDOWN, 0x11, (0x1d << 16) | (1 << 24)),
                0
            );
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Key("key.keyboard.right.control".into())
            );
            assert_eq!(SendMessageW(hwnd, WM_CHAR, 'a' as usize, 0), 0);
            drop(capture);
            let mut data = 0;
            assert_eq!(
                GetWindowSubclass(hwnd, Some(capture_message), id, &mut data),
                0
            );

            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            SendMessageW(hwnd, WM_KILLFOCUS, 0, 0);
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Cancel
            );
            drop(capture);

            // Escape unbinds; a click on the Cancel link (logical 10..60 x 10..30,
            // physical x2) cancels, and any other click binds the left button.
            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            SendMessageW(hwnd, WM_KEYDOWN, 0x1b, 1 << 16);
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Clear
            );
            drop(capture);
            area.set(Some(gpui::Bounds::new(
                gpui::point(gpui::px(10.), gpui::px(10.)),
                gpui::size(gpui::px(50.), gpui::px(20.)),
            )));
            let click = |x: isize, y: isize| (y << 16) | x;
            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            SendMessageW(hwnd, WM_LBUTTONDOWN, 0, click(40, 40));
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Cancel
            );
            drop(capture);
            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            SendMessageW(hwnd, WM_LBUTTONDOWN, 0, click(200, 40));
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Key("key.mouse.left".into())
            );
            drop(capture);

            // Print Screen has no key-down message.
            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            SendMessageW(hwnd, WM_KEYUP, 0x2c, (0x37 << 16) | (1 << 24));
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Key("key.keyboard.print.screen".into())
            );
            drop(capture);

            // AltGr arrives as left Control and right Alt with the same time. Two posts can
            // fall on different clock ticks, so try until they share one.
            let (control, alt) = (0x1d << 16, (0x38 << 16) | (1 << 24));
            let captured = (0..50)
                .map(|_| {
                    let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
                    PostMessageW(hwnd, WM_KEYDOWN, 0x11, control);
                    PostMessageW(hwnd, WM_KEYDOWN, 0x12, alt);
                    let mut message = std::mem::zeroed();
                    while PeekMessageW(&mut message, hwnd, 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&message);
                    }
                    drop(capture);
                    futures::executor::block_on(receiver).unwrap()
                })
                .find(|key| *key == Captured::Key("key.keyboard.right.alt".into()));
            assert!(captured.is_some());
            // A Control on its own is still a key.
            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            SendMessageW(hwnd, WM_KEYDOWN, 0x11, control);
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Key("key.keyboard.left.control".into())
            );
            drop(capture);

            let (capture, receiver) = Capture::for_hwnd(hwnd, area.clone(), 2.).unwrap();
            DestroyWindow(hwnd);
            assert_eq!(
                futures::executor::block_on(receiver).unwrap(),
                Captured::Cancel
            );
            assert!(!capture.state.alive.get());
            drop(capture);
        }
    }
    #[test]
    fn physical_keys_preserve_sides_layout_and_keypad() {
        assert_eq!(scan_key(0x11, false), Some("w"));
        assert_eq!(scan_key(0x36, false), Some("right.shift"));
        assert_eq!(scan_key(0x1d, false), Some("left.control"));
        assert_eq!(scan_key(0x1d, true), Some("right.control"));
        assert_eq!(scan_key(0x38, true), Some("right.alt"));
        assert_eq!(scan_key(0x1c, true), Some("keypad.enter"));
        assert_eq!(scan_key(0x48, false), Some("keypad.8"));
        assert_eq!(scan_key(0x48, true), Some("up"));
        assert_eq!(scan_key(0xff, true), None);
        for scan in 0..=255 {
            for extended in [false, true] {
                if let Some(key) = scan_key(scan, extended) {
                    assert!(
                        noxmera_core::minecraft_settings::valid_key(&format!("key.keyboard.{key}")),
                        "{key}"
                    );
                }
            }
        }
    }
}
