//! Copies files (and one picture) to the system clipboard so other apps can
//! paste them: Explorer pastes the files, Discord/browsers the PNG and Paint the
//! bitmap. GPUI's Windows clipboard writes only text and the "PNG" format; file
//! lists (CF_HDROP) were silently dropped there.

/// A picture to offer besides the file: original PNG bytes and RGBA pixels.
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The clipboard file list: DROPFILES header, then each wide path ending in a
/// NUL, then a final NUL.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn drop_files(paths: &[std::path::PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    // pFiles (offset of the list), pt.x, pt.y, fNC, fWide.
    for value in [20u32, 0, 0, 0, 1] {
        bytes.extend(value.to_le_bytes());
    }
    for path in paths {
        for unit in path.as_os_str().to_string_lossy().encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend(0u16.to_le_bytes());
    }
    bytes.extend(0u16.to_le_bytes());
    bytes
}

/// CF_DIB: a 32-bit BITMAPINFOHEADER and bottom-up BGRA rows.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn dib(picture: &Picture) -> Vec<u8> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let mut bytes = Vec::with_capacity(40 + width * height * 4);
    bytes.extend(40u32.to_le_bytes());
    bytes.extend((picture.width as i32).to_le_bytes());
    bytes.extend((picture.height as i32).to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend(0u32.to_le_bytes()); // BI_RGB
    bytes.extend(((width * height * 4) as u32).to_le_bytes());
    for value in [0i32, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    for row in picture.rgba.chunks_exact(width * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            bytes.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    bytes
}

#[cfg(target_os = "windows")]
pub fn copy(paths: &[std::path::PathBuf], picture: Option<&Picture>) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    };
    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
    /// The clipboard owns the memory once `SetClipboardData` succeeds.
    unsafe fn put(format: u32, bytes: &[u8]) -> Result<(), String> {
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            if handle.is_null() {
                return Err("Not enough memory for the clipboard".into());
            }
            let target = GlobalLock(handle) as *mut u8;
            if target.is_null() {
                GlobalFree(handle);
                return Err("Could not prepare the clipboard".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                GlobalFree(handle);
                return Err("Could not write to the clipboard".into());
            }
            Ok(())
        }
    }
    // Another app may hold the clipboard for a moment.
    let mut opened = false;
    for _ in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    if !opened {
        return Err("The clipboard is busy; try again".into());
    }
    let result = (|| unsafe {
        if EmptyClipboard() == 0 {
            return Err("Could not clear the clipboard".to_owned());
        }
        if !paths.is_empty() {
            put(CF_HDROP, &drop_files(paths))?;
            // Pasting in Explorer copies (DROPEFFECT_COPY), never moves.
            let effect = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
            if effect != 0 {
                put(effect, &1u32.to_le_bytes())?;
            }
        }
        if let Some(picture) = picture {
            let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
            if png != 0 {
                put(png, &picture.png)?;
            }
            put(CF_DIB, &dib(picture))?;
        }
        Ok(())
    })();
    unsafe { CloseClipboard() };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_list_and_bitmap_have_the_windows_layout() {
        let bytes = drop_files(&[std::path::PathBuf::from("C:\\a.png")]);
        assert_eq!(&bytes[..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes(), "wide paths");
        let path: Vec<u16> = bytes[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(String::from_utf16(&path[..8]).unwrap(), "C:\\a.png");
        assert_eq!(&path[8..], &[0, 0], "path NUL and list NUL");

        // 2×2: top row red/green, bottom row blue/white.
        let picture = Picture {
            png: vec![],
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, //
                0, 0, 255, 255, 255, 255, 255, 255,
            ],
        };
        let bitmap = dib(&picture);
        assert_eq!(bitmap.len(), 40 + 16);
        assert_eq!(&bitmap[..4], &40u32.to_le_bytes());
        assert_eq!(&bitmap[8..12], &2i32.to_le_bytes(), "positive: bottom-up");
        // First stored row is the bottom one, in BGRA.
        assert_eq!(&bitmap[40..44], &[255, 0, 0, 255], "blue");
        assert_eq!(&bitmap[48..52], &[0, 0, 255, 255], "red");
    }
}

#[cfg(all(test, target_os = "windows"))]
mod live {
    #[test]
    #[ignore = "writes the real clipboard; NOXMERA_CLIPBOARD_PNG names a PNG"]
    fn copies_a_real_file_and_picture() {
        let path = std::path::PathBuf::from(std::env::var("NOXMERA_CLIPBOARD_PNG").unwrap());
        let png = std::fs::read(&path).unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        let picture = super::Picture {
            png,
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        };
        super::copy(&[path], Some(&picture)).unwrap();
    }
}

/// Files on the clipboard, copied in the launcher or in the file manager.
pub fn read_paths(cx: &gpui::App) -> Vec<std::path::PathBuf> {
    cx.read_from_clipboard()
        .into_iter()
        .flat_map(|item| item.into_entries())
        .filter_map(|entry| match entry {
            gpui::ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
            _ => None,
        })
        .flatten()
        .take(256)
        .collect()
}

/// Puts real files on the clipboard, to paste in another list or in Explorer.
pub fn write_paths(paths: Vec<std::path::PathBuf>, cx: &mut gpui::App) -> Result<(), String> {
    // GPUI's Windows clipboard drops file lists; Explorer needs CF_HDROP.
    #[cfg(all(target_os = "windows", not(test)))]
    {
        let _ = cx;
        copy(&paths, None)
    }
    #[cfg(any(not(target_os = "windows"), test))]
    {
        cx.write_to_clipboard(gpui::ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
                paths.into(),
            ))],
        });
        Ok(())
    }
}
