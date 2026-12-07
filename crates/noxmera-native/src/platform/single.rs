//! One launcher per data folder: opening it again shows the launcher that is
//! already running instead of starting a second one. That launcher may have no
//! window (it was closed while a game runs and stays alive to save the play
//! time); it then opens its window again. Isolated profiles (`NOXMERA_DATA_DIR`)
//! use another folder and stay independent.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    System::Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject},
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
    },
};

/// Title of the main launcher window (secondary windows have their own titles).
const MAIN_TITLE: &str = "Noxmera Launcher";
const ERROR_ALREADY_EXISTS: i32 = 183;
const WAIT_OBJECT_0: u32 = 0;

/// Held for the life of the launcher in charge of a data folder.
pub struct Guard {
    _mutex: OwnedHandle,
    show: OwnedHandle,
}
pub enum Startup {
    /// This process is the launcher for its data folder; keep the guard alive.
    First(Guard),
    /// The running launcher was asked to show its window; this process exits.
    Shown,
}

fn pid_file(root: &Path) -> PathBuf {
    root.join("launcher.pid")
}

/// Stable per-folder suffix: FNV-1a of the lowercase path (Windows ignores case).
fn folder_key(root: &Path) -> String {
    let path = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_string_lossy().to_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}
fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain(std::iter::once(0)).collect()
}
fn mutex_name(root: &Path) -> Vec<u16> {
    wide(&format!(
        "Local\\NoxmeraLauncher.Instance.{}",
        folder_key(root)
    ))
}
fn show_name(root: &Path) -> Vec<u16> {
    wide(&format!("Local\\NoxmeraLauncher.Show.{}", folder_key(root)))
}

/// The visible main window of process `pid`, if it has one.
fn main_window(pid: u32) -> Option<isize> {
    struct Search {
        pid: u32,
        found: Option<isize>,
    }
    unsafe extern "system" fn visit(window: *mut std::ffi::c_void, data: isize) -> i32 {
        // SAFETY: `data` is the `Search` passed below, alive for the whole enumeration.
        let search = unsafe { &mut *(data as *mut Search) };
        let mut owner = 0;
        // SAFETY: plain queries on a window handle supplied by EnumWindows.
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        if owner != search.pid || unsafe { IsWindowVisible(window) } == 0 {
            return 1;
        }
        let mut title = [0u16; 64];
        // SAFETY: the buffer length is passed and the result is bounded by it.
        let length = unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) };
        if String::from_utf16_lossy(&title[..length.max(0) as usize]) == MAIN_TITLE {
            search.found = Some(window as isize);
            return 0;
        }
        1
    }
    let mut search = Search { pid, found: None };
    // SAFETY: the callback only reads window data and writes into `search`.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as isize) };
    search.found
}

fn create_show_event(root: &Path) -> std::io::Result<OwnedHandle> {
    let name = show_name(root);
    // SAFETY: auto-reset, initially unsignaled, terminated name, default security.
    let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: CreateEventW returned a handle owned exclusively here.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Focus the window when it exists. Wake the running process when it needs to
/// open a window or consume a share link.
fn show_running(root: &Path, pid: u32, has_share_link: bool) -> std::io::Result<()> {
    if let Some(window) = main_window(pid) {
        let window = window as *mut std::ffi::c_void;
        // SAFETY: a live top-level window found above; the same requests the
        // taskbar makes. This process was just started by the user.
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
        if !has_share_link {
            return Ok(());
        }
    } else {
        // Let the running launcher put its new window in front of this one.
        // SAFETY: a plain permission grant for another process id.
        unsafe { AllowSetForegroundWindow(pid) };
    }
    let event = create_show_event(root)?;
    // SAFETY: a valid event handle owned above.
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

pub fn single_instance(root: &Path, has_share_link: bool) -> std::io::Result<Startup> {
    let name = mutex_name(root);
    // SAFETY: a terminated name; default security and no initial owner.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let already = std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS);
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: CreateMutexW returned a handle owned exclusively by this guard.
    let mutex = unsafe { OwnedHandle::from_raw_handle(handle) };
    let running_pid = std::fs::read_to_string(pid_file(root))
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .filter(|pid| *pid != std::process::id());
    if already && let Some(pid) = running_pid {
        show_running(root, pid, has_share_link)?;
        return Ok(Startup::Shown);
    }
    // Only the launcher in charge records its process; a stale file is harmless
    // because it is read only while that launcher's mutex exists.
    if let Err(error) = std::fs::write(pid_file(root), std::process::id().to_string()) {
        log::warn!("Could not record the launcher process: {error}");
    }
    Ok(Startup::First(Guard {
        _mutex: mutex,
        show: create_show_event(root)?,
    }))
}

impl Guard {
    /// One message each time another start asks this launcher to show itself.
    pub fn show_requests(&self) -> futures::channel::mpsc::UnboundedReceiver<()> {
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        // The guard lives until the process exits, so the raw handle stays valid.
        let event = self.show.as_raw_handle() as isize;
        std::thread::Builder::new()
            .name("noxmera-show-requests".into())
            .spawn(move || {
                loop {
                    // SAFETY: waits on the guard's event handle (see above).
                    let result =
                        unsafe { WaitForSingleObject(event as *mut std::ffi::c_void, INFINITE) };
                    if result != WAIT_OBJECT_0 || sender.unbounded_send(()).is_err() {
                        return;
                    }
                }
            })
            .ok();
        receiver
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn mutex_names_differ_per_folder_and_ignore_case() {
        let a = mutex_name(Path::new(r"C:\Noxmera\Data"));
        let b = mutex_name(Path::new(r"c:\noxmera\data"));
        let c = mutex_name(Path::new(r"C:\Noxmera\Other"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.last(), Some(&0));
        assert_ne!(mutex_name(Path::new("x")), show_name(Path::new("x")));
    }

    #[test]
    fn a_second_start_asks_the_running_launcher_to_show_its_window() {
        let root = tempfile::tempdir().unwrap();
        let Startup::First(guard) = single_instance(root.path(), false).unwrap() else {
            panic!("the first start is in charge");
        };
        assert_eq!(
            std::fs::read_to_string(root.path().join("launcher.pid")).unwrap(),
            std::process::id().to_string()
        );
        let mut requests = guard.show_requests();
        // Pretend another process is in charge: a start from this one must then
        // signal it (no window to focus in a test) and step aside.
        std::fs::write(root.path().join("launcher.pid"), "4294967294").unwrap();
        assert!(matches!(
            single_instance(root.path(), false).unwrap(),
            Startup::Shown
        ));
        futures::executor::block_on(async {
            assert_eq!(requests.next().await, Some(()));
        });
        drop(guard);
    }
}
