//! Each HWND owns its icons; replace both before releasing the previous handles.
use crate::theme::{LogoMode, Theme};
use gpui::{App, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        WindowsAndMessaging::{
            CreateIconFromResourceEx, DestroyIcon, HICON, ICON_BIG, ICON_SMALL, IMAGE_ICON,
            LoadImageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW, WM_SETICON,
        },
    },
};

struct OwnedIcon(HICON);
impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: LoadImageW without LR_SHARED transfers a unique icon handle.
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

#[derive(Default)]
pub struct WindowIcon {
    key: Option<(LogoMode, u32, Option<crate::logo_art::Colors>)>,
    icons: Option<(OwnedIcon, OwnedIcon)>,
    shell_revision: Option<u64>,
}
impl WindowIcon {
    pub fn sync(&mut self, window: &Window, cx: &App) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as *mut std::ffi::c_void;
        if let Some(ready) = cx.try_global::<crate::shell_icons::Ready>()
            && self.shell_revision != Some(ready.revision)
            && let Some(path) = &ready.path
        {
            match crate::shell_icons::window_properties(hwnd, path) {
                Ok(()) => self.shell_revision = Some(ready.revision),
                Err(error) => log::warn!("Could not set taskbar icon: {error}"),
            }
        }
        let mode = cx
            .try_global::<Theme>()
            .map_or(LogoMode::Color, |theme| theme.logo);
        // SAFETY: the HWND is borrowed from a live window on its UI thread.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let colors = (mode == LogoMode::Monochrome).then(|| crate::logo::colors(cx));
        let key = (mode, dpi, colors);
        if self.key == Some(key) {
            return;
        }
        let artwork = if let Some(colors) = colors {
            let Some(art) = cx
                .try_global::<crate::logo::Artwork>()
                .and_then(|art| art.0.as_ref())
            else {
                return;
            };
            if art.colors != colors {
                return;
            }
            Some(art)
        } else {
            None
        };
        let resource = match mode {
            LogoMode::Color => 1,
            LogoMode::Monochrome => 2,
        };
        let load = |x, y| -> Option<OwnedIcon> {
            // SAFETY: metrics are for this live HWND; cap allocations at 256 px.
            let (width, height) = unsafe {
                (
                    GetSystemMetricsForDpi(x, dpi).clamp(1, 256),
                    GetSystemMetricsForDpi(y, dpi).clamp(1, 256),
                )
            };
            let icon = if let Some(art) = artwork {
                let mut png = art
                    .icons
                    .get(&(width as u32))
                    .unwrap_or(&art.icons[&256])
                    .to_vec();
                // SAFETY: owned PNG buffer, synchronous API copies the resource.
                unsafe {
                    CreateIconFromResourceEx(
                        png.as_mut_ptr(),
                        png.len() as u32,
                        1,
                        0x00030000,
                        width,
                        height,
                        0,
                    )
                }
            } else {
                unsafe {
                    LoadImageW(
                        GetModuleHandleW(std::ptr::null()),
                        resource as *const u16,
                        IMAGE_ICON,
                        width,
                        height,
                        0,
                    )
                }
            };
            if icon.is_null() {
                None
            } else {
                Some(OwnedIcon(icon))
            }
        };
        let Some(large) = load(SM_CXICON, SM_CYICON) else {
            log::warn!("Could not load the application icon");
            return;
        };
        let Some(small) = load(SM_CXSMICON, SM_CYSMICON) else {
            log::warn!("Could not load the small application icon");
            return;
        };
        // SAFETY: handles remain owned until replacement or the window's release.
        // WM_SETICON returns any old class/default icon; never destroy that handle.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, large.0 as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small.0 as isize);
        }
        self.icons = Some((large, small));
        self.key = Some(key);
    }
}
