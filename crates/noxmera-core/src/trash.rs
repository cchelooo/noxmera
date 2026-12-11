//! Deleting from the launcher moves files and folders to the system Recycle
//! Bin (worlds, schematics, mods, packs, screenshots, skins, instances), so the
//! user can restore them the usual way. Tests remove them for real instead of
//! filling the developer's Recycle Bin.
use std::path::{Path, PathBuf};

pub fn move_to_trash(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    for path in paths {
        let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("No se permiten enlaces simbólicos".into());
        }
    }
    remove(paths)
}

pub fn move_one_to_trash(path: &Path) -> Result<(), String> {
    move_to_trash(&[path.to_owned()])
}

#[cfg(not(any(test, feature = "test-support")))]
fn remove(paths: &[PathBuf]) -> Result<(), String> {
    // ERROR_SHARING_VIOLATION, alone or as the HRESULT IFileOperation returns.
    const IN_USE: [i32; 2] = [32, 0x8007_0020_u32 as i32];
    trash::delete_all(paths).map_err(|error| match error {
        trash::Error::Os { code, .. } if IN_USE.contains(&code) => {
            "Minecraft está usando el archivo; ciérralo para cambiarlo".into()
        }
        other => format!("No se pudo mover a la papelera: {other}"),
    })
}

// Only the real Recycle Bin path uses the crate; keep Cargo's unused check quiet.
#[cfg(any(test, feature = "test-support"))]
use trash as _;

#[cfg(any(test, feature = "test-support"))]
fn remove(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}
