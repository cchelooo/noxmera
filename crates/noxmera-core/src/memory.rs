//! Minecraft's memory: its heap settings, and whether what is free is enough to open it.
//! Nothing here is about the launcher's own memory.
use crate::{InstanceStore, storage::safe_relative};
use serde::{Deserialize, Serialize};

/// Memory moves in steps of this many MiB in the interface.
pub const STEP: u32 = 512;
/// MiB a modpack's author recommends (CurseForge `recommendedRam`), kept in the instance.
pub const RECOMMENDED_KEY: &str = "noxmeraRecommendedRam";
/// The recommendation the user already answered for an instance, so it is asked once.
pub const ADVICE_KEY: &str = "noxmeraMemoryAdvice";

/// Default maximum memory for a computer with `total_mib` of RAM: half of it to the
/// nearest GiB, between 1 and 7 GiB (16 GB gives 7 GiB, 8 GB gives 4 GiB).
pub fn default_maximum(total_mib: u64) -> u32 {
    ((total_mib / 2 + 512) / 1024 * 1024).clamp(1024, 7168) as u32
}

/// What a pack with `mods` enabled mods usually needs, from what packs of that size
/// recommend (an optimization pack of ~70 mods runs on 3–4 GiB, ~150–200 mod packs ask
/// for 6, Better MC-sized ones for 8 and All the Mods-sized ones for 10). `None` for
/// small instances, where the default is enough.
pub fn recommended_for_mods(mods: usize) -> Option<u32> {
    Some(match mods {
        0..40 => return None,
        40..100 => 4096,
        100..180 => 6144,
        180..280 => 8192,
        _ => 10240,
    })
}

/// The most a recommendation asks of a computer: its RAM minus 2 GiB for the system.
pub fn recommendation_cap(total_mib: u64) -> u32 {
    (total_mib.saturating_sub(2048) / u64::from(STEP) * u64::from(STEP)).max(2048) as u32
}
/// This computer's memory right now, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Computer {
    pub total: u64,
    /// RAM that can be used at once, without taking it from other programs.
    pub free: u64,
    /// What Windows can still promise, page file included. Java closes when it runs out.
    pub promised: u64,
}
#[cfg(windows)]
pub fn computer() -> Option<Computer> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: MEMORYSTATUSEX is plain data; dwLength is set before the call.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let mib = 1024 * 1024;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(Computer {
        total: status.ullTotalPhys / mib,
        free: status.ullAvailPhys / mib,
        promised: status.ullAvailPageFile / mib,
    })
}
/// Only Windows for now: without a reading nothing is asked.
#[cfg(not(windows))]
pub fn computer() -> Option<Computer> {
    None
}

/// What a game has used, in MiB: now and at its highest. Windows keeps the highest until
/// the process is let go, so asking once at the end is enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Used {
    pub now: u64,
    /// RAM held at its highest.
    pub peak: u64,
    /// Memory asked for at its highest, in RAM or not.
    pub promised: u64,
}
#[cfg(windows)]
pub fn used(process: &std::process::Child) -> Option<Used> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the child owns an open handle and the buffer has the size passed.
    let read = unsafe { K32GetProcessMemoryInfo(process.as_raw_handle(), &mut counters, size) };
    let mib = |bytes: usize| bytes as u64 / (1024 * 1024);
    (read != 0).then(|| Used {
        now: mib(counters.WorkingSetSize),
        peak: mib(counters.PeakWorkingSetSize),
        promised: mib(counters.PeakPagefileUsage),
    })
}
#[cfg(not(windows))]
pub fn used(_: &std::process::Child) -> Option<Used> {
    None
}

/// RAM a game takes besides a full heap: Java itself, the libraries and the graphics.
/// Measured with 165 mods: 5.9 GiB with a maximum of 4, and 8.8 with 7.
const BESIDES: u64 = 1792;
/// What an instance takes when nobody has seen it run. A small one does not fill its
/// maximum (44 mods took 2.8 GiB with a maximum of 7); a big one does, and soon.
fn estimated(maximum: u32, mods: usize) -> u64 {
    match recommended_for_mods(mods) {
        Some(heap) if mods >= 100 => u64::from(maximum.min(heap)) + BESIDES,
        _ => u64::from(maximum.min(1280)) + BESIDES,
    }
}

