//! Where a window is on the screen, beyond what GPUI tells.
use gpui::{Bounds, Pixels, Window, WindowBounds, point, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::WindowsAndMessaging::{GetWindowPlacement, GetWindowRect, IsIconic, WINDOWPLACEMENT},
};

fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}
fn rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: the buffer is a RECT; a window that is gone only makes it fail.
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some(rect)
}

/// `Window::window_bounds`, which for a window snapped to an edge only says where it goes
/// back to, with the place it really has.
pub fn shown_bounds(window: &Window) -> WindowBounds {
    let told = window.window_bounds();
    let WindowBounds::Windowed(bounds) = told else {
        return told;
    };
    let snapped = hwnd(window).and_then(edges_moved);
    snapped.map_or(told, |by| {
        WindowBounds::Windowed(moved(bounds, by, window.scale_factor()))
    })
}
/// How far the edges of a snapped window (left, top, right, bottom) are from where it goes
/// back to, in pixels of the screen.
fn edges_moved(hwnd: HWND) -> Option<[i32; 4]> {
    let now = rect(hwnd)?;
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both structures carry their size; the HWND is of a live window of this thread.
    let read = unsafe {
        IsIconic(hwnd) == 0
            && GetWindowPlacement(hwnd, &mut placement) != 0
            && GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) != 0
    };
    let back = placement.rcNormalPosition;
    let size = |rect: &RECT| (rect.right - rect.left, rect.bottom - rect.top);
    if !read || size(&now) == size(&back) {
        return None;
    }
    // A placement is counted from the work area, not from the monitor.
    let x = monitor.rcWork.left - monitor.rcMonitor.left;
    let y = monitor.rcWork.top - monitor.rcMonitor.top;
    Some([
        now.left - x - back.left,
        now.top - y - back.top,
        now.right - x - back.right,
        now.bottom - y - back.bottom,
    ])
}
fn moved(bounds: Bounds<Pixels>, by: [i32; 4], scale: f32) -> Bounds<Pixels> {
    let [left, top, right, bottom] = by.map(|edge| px(edge as f32 / scale));
    Bounds::new(
        bounds.origin + point(left, top),
        size(
            bounds.size.width + right - left,
            bounds.size.height + bottom - top,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_snapped_to_the_left_half_is_there_and_not_where_it_goes_back_to() {
        let back = Bounds::new(point(px(200.), px(100.)), size(px(800.), px(600.)));
        // At 150 %, its left edge went 300 pixels to the left and its top 150 up.
        let now = moved(back, [-300, -150, -240, 480], 1.5);
        assert_eq!(now.origin, point(px(0.), px(0.)));
        assert_eq!(now.size, size(px(840.), px(1020.)));
        assert_eq!(moved(back, [0; 4], 1.25), back);
    }
}
