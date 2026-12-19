//! Device snapshot for Optimize instance, read once per launcher run and saved in
//! `hardware.json` so the next run can show it at once. Call `read_once` off the UI
//! thread. Never log it, and never let it into an export the person did not allow:
//! the diagnostic report asks every time (`diagnostics::export`) and reads only `logs/`.

pub(crate) mod cpu;
pub(crate) mod gpu;

use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::Path,
    sync::{Arc, OnceLock},
};

static SNAPSHOT: OnceLock<Arc<Hardware>> = OnceLock::new();
const FILE: &str = "hardware.json";
const SCHEMA: u32 = 1;
const LIMIT: u64 = 64 * 1024;

#[derive(Deserialize)]
struct Saved {
    schema: u32,
    hardware: Hardware,
}

#[derive(Serialize)]
struct Saving<'a> {
    schema: u32,
    hardware: &'a Hardware,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Hardware {
    pub cpus: Vec<String>,
    /// Physical cores of one processor: two sockets do not make a thread faster.
    pub cores: Option<u32>,
    pub gpus: Vec<Adapter>,
    pub memory_bytes: Option<u64>,
}

/// One `Win32_VideoController` row.
#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Adapter {
    pub name: String,
    pub driver: Option<String>,
    /// Enumerated by software, USB or a VM bus: a virtual or remote display, never
    /// the one Minecraft draws with.
    pub display_only: bool,
    /// Windows' basic display driver (`display.inf`), in any language.
    pub basic_driver: bool,
    /// `AdapterRAM` is 32-bit: only amounts under 4 GiB mean anything.
    pub memory_bytes: Option<u64>,
}

#[cfg(test)]
impl From<&str> for Adapter {
    fn from(name: &str) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }
}