/// Beside the last good session: left out of copies, imports, exports and Global.
const FOLDER: &str = ".noxmera-optimization/sessions";
const FILE: &str = "memory.json";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    maximum: u32,
    mods: usize,
    /// RAM held at its highest, in MiB.
    peak: u64,
}
fn seen(store: &InstanceStore, name: &str) -> Option<Seen> {
    let folder = safe_relative(&store.directory(name).ok()?, FOLDER).ok()?;
    let bytes = std::fs::read(folder.join(FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}
/// Enabled JARs in the instance's mods folder.
pub fn mod_count(store: &InstanceStore, name: &str) -> usize {
    let folder = store.directory(name).map(|folder| folder.join("mods"));
    let files = folder
        .ok()
        .and_then(|folder| std::fs::read_dir(folder).ok());
    let files = files.into_iter().flatten().flatten();
    files
        .filter(|file| {
            let name = file.file_name();
            let name = name.to_str().unwrap_or_default();
            name.to_ascii_lowercase().ends_with(".jar")
        })
        .count()
}
/// The maximum memory `name` starts with: its own or the general one.
pub fn assigned(store: &InstanceStore, name: &str) -> Option<u32> {
    let own = store.load(name).ok()?.instance.max_memory;
    let general = || crate::launcher_settings::LauncherSettings::load(store.paths().root());
    own.or_else(|| Some(general().ok()?.java.maximum_memory))
}
/// Writes down what a game that has ended took. With the same mods and maximum the highest
/// stays: a session cut short, or one without enough RAM, holds less than it wants.
pub fn remember(store: &InstanceStore, name: &str, used: Used) -> Result<(), String> {
    let Some(maximum) = assigned(store, name) else {
        return Ok(());
    };
    let mut now = Seen {
        maximum,
        mods: mod_count(store, name),
        peak: used.peak,
    };
    if let Some(before) = seen(store, name)
        && (before.maximum, before.mods) == (now.maximum, now.mods)
    {
        now.peak = now.peak.max(before.peak);
    }
    let folder = store.directory(name).map_err(|e| e.to_string())?;
    let folder = safe_relative(&folder, FOLDER)?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(&now).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(&folder).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, &bytes).map_err(|e| e.to_string())?;
    file.persist(folder.join(FILE)).map_err(|e| e.to_string())?;
    Ok(())
}

/// There is not enough free RAM to open an instance well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortage {
    /// What a new game could take.
    pub free: u64,
    pub needs: u64,
    /// `needs` is what it took before, not an estimate.
    pub seen: bool,
}
/// Whether opening `name` now would leave the computer short, with what `computer` has.
pub fn shortage(store: &InstanceStore, name: &str, computer: Computer) -> Option<Shortage> {
    let maximum = assigned(store, name)?;
    let mods = mod_count(store, name);
    let estimate = estimated(maximum, mods);
    let (needs, seen) = match seen(store, name) {
        None => (estimate, false),
        Some(before) => {
            // The maximum may have been lowered since.
            let took = before.peak.min(u64::from(maximum) + BESIDES);
            let alike = mods.abs_diff(before.mods) <= (before.mods / 10).max(5);
            // With many more mods, or a higher maximum, it takes more than it did; with
            // many fewer, less.
            let needs = match (alike, mods > before.mods) {
                (true, _) if maximum <= before.maximum => took,
                (true, _) | (false, true) => took.max(estimate),
                (false, false) => took.min(estimate),
            };
            (needs, needs == took)
        }
    };
    short(needs, computer).then_some(Shortage {
        free: computer.free.min(computer.promised),
        needs,
        seen,
    })
}
/// Windows takes back what other programs hold without using: with up to this much missing
/// a game opened as fast as ever, and from there on it went to the disk more and more.
const SPARE: u64 = 1024;
fn short(needs: u64, computer: Computer) -> bool {
    // Without a page file there may be RAM left that is already promised to others.
    needs > computer.free + SPARE || needs > computer.promised
}

pub fn arguments(minimum: Option<u32>, maximum: Option<u32>) -> Result<[String; 2], String> {
    let minimum = minimum.unwrap_or(512);
    let maximum = maximum.unwrap_or(2048);
    if minimum < 64 || maximum < minimum {
        return Err(
            "RAM inválida: el mínimo debe ser al menos 64 MiB y no superar al máximo".into(),
        );
    }
    Ok([format!("-Xms{}M", minimum), format!("-Xmx{}M", maximum)])
}

#[cfg(test)]
mod tests;
