//! Process-local device snapshot. Call detect only after consent, off the UI thread.

#[derive(Default)]
pub(crate) struct Hardware {
    pub cpus: Vec<String>,
    pub cores: Option<u32>,
    pub gpus: Vec<String>,
    pub memory_bytes: Option<u64>,
}

impl Hardware {
    pub fn detect() -> Self {
        #[cfg(target_os = "windows")]
        {
            windows_impl::detect()
        }
        #[cfg(not(target_os = "windows"))]
        Self::default()
    }

    pub fn memory_gib(&self) -> Option<f64> {
        self.memory_bytes
            .map(|bytes| bytes as f64 / (1u64 << 30) as f64)
    }

    pub fn has_details(&self) -> bool {
        !self.cpus.is_empty() || !self.gpus.is_empty() || self.memory_bytes.is_some()
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::Hardware;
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
                .map(|row| u32::try_from(&property(row, w!("NumberOfCores"))?).ok())
                .sum::<Option<u32>>()
                .filter(|count| *count > 0);
            result.gpus = names(&rows(services, "SELECT Name FROM Win32_VideoController"));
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

    fn names(rows: &[IWbemClassObject]) -> Vec<String> {
        let mut names: Vec<_> = rows
            .iter()
            .filter_map(|row| BSTR::try_from(&property(row, w!("Name"))?).ok())
            .map(|name| {
                name.to_string()
                    .trim()
                    .chars()
                    .take(160)
                    .collect::<String>()
            })
            .filter(|name| !name.is_empty())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }
}
