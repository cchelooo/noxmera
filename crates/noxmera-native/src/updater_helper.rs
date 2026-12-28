//! A small mode of our own executable waits for normal launcher exit, then opens Setup.
#[cfg(target_os = "windows")]
use noxmera_core::updater;
use noxmera_core::updater::PreparedUpdate;
#[cfg(target_os = "windows")]
use serde::{Deserialize, Serialize};
#[cfg(target_os = "windows")]
use std::path::Path;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(target_os = "windows", derive(Serialize, Deserialize))]
#[cfg_attr(target_os = "windows", serde(rename_all = "snake_case"))]
pub enum InstallMode {
    #[default]
    OnExit,
    Restart,
}

#[cfg(target_os = "windows")]
#[derive(Serialize, Deserialize)]
struct Handoff {
    parent_pid: u32,
    parent_exe: PathBuf,
    parent_birth: u64,
    #[serde(default)]
    mode: InstallMode,
    /// The helper opens its own error window and does not read the launcher's settings.
    #[serde(default)]
    english: bool,
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use std::{
        os::windows::{
            ffi::OsStringExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
    };

    fn parent(pid: u32) -> Result<(OwnedHandle, u64, PathBuf), String> {
        // SAFETY: no inherited handles; the resulting process handle is exclusively owned.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | 0x00100000, 0, pid) };
        if handle.is_null() {
            return Err("No se pudo identificar el launcher que va a actualizarse".into());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut birth: FILETIME = unsafe { std::mem::zeroed() };
        let mut exit = birth;
        let mut kernel = birth;
        let mut user = birth;
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        // SAFETY: all output pointers refer to initialized, correctly sized storage.
        if unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut birth,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } == 0
            || unsafe {
                QueryFullProcessImageNameW(
                    handle.as_raw_handle(),
                    0,
                    path.as_mut_ptr(),
                    &mut length,
                )
            } == 0
        {
            return Err("No se pudo comprobar el proceso del launcher".into());
        }
        Ok((
            handle,
            (u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime),
            PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize])),
        ))
    }

    pub fn prepare(
        prepared: PreparedUpdate,
        mode: InstallMode,
        english: bool,
    ) -> Result<PathBuf, String> {
        updater::verify_prepared(prepared.directory(), updater::CURRENT_VERSION)?;
        let (_, birth, executable) = parent(std::process::id())?;
        let record = Handoff {
            parent_pid: std::process::id(),
            parent_exe: executable.clone(),
            parent_birth: birth,
            mode,
            english,
        };
        let directory = prepared.directory();
        let helper = directory.join("update-helper.exe");
        std::fs::copy(&executable, &helper)
            .map_err(|_| "No se pudo preparar el asistente de actualización")?;
        std::fs::write(
            directory.join("handoff.json"),
            serde_json::to_vec(&record).map_err(|_| "No se pudo preparar la instalación")?,
        )
        .map_err(|_| "No se pudo preparar la instalación")?;
        let mut child = std::process::Command::new(&helper)
            .arg("--apply-update")
            .arg(directory)
            .spawn()
            .map_err(|_| "No se pudo iniciar el asistente de actualización")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if directory.join("ready").is_file() {
                return Ok(prepared.keep());
            }
            if child
                .try_wait()
                .map_err(|_| "No se pudo comprobar el asistente")?
                .is_some()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err("El asistente de actualización no pudo prepararse".into())
    }

    fn read_handoff(directory: &Path) -> Result<Handoff, String> {
        let metadata = std::fs::symlink_metadata(directory)
            .map_err(|_| "No se encuentra la actualización preparada")?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("Carpeta de actualización no válida".into());
        }
        let record_path = directory.join("handoff.json");
        let meta = std::fs::symlink_metadata(&record_path)
            .map_err(|_| "Falta la solicitud de instalación")?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 8192 {
            return Err("Solicitud de instalación no válida".into());
        }
        use std::io::Read;
        let mut bytes = vec![];
        std::fs::File::open(record_path)
            .and_then(|file| file.take(8193).read_to_end(&mut bytes))
            .map_err(|_| "No se pudo leer la solicitud")?;
        if bytes.len() > 8192 {
            return Err("Solicitud de instalación no válida".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Solicitud de instalación no válida".into())
    }

    /// Whether the launcher that asked for the update was in English.
    pub fn english(directory: &Path) -> bool {
        read_handoff(directory).is_ok_and(|record| record.english)
    }

    pub fn run(directory: &Path) -> Result<(), String> {
        let record = read_handoff(directory)?;
        let (process, birth, executable) = parent(record.parent_pid)?;
        let actual = std::fs::canonicalize(&executable)
            .map_err(|_| "No se pudo comprobar el ejecutable de origen")?;
        let expected = std::fs::canonicalize(&record.parent_exe)
            .map_err(|_| "No se pudo comprobar el ejecutable de origen")?;
        if birth != record.parent_birth || actual != expected {
            return Err("El proceso de origen de la actualización cambió".into());
        }
        updater::verify_prepared(directory, updater::CURRENT_VERSION)?;
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join("ready"))
            .and_then(|mut file| file.write_all(b"ready"))
            .map_err(|_| "No se pudo preparar la instalación")?;
        let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
        loop {
            if directory.join("cancel").exists() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("La actualización preparada caducó. Descárgala de nuevo".into());
            }
            // SAFETY: an owned, live process handle; this does not terminate it.
            match unsafe { WaitForSingleObject(process.as_raw_handle(), 1000) } {
                0 => break,
                258 => {}
                _ => return Err("No se pudo esperar al cierre del launcher".into()),
            }
        }
        if directory.join("cancel").exists() {
            return Ok(());
        }
        // Verify again after waiting, before executing any downloaded bytes.
        updater::verify_prepared(directory, updater::CURRENT_VERSION)?;
        let status = std::process::Command::new(directory.join("installer.exe"))
            .args(installer_arguments(record.mode))
            .status()
            .map_err(|_| "No se pudo abrir el instalador de actualización")?;
        if !status.success() && status.code() != Some(2) {
            return Err(
                "La instalación se canceló o no pudo terminar. Puedes intentarlo de nuevo".into(),
            );
        }
        Ok(())
    }

    fn installer_arguments(mode: InstallMode) -> [&'static str; 7] {
        [
            "/SILENT",
            "/SP-",
            "/NORESTART",
            "/NOCLOSEAPPLICATIONS",
            "/NORESTARTAPPLICATIONS",
            "/RESTARTEXITCODE=3010",
            match mode {
                InstallMode::OnExit => "/NOXMERAUPDATE=exit",
                InstallMode::Restart => "/NOXMERAUPDATE=restart",
            },
        ]
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn helper_checks_the_parent_and_rejects_unsigned_or_stale_requests() {
            let root = tempfile::tempdir().unwrap();
            let (handle, birth, executable) = parent(std::process::id()).unwrap();
            assert_eq!(
                unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) },
                258
            );
            for creation in [birth + 1, birth] {
                let record = Handoff {
                    parent_pid: std::process::id(),
                    parent_exe: executable.clone(),
                    parent_birth: creation,
                    mode: InstallMode::OnExit,
                    english: true,
                };
                std::fs::write(
                    root.path().join("handoff.json"),
                    serde_json::to_vec(&record).unwrap(),
                )
                .unwrap();
                assert!(english(root.path()));
                assert!(run(root.path()).is_err());
                assert!(!root.path().join("ready").exists());
                assert!(!root.path().join("installer.exe").exists());
            }
        }
        #[test]
        fn install_modes_are_local_fixed_arguments_and_old_handoffs_do_not_restart() {
            let record: Handoff =
                serde_json::from_str(r#"{"parent_pid":1,"parent_exe":"old.exe","parent_birth":2}"#)
                    .unwrap();
            assert_eq!(record.mode, InstallMode::OnExit);
            assert!(!record.english);
            for mode in [InstallMode::OnExit, InstallMode::Restart] {
                let args = installer_arguments(mode);
                assert!(args.contains(&"/NOCLOSEAPPLICATIONS"));
                assert!(args.contains(&"/NORESTART"));
                assert_eq!(
                    args.last(),
                    Some(&if mode == InstallMode::Restart {
                        "/NOXMERAUPDATE=restart"
                    } else {
                        "/NOXMERAUPDATE=exit"
                    })
                );
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use windows::prepare;
#[cfg(not(target_os = "windows"))]
pub fn prepare(_: PreparedUpdate, _: InstallMode, _: bool) -> Result<PathBuf, String> {
    Err("Las actualizaciones integradas requieren Windows".into())
}

pub fn dispatch() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--apply-update")) {
        return None;
    }
    let directory = args.next().map(PathBuf::from);
    let result = match directory.as_deref() {
        #[cfg(target_os = "windows")]
        Some(path) if args.next().is_none() => windows::run(path),
        _ => Err("Solicitud de actualización no válida".to_owned()),
    };
    if let Some(path) = &directory
        && let Ok(metadata) = std::fs::symlink_metadata(path)
        && metadata.is_dir()
        && !metadata.file_type().is_symlink()
    {
        use std::io::Write;
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path.join("result.txt"))
            .and_then(|mut file| {
                file.write_all(
                    match &result {
                        Ok(()) => "Instalación completada o cancelada",
                        Err(error) => error,
                    }
                    .as_bytes(),
                )
            });
    }
    if let Err(error) = result {
        eprintln!("{error}");
        #[cfg(target_os = "windows")]
        {
            let english = directory.as_deref().is_some_and(windows::english);
            let error = crate::i18n::message_for(english, &error);
            let text: Vec<u16> = error.encode_utf16().chain(Some(0)).collect();
            let title = if english {
                windows_sys::w!("Noxmera - Update")
            } else {
                windows_sys::w!("Noxmera - Actualización")
            };
            // SAFETY: both strings are NUL-terminated and outlive the call.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                    std::ptr::null_mut(),
                    text.as_ptr(),
                    title,
                    0x10,
                );
            }
        }
        Some(1)
    } else {
        Some(0)
    }
}
