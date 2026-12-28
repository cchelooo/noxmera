//! Shell icons are separate from WM_SETICON. Two stable files and one worker;
//! only verified Noxmera shortcuts are updated, preserving their targets/arguments.
use crate::{
    logo, logo_art,
    theme::{LogoMode, Theme},
};
use gpui::{App, AppContext, Context, Entity, Global, Task};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::HWND,
        Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
            PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ, StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_RoamingAppData,
            IShellLinkW, KNOWN_FOLDER_FLAG,
            PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify, SHGetKnownFolderPath, SLGP_RAWPATH,
            ShellLink,
        },
    },
    core::{HSTRING, Interface},
};

#[derive(Default)]
pub struct Ready {
    pub path: Option<PathBuf>,
    pub revision: u64,
}
impl Global for Ready {}
struct Owner {
    _loader: Entity<Loader>,
}
impl Global for Owner {}
type Key = (LogoMode, Option<logo_art::Colors>);
struct Loader {
    root: PathBuf,
    shortcuts: bool,
    wanted: Option<Key>,
    published: Option<Key>,
    task: Option<Task<()>>,
}

pub fn init(root: PathBuf, cx: &mut App) {
    init_with_shortcuts(root, std::env::var_os("NOXMERA_DATA_DIR").is_none(), cx);
}
fn init_with_shortcuts(root: PathBuf, shortcuts: bool, cx: &mut App) {
    cx.set_global(Ready::default());
    let loader = cx.new(|cx| {
        cx.observe_global::<Theme>(|this: &mut Loader, cx| this.changed(cx))
            .detach();
        cx.observe_global::<logo::Artwork>(|this: &mut Loader, cx| this.changed(cx))
            .detach();
        Loader {
            root,
            shortcuts,
            wanted: None,
            published: None,
            task: None,
        }
    });
    loader.update(cx, |this, cx| this.changed(cx));
    cx.set_global(Owner { _loader: loader });
}
impl Loader {
    fn changed(&mut self, cx: &mut Context<Self>) {
        let mode = cx.global::<Theme>().logo;
        let key = (
            mode,
            (mode == LogoMode::Monochrome).then(|| logo::colors(cx)),
        );
        self.wanted = Some(key);
        if self.task.is_some() || self.published == Some(key) {
            return;
        }
        let artwork = cx.global::<logo::Artwork>().0.clone();
        if let Some(colors) = key.1
            && artwork.as_ref().is_none_or(|art| art.colors != colors)
        {
            return;
        }
        let root = self.root.clone();
        let shortcuts = self.shortcuts;
        let work = cx
            .background_executor()
            .spawn(async move { prepare(&root, mode, artwork, shortcuts) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.task = None;
                if this.wanted == Some(key) {
                    this.published = Some(key);
                    match result {
                        Ok(path) => {
                            let revision = cx.global::<Ready>().revision + 1;
                            cx.set_global(Ready {
                                path: Some(path),
                                revision,
                            });
                        }
                        Err(error) => log::warn!("Could not update Shell icons: {error}"),
                    }
                } else {
                    // The stale job may already have changed shortcuts. Even
                    // returning to the previous published mode needs a restore.
                    this.published = None;
                    this.changed(cx);
                }
            });
        }));
    }
}