impl Hardware {
    pub fn detect() -> Self {
        #[cfg(target_os = "windows")]
        {
            windows_impl::detect()
        }
        #[cfg(target_os = "macos")]
        {
            mac_impl::detect()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        Self::default()
    }

    /// What an earlier read in this launcher run found.
    pub fn remembered() -> Option<Arc<Self>> {
        SNAPSHOT.get().cloned()
    }

    /// Blocking. Reads the device the first time only and saves it under `root`; an
    /// empty answer (WMI busy or unavailable) is not kept, so a later call tries again.
    pub fn read_once(root: &Path) -> Arc<Self> {
        if let Some(hardware) = Self::remembered() {
            return hardware;
        }
        let hardware = Arc::new(Self::detect());
        if !hardware.has_details() {
            return hardware;
        }
        if Self::load(root).as_ref() != Some(&*hardware)
            && let Err(error) = hardware.save(root)
        {
            // The error says where, never what was read.
            log::warn!("Could not save the device snapshot: {error}");
        }
        SNAPSHOT.get_or_init(|| hardware).clone()
    }

    /// What an earlier run saved, if it is readable and says something.
    pub fn load(root: &Path) -> Option<Self> {
        let path = root.join(FILE);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > LIMIT {
            return None;
        }
        let saved: Saved = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        (saved.schema == SCHEMA && saved.hardware.has_details()).then_some(saved.hardware)
    }

    pub(crate) fn save(&self, root: &Path) -> Result<(), String> {
        let path = root.join(FILE);
        if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_file()) {
            return Err("hardware.json is not a regular file".into());
        }
        let saved = Saving {
            schema: SCHEMA,
            hardware: self,
        };
        let bytes = serde_json::to_vec_pretty(&saved).map_err(|e| e.to_string())?;
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let mut temporary = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
        temporary.write_all(&bytes).map_err(|e| e.to_string())?;
        temporary.persist(&path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn memory_gib(&self) -> Option<f64> {
        self.memory_bytes
            .map(|bytes| bytes as f64 / (1u64 << 30) as f64)
    }

    pub fn gpu_names(&self) -> String {
        self.gpus
            .iter()
            .map(|gpu| gpu.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn has_details(&self) -> bool {
        !self.cpus.is_empty() || !self.gpus.is_empty() || self.memory_bytes.is_some()
    }
}

/// macOS: the processor, cores and memory from `sysctl`; the graphics from
/// `system_profiler` (only each adapter's model and memory are read from it).
#[cfg(target_os = "macos")]
mod mac_impl {
    use super::{Adapter, Hardware};

    pub(super) fn detect() -> Hardware {
        let cpus: Vec<String> = text(c"machdep.cpu.brand_string").into_iter().collect();
        let mut gpus = graphics();
        // Apple silicon draws with the chip itself, named like the processor.
        if gpus.is_empty()
            && let Some(chip) = cpus.first().filter(|name| name.starts_with("Apple"))
        {
            gpus.push(Adapter {
                name: chip.clone(),
                ..Default::default()
            });
        }
        Hardware {
            cpus,
            cores: number(c"hw.physicalcpu")
                .and_then(|cores| u32::try_from(cores).ok())
                .filter(|cores| *cores > 0),
            gpus,
            memory_bytes: number(c"hw.memsize").filter(|bytes| *bytes > 0),
        }
    }

    fn number(name: &std::ffi::CStr) -> Option<u64> {
        let mut value: u64 = 0;
        let mut length = std::mem::size_of::<u64>();
        // SAFETY: a NUL-terminated name and an output buffer of the size passed.
        let status = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut value).cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        // Some values are 32-bit; the buffer starts zeroed and is little-endian.
        (status == 0 && (length == 4 || length == 8)).then_some(value)
    }

    fn text(name: &std::ffi::CStr) -> Option<String> {
        let mut length = 0;
        // SAFETY: a null buffer asks only for the length.
        let status = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != 0 || length == 0 || length > 1024 {
            return None;
        }
        let mut buffer = vec![0u8; length];
        // SAFETY: the buffer is as long as the length passed.
        let status = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != 0 {
            return None;
        }
        buffer.truncate(length);
        let text = String::from_utf8_lossy(&buffer)
            .trim_end_matches('\0')
            .trim()
            .to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn graphics() -> Vec<Adapter> {
        let Ok(output) = std::process::Command::new("/usr/sbin/system_profiler")
            .args(["SPDisplaysDataType", "-json"])
            .output()
        else {
            return vec![];
        };
        if !output.status.success() {
            return vec![];
        }
        adapters(&output.stdout)
    }

    pub(super) fn adapters(json: &[u8]) -> Vec<Adapter> {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(json) else {
            return vec![];
        };
        value["SPDisplaysDataType"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let name = entry["sppci_model"].as_str()?.trim();
                // "1536 MB" or "8 GB" on Intel and AMD Macs; Apple silicon has none.
                let memory_bytes = ["spdisplays_vram", "spdisplays_vram_shared"]
                    .iter()
                    .find_map(|key| entry[*key].as_str())
                    .and_then(|text| {
                        let (amount, unit) = text.trim().split_once(' ')?;
                        let amount: u64 = amount.parse().ok()?;
                        match unit {
                            "MB" => Some(amount << 20),
                            "GB" => Some(amount << 30),
                            _ => None,
                        }
                    });
                (!name.is_empty()).then(|| Adapter {
                    name: name.to_owned(),
                    memory_bytes,
                    ..Default::default()
                })
            })
            .collect()
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{Adapter, Hardware};
    use windows::{
        Win32::System::{
            Variant::VARIANT,
            Wmi::{
                IWbemClassObject, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
                WBEM_FLAG_RETURN_IMMEDIATELY,
            },
        },
        core::{BSTR, PCWSTR, w},
    };

    pub(super) fn detect() -> Hardware {
        crate::windows_wmi::with_services(r"ROOT\CIMV2", |services| {
            let mut result = Hardware::default();
            let processors = rows(services, "SELECT Name, NumberOfCores FROM Win32_Processor");
            result.cpus = names(&processors);
            result.cores = processors
                .iter()
                .filter_map(|row| u32::try_from(&property(row, w!("NumberOfCores"))?).ok())
                .max()
                .filter(|count| *count > 0);
            result.gpus = adapters(&rows(
                services,
                "SELECT Name, DriverVersion, PNPDeviceID, InfFilename, AdapterRAM \
                 FROM Win32_VideoController",
            ));
            result.memory_bytes = rows(
                services,
                "SELECT TotalPhysicalMemory FROM Win32_ComputerSystem",
            )
            .first()
            .and_then(|row| property(row, w!("TotalPhysicalMemory")))
            .and_then(|value| BSTR::try_from(&value).ok())
            .and_then(|value| value.to_string().parse::<u64>().ok())
            .filter(|bytes| *bytes > 0);
            Ok(result)
        })
        .unwrap_or_default()
    }

    fn rows(services: &IWbemServices, query: &str) -> Vec<IWbemClassObject> {
        let mut result = Vec::new();
        // This connection and all returned interfaces stay in with_services' apartment.
        unsafe {
            let Ok(rows) = services.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            ) else {
                return result;
            };
            let mut batch: [Option<IWbemClassObject>; 16] = Default::default();
            let mut returned = 0;
            if rows.Next(2500, &mut batch, &mut returned).is_ok() {
                result.extend(batch.into_iter().flatten());
            }
        }
        result
    }

    fn property(row: &IWbemClassObject, key: PCWSTR) -> Option<VARIANT> {
        let mut value = VARIANT::default();
        unsafe { row.Get(key, 0, &mut value, None, None) }.ok()?;
        Some(value)
    }

    fn text(row: &IWbemClassObject, key: PCWSTR) -> Option<String> {
        let value = BSTR::try_from(&property(row, key)?).ok()?;
        let value: String = value.to_string().trim().chars().take(160).collect();
        (!value.is_empty()).then_some(value)
    }

    fn names(rows: &[IWbemClassObject]) -> Vec<String> {
        let mut names: Vec<_> = rows
            .iter()
            .filter_map(|row| text(row, w!("Name")))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn adapters(rows: &[IWbemClassObject]) -> Vec<Adapter> {
        let mut adapters: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let device = text(row, w!("PNPDeviceID"))
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                Some(Adapter {
                    name: text(row, w!("Name"))?,
                    driver: text(row, w!("DriverVersion")),
                    display_only: ["ROOT\\", "SWD\\", "USB\\", "VMBUS\\"]
                        .iter()
                        .any(|bus| device.starts_with(bus)),
                    basic_driver: text(row, w!("InfFilename"))
                        .is_some_and(|inf| inf.eq_ignore_ascii_case("display.inf")),
                    memory_bytes: property(row, w!("AdapterRAM"))
                        .and_then(|value| u32::try_from(&value).ok())
                        .filter(|bytes| *bytes > 0)
                        .map(u64::from),
                })
            })
            .collect();
        adapters.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        adapters.dedup_by(|a, b| a.name == b.name);
        adapters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_snapshot_round_trips_and_bad_files_are_ignored() {
        let root = tempfile::tempdir().unwrap();
        assert!(Hardware::load(root.path()).is_none());
        let hardware = Hardware {
            cpus: vec!["Intel(R) Core(TM) Ultra 7 155H".into()],
            cores: Some(16),
            gpus: vec![Adapter {
                name: "NVIDIA GeForce RTX 4070 Laptop GPU".into(),
                driver: Some("32.0.16.1047".into()),
                memory_bytes: Some(4 << 30),
                ..Default::default()
            }],
            memory_bytes: Some(16 << 30),
        };
        hardware.save(root.path()).unwrap();
        assert!(Hardware::load(root.path()) == Some(hardware));

        let path = root.path().join(FILE);
        fs::write(&path, "not json").unwrap();
        assert!(Hardware::load(root.path()).is_none());
        fs::write(&path, r#"{"schema":99,"hardware":{"cpus":["x"]}}"#).unwrap();
        assert!(Hardware::load(root.path()).is_none());
        fs::write(&path, r#"{"schema":1,"hardware":{}}"#).unwrap();
        assert!(Hardware::load(root.path()).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_graphics_keep_model_and_memory_only() {
        let json = br#"{"SPDisplaysDataType":[
            {"_name":"Apple M5","sppci_model":"Apple M5","sppci_cores":"8",
             "spdisplays_ndrvs":[{"_name":"Color LCD","_spdisplays_display-serial-number":"x"}]},
            {"sppci_model":"AMD Radeon Pro 5500M","spdisplays_vram":"8 GB"},
            {"sppci_model":"Intel UHD Graphics 630","spdisplays_vram_shared":"1536 MB"},
            {"_name":"no model"}]}"#;
        let adapters = mac_impl::adapters(json);
        let names: Vec<_> = adapters.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            ["Apple M5", "AMD Radeon Pro 5500M", "Intel UHD Graphics 630"]
        );
        assert_eq!(adapters[0].memory_bytes, None);
        assert_eq!(adapters[1].memory_bytes, Some(8 << 30));
        assert_eq!(adapters[2].memory_bytes, Some(1536 << 20));
        assert!(mac_impl::adapters(b"not json").is_empty());
    }

    #[test]
    #[ignore = "reads this computer (WMI on Windows, sysctl and system_profiler on macOS)"]
    fn live_reads_this_device_once_and_saves_it() {
        let root = tempfile::tempdir().unwrap();
        let read = Hardware::read_once(root.path());
        assert!(read.has_details());
        assert!(Hardware::load(root.path()).as_ref() == Some(&*read));
        assert!(Arc::ptr_eq(&read, &Hardware::read_once(root.path())));
    }
}
