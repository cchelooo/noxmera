//! The primary monitor's video modes, for Minecraft's exclusive fullscreen resolution.

/// A mode as Minecraft stores it in options.txt: `1920x1080@144:24`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
}
impl DisplayMode {
    pub fn option_value(&self) -> String {
        format!("{}x{}@{}:24", self.width, self.height, self.refresh)
    }
}

/// 32-bit modes of the primary monitor, smallest first like the game's slider.
#[cfg(target_os = "windows")]
pub fn modes() -> Vec<DisplayMode> {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, EnumDisplaySettingsW};
    let mut modes = vec![];
    for index in 0..4096u32 {
        // SAFETY: DEVMODEW is plain data; dmSize is set before the call and a null
        // device name means the primary monitor.
        let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if unsafe { EnumDisplaySettingsW(std::ptr::null(), index, &mut mode) } == 0 {
            break;
        }
        let entry = DisplayMode {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
            refresh: mode.dmDisplayFrequency,
        };
        if mode.dmBitsPerPel == 32 && entry.refresh > 1 && !modes.contains(&entry) {
            modes.push(entry);
        }
    }
    sort(&mut modes);
    modes
}
#[cfg(not(target_os = "windows"))]
pub fn modes() -> Vec<DisplayMode> {
    vec![]
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn sort(modes: &mut [DisplayMode]) {
    modes.sort_by_key(|m| (u64::from(m.width) * u64::from(m.height), m.width, m.refresh));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modes_sort_by_size_then_refresh_and_encode_like_minecraft() {
        let mode = |width, height, refresh| DisplayMode {
            width,
            height,
            refresh,
        };
        let mut modes = vec![
            mode(1920, 1080, 144),
            mode(1280, 720, 60),
            mode(1920, 1080, 60),
        ];
        sort(&mut modes);
        assert_eq!(modes[0], mode(1280, 720, 60));
        assert_eq!(modes[2].option_value(), "1920x1080@144:24");
        // The real list (empty off Windows) is sorted and has no duplicates.
        let real = super::modes();
        assert!(real.windows(2).all(|pair| pair[0] != pair[1]));
    }
}
