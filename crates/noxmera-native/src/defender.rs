//! Read-only check for Microsoft Defender real-time protection, used to explain
//! slow imports. Noxmera never changes security settings: it only opens the
//! Windows Security page where the user can add an exclusion themselves.

/// Windows Security → Virus & threat protection → Exclusions.
pub const EXCLUSIONS_URI: &str = "windowsdefender://exclusions";

/// Whether Defender is the active antivirus with real-time protection on.
/// Blocking (a WMI query, usually well under a second): call it off the UI thread.
/// Any failure (another antivirus, WMI unavailable) counts as "not active".
pub fn realtime_active() -> bool {
    #[cfg(all(target_os = "windows", not(test)))]
    {
        match windows_impl::query() {
            Ok(active) => active,
            Err(error) => {
                log::info!("Defender status unavailable: {error}");
                false
            }
        }
    }
    #[cfg(not(all(target_os = "windows", not(test))))]
    {
        false
    }
}

#[cfg(all(target_os = "windows", not(test)))]
mod windows_impl {
    use windows::{
        Win32::System::{
            Variant::VARIANT,
            Wmi::{
                IWbemClassObject, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
                WBEM_INFINITE,
            },
        },
        core::{BSTR, w},
    };
    pub(super) fn query() -> windows::core::Result<bool> {
        crate::windows_wmi::with_services(r"ROOT\Microsoft\Windows\Defender", |services| unsafe {
            let rows = services.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(
                    "SELECT AMRunningMode, RealTimeProtectionEnabled FROM MSFT_MpComputerStatus",
                ),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )?;
            let mut row: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0;
            rows.Next(WBEM_INFINITE, &mut row, &mut returned).ok()?;
            let Some(row) = row[0].take() else {
                return Ok(false);
            };
            let mut enabled = VARIANT::default();
            row.Get(w!("RealTimeProtectionEnabled"), 0, &mut enabled, None, None)?;
            let mut mode = VARIANT::default();
            row.Get(w!("AMRunningMode"), 0, &mut mode, None, None)?;
            // "Passive Mode"/"EDR Block Mode" mean another antivirus is in charge.
            let normal = BSTR::try_from(&mode).is_ok_and(|mode| mode == "Normal");
            Ok(normal && bool::try_from(&enabled).unwrap_or(false))
        })
    }
}
