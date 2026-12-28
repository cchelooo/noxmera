//! Encryption of the saved sessions on disk. Windows encrypts them for the signed-in Windows
//! user (DPAPI), so a copy of the file is useless in another account, another computer or a
//! backup. It does not stop a program already running as that user, which can ask Windows to
//! decrypt it too. macOS and Linux rely on the file's permissions (0600).
use serde::{Deserialize, Serialize};

/// Without a `schema` on purpose: launchers up to 1.3.2 read such a file as signed out and let
/// the user sign in again, while a schema they don't know would lock them out.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Protected {
    windows_protected: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) enum Stored {
    Plain,
    Opened(Vec<u8>),
    /// Encrypted by another Windows user or computer, or damaged.
    Unreadable,
}

pub(super) fn open(file: &serde_json::Value) -> Stored {
    let Ok(protected) = Protected::deserialize(file) else {
        return Stored::Plain;
    };
    #[cfg(windows)]
    {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(protected.windows_protected)
            .ok()
            .and_then(|bytes| windows::unprotect(&bytes))
            .map_or(Stored::Unreadable, Stored::Opened)
    }
    #[cfg(not(windows))]
    {
        let _ = protected;
        Stored::Unreadable
    }
}

/// The bytes to write for these accounts.
pub(super) fn seal(plain: Vec<u8>) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        use base64::Engine;
        let protected =
            windows::protect(&plain).ok_or("Windows no pudo cifrar las cuentas guardadas")?;
        serde_json::to_vec(&Protected {
            windows_protected: base64::engine::general_purpose::STANDARD.encode(protected),
        })
        .map_err(|_| "No se pudieron serializar las cuentas".into())
    }
    #[cfg(not(windows))]
    {
        Ok(plain)
    }
}

#[cfg(windows)]
mod windows {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    fn blob(bytes: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
        Some(CRYPT_INTEGER_BLOB {
            cbData: bytes.len().try_into().ok()?,
            pbData: bytes.as_ptr().cast_mut(),
        })
    }

    /// Copies what Windows allocated and frees it.
    fn take(succeeded: i32, output: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
        if succeeded == 0 || output.pbData.is_null() {
            return None;
        }
        // SAFETY: on success Windows returns a buffer of `cbData` bytes that the caller owns and
        // frees with LocalFree. It is not used after that.
        unsafe {
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            Some(bytes)
        }
    }

    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        let input = blob(plain)?;
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `input` points to `plain`, which outlives the call and is only read; the
        // optional pointers may be null.
        let succeeded = unsafe {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        take(succeeded, output)
    }

    pub fn unprotect(protected: &[u8]) -> Option<Vec<u8>> {
        let input = blob(protected)?;
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as in `protect`.
        let succeeded = unsafe {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        take(succeeded, output)
    }
}