struct Apartment(bool);
impl Apartment {
    fn new() -> Result<Self, String> {
        // SAFETY: thread-local COM initialization; tolerate an existing apartment.
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status.0 == 0x80010106_u32 as i32 {
            return Ok(Self(false));
        }
        status.ok().map_err(|e| e.to_string())?;
        Ok(Self(true))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
fn known(id: &windows::core::GUID) -> Result<PathBuf, String> {
    unsafe {
        let value =
            SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).map_err(|e| e.to_string())?;
        let path = value.to_string();
        CoTaskMemFree(Some(value.0.cast()));
        path.map(PathBuf::from).map_err(|e| e.to_string())
    }
}
fn candidates() -> Result<Vec<PathBuf>, String> {
    let mut paths = vec![
        known(&FOLDERID_Programs)?.join("Noxmera Launcher.lnk"),
        known(&FOLDERID_Desktop)?.join("Noxmera Launcher.lnk"),
    ];
    let pinned = known(&FOLDERID_RoamingAppData)?
        .join("Microsoft/Internet Explorer/Quick Launch/User Pinned/TaskBar");
    if let Ok(entries) = std::fs::read_dir(pinned) {
        paths.extend(
            entries
                .flatten()
                .take(128)
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                })
                .map(|entry| entry.path()),
        );
    }
    Ok(paths)
}
fn notify(path: &Path) {
    let path = HSTRING::from(path.as_os_str());
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(path.as_ptr().cast()),
            None,
        );
    }
}
fn atomic_icon(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink() || !m.is_file()) {
        return Err("Invalid icon file".into());
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() <= 2 * 1024 * 1024)
        && std::fs::read(path).ok().as_deref() == Some(bytes)
    {
        return Ok(false);
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing icon folder")?)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    notify(path);
    Ok(true)
}
fn ico(art: &logo_art::Artwork) -> Vec<u8> {
    let mut output = vec![0, 0, 1, 0, logo_art::SIZES.len() as u8, 0];
    let mut offset = 6 + 16 * logo_art::SIZES.len() as u32;
    for edge in logo_art::SIZES {
        let frame = &art.icons[&edge];
        output.extend_from_slice(&[edge as u8, edge as u8, 0, 0]);
        output.extend_from_slice(&1_u16.to_le_bytes());
        output.extend_from_slice(&32_u16.to_le_bytes());
        output.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        output.extend_from_slice(&offset.to_le_bytes());
        offset += frame.len() as u32;
    }
    for edge in logo_art::SIZES {
        output.extend_from_slice(&art.icons[&edge]);
    }
    output
}
fn prepare(
    root: &Path,
    mode: LogoMode,
    artwork: Option<Arc<logo_art::Artwork>>,
    shortcuts: bool,
) -> Result<PathBuf, String> {
    let _apartment = Apartment::new()?;
    let folder = root.join("appearance/windows-icons");
    for directory in [root.join("appearance"), folder.clone()] {
        match std::fs::symlink_metadata(&directory) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err("Invalid icon folder".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&directory).map_err(|e| e.to_string())?
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    if std::fs::symlink_metadata(&folder)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("Invalid icon folder".into());
    }
    let path = folder.join(if mode == LogoMode::Color {
        "color.ico"
    } else {
        "monochrome.ico"
    });
    let bytes = if mode == LogoMode::Color {
        include_bytes!("../../../assets/app/icon.ico").to_vec()
    } else {
        ico(artwork.as_deref().ok_or("Missing theme artwork")?)
    };
    let image_changed = atomic_icon(&path, &bytes)?;
    // Overrides belong to portable users and GUI fixtures, not the installed app.
    let mut updated = 0;
    if shortcuts {
        let mut targets = vec![std::env::current_exe().map_err(|e| e.to_string())?];
        targets.push(known(&FOLDERID_LocalAppData)?.join("Programs/Noxmera/Noxmera.exe"));
        for shortcut in candidates()? {
            match update_shortcut(&shortcut, &targets, &path) {
                Ok(true) => updated += 1,
                Ok(false) => {}
                Err(error) => log::warn!("Could not update Noxmera shortcut: {error}"),
            }
        }
    }
    if shortcuts && (image_changed || updated > 0) {
        // UPDATEITEM alone leaves Windows 11's taskbar group image cached.
        // Notify only after actual icon/link changes, on this background worker.
        unsafe {
            SHChangeNotify(
                windows::Win32::UI::Shell::SHCNE_ASSOCCHANGED,
                windows::Win32::UI::Shell::SHCNF_IDLIST | windows::Win32::UI::Shell::SHCNF_FLUSH,
                None,
                None,
            );
        }
    }
    log::info!("Windows Shell icon: {mode:?}; {updated} shortcuts updated");
    Ok(path)
}
fn wide_string(buffer: &[u16]) -> String {
    String::from_utf16_lossy(&buffer[..buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len())])
}
fn same_target(path: &Path, targets: &[PathBuf]) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    targets
        .iter()
        .any(|target| target.canonicalize().is_ok_and(|target| target == path))
}
fn update_shortcut(path: &Path, targets: &[PathBuf], icon: &Path) -> Result<bool, String> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(false);
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 65536 {
        return Ok(false);
    }
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let persist: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        persist
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .map_err(|e| e.to_string())?;
        let properties: IPropertyStore = link.cast().map_err(|e| e.to_string())?;
        let id = properties
            .GetValue(&PKEY_AppUserModel_ID)
            .map_err(|e| e.to_string())?;
        if id.to_string() != crate::application_lifecycle::APP_ID {
            return Ok(false);
        }
        let mut target = vec![0_u16; 32768];
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(|e| e.to_string())?;
        if !same_target(Path::new(&wide_string(&target)), targets) {
            return Ok(false);
        }
        let mut previous = vec![0_u16; 32768];
        let mut index = 0;
        link.GetIconLocation(&mut previous, &mut index)
            .map_err(|e| e.to_string())?;
        if Path::new(&wide_string(&previous)) == icon && index == 0 {
            notify(path);
            return Ok(false);
        }
        link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)
            .map_err(|e| e.to_string())?;
        let temporary =
            tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing shortcut folder")?)
                .map_err(|e| e.to_string())?;
        persist
            .Save(&HSTRING::from(temporary.path().as_os_str()), true)
            .map_err(|e| e.to_string())?;
        temporary.persist(path).map_err(|e| e.to_string())?;
        notify(path);
    }
    Ok(true)
}
pub fn window_properties(hwnd: *mut std::ffi::c_void, icon: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    unsafe {
        if windows_sys::Win32::UI::Shell::SetWindowSubclass(
            hwnd,
            Some(cleanup_properties),
            0x4e6f786d,
            0,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let properties: IPropertyStore =
            SHGetPropertyStoreForWindow(HWND(hwnd)).map_err(|e| e.to_string())?;
        // Publish relaunch metadata before restoring the same stable identity.
        properties
            .SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::default())
            .map_err(|e| e.to_string())?;
        for (key, value) in [
            (
                PKEY_AppUserModel_RelaunchCommand,
                format!("\"{}\"", exe.to_string_lossy()),
            ),
            (
                PKEY_AppUserModel_RelaunchDisplayNameResource,
                "Noxmera Launcher".into(),
            ),
            (
                PKEY_AppUserModel_RelaunchIconResource,
                format!("{},0", icon.to_string_lossy()),
            ),
            (
                PKEY_AppUserModel_ID,
                crate::application_lifecycle::APP_ID.into(),
            ),
        ] {
            properties
                .SetValue(&key, &string_property(&value).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn string_property(value: &str) -> windows::core::Result<PROPVARIANT> {
    // Shell properties require VT_LPWSTR rather than the BSTR conversion.
    unsafe {
        let copy = windows::Win32::UI::Shell::SHStrDupW(&HSTRING::from(value))?;
        let mut property = PROPVARIANT::default();
        let raw = &mut *property.Anonymous.Anonymous;
        raw.vt = windows::Win32::System::Variant::VT_LPWSTR;
        raw.Anonymous.pwszVal = copy;
        Ok(property)
    }
}

unsafe extern "system" fn cleanup_properties(
    hwnd: *mut std::ffi::c_void,
    message: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    _data: usize,
) -> isize {
    if message == windows_sys::Win32::UI::WindowsAndMessaging::WM_NCDESTROY {
        // Window properties own copies. Clear them before native destruction,
        // without replacing GPUI's existing should-close/download guards.
        let _ = std::panic::catch_unwind(|| unsafe {
            if let Ok(properties) = SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd)) {
                for key in [
                    PKEY_AppUserModel_ID,
                    PKEY_AppUserModel_RelaunchCommand,
                    PKEY_AppUserModel_RelaunchDisplayNameResource,
                    PKEY_AppUserModel_RelaunchIconResource,
                ] {
                    let _ = properties.SetValue(&key, &PROPVARIANT::default());
                }
            }
        });
        unsafe {
            windows_sys::Win32::UI::Shell::RemoveWindowSubclass(
                hwnd,
                Some(cleanup_properties),
                0x4e6f786d,
            );
        }
    }
    unsafe { windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, message, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn returning_to_color_restores_shell_after_an_inflight_monochrome_job(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(Theme::default_at(root.path()));
            logo::init(cx);
            init_with_shortcuts(root.path().to_owned(), false, cx);
        });
        // The artwork must exist already for the monochrome job to start at once.
        cx.update(logo::preview);
        cx.run_until_parked();
        let before = cx.read(|cx| cx.global::<Ready>().revision);
        assert!(before > 0);
        cx.update(|cx| {
            cx.global_mut::<Theme>().logo = LogoMode::Monochrome;
        });
        cx.update(|cx| {
            cx.global_mut::<Theme>().logo = LogoMode::Color;
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let ready = cx.global::<Ready>();
            assert!(ready.revision > before);
            assert_eq!(
                ready.path.as_ref().unwrap().file_name().unwrap(),
                "color.ico"
            );
            assert_eq!(
                std::fs::read(ready.path.as_ref().unwrap()).unwrap(),
                include_bytes!("../../../assets/app/icon.ico")
            );
        });
        assert_eq!(
            std::fs::read_dir(root.path().join("appearance/windows-icons"))
                .unwrap()
                .count(),
            2
        );
    }
    #[test]
    fn verified_shortcuts_switch_both_ways_without_changing_target_or_arguments() {
        let _apartment = Apartment::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("Noxmera.exe");
        let other = root.path().join("Other.exe");
        std::fs::write(&target, b"fixture").unwrap();
        std::fs::write(&other, b"fixture").unwrap();
        let color = root.path().join("color.ico");
        let mono = root.path().join("monochrome.ico");
        std::fs::write(&color, include_bytes!("../../../assets/app/icon.ico")).unwrap();
        std::fs::write(
            &mono,
            include_bytes!("../../../assets/app/icon-monochrome.ico"),
        )
        .unwrap();
        for (name, exe, identity, accepted) in [
            (
                "Noxmera.lnk",
                &target,
                crate::application_lifecycle::APP_ID,
                true,
            ),
            ("OtherIdentity.lnk", &target, "com.example.other", false),
            (
                "OtherTarget.lnk",
                &other,
                crate::application_lifecycle::APP_ID,
                false,
            ),
        ] {
            let path = root.path().join(name);
            unsafe {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                link.SetPath(&HSTRING::from(exe.as_os_str())).unwrap();
                link.SetArguments(&HSTRING::from("--fixture preserved"))
                    .unwrap();
                let properties: IPropertyStore = link.cast().unwrap();
                properties
                    .SetValue(&PKEY_AppUserModel_ID, &string_property(identity).unwrap())
                    .unwrap();
                let persist: IPersistFile = link.cast().unwrap();
                persist
                    .Save(&HSTRING::from(path.as_os_str()), true)
                    .unwrap();
            }
            let original = std::fs::read(&path).unwrap();
            for icon in [&mono, &color] {
                assert_eq!(
                    update_shortcut(&path, std::slice::from_ref(&target), icon).unwrap(),
                    accepted
                );
                if !accepted {
                    assert_eq!(std::fs::read(&path).unwrap(), original);
                    continue;
                }
                unsafe {
                    let link: IShellLinkW =
                        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                    let persist: IPersistFile = link.cast().unwrap();
                    persist
                        .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
                        .unwrap();
                    let mut buffer = vec![0; 32768];
                    let mut index = -1;
                    link.GetIconLocation(&mut buffer, &mut index).unwrap();
                    assert_eq!(Path::new(&wide_string(&buffer)), icon);
                    assert_eq!(index, 0);
                    link.GetArguments(&mut buffer).unwrap();
                    assert_eq!(wide_string(&buffer), "--fixture preserved");
                    link.GetPath(&mut buffer, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                        .unwrap();
                    assert!(same_target(
                        Path::new(&wide_string(&buffer)),
                        std::slice::from_ref(&target)
                    ));
                }
            }
        }
    }
}
