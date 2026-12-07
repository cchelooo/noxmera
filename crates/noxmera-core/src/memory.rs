//! Configuración de heap de Minecraft, independiente de la memoria del launcher.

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
mod tests {
    use super::*;
    #[test]
    fn uses_saved_memory_and_rejects_invalid_ranges() {
        assert_eq!(
            arguments(Some(768), Some(4096)).unwrap(),
            ["-Xms768M", "-Xmx4096M"]
        );
        assert_eq!(arguments(None, None).unwrap(), ["-Xms512M", "-Xmx2048M"]);
        assert!(arguments(Some(4096), Some(512)).is_err());
        assert!(arguments(Some(0), Some(2048)).is_err());
    }
    #[test]
    fn defaults_and_recommendations_follow_the_computer() {
        // A "16 GB" laptop reports about 15.7 GiB; an "8 GB" one about 7.8 GiB.
        assert_eq!(default_maximum(16_070), 7168);
        assert_eq!(default_maximum(7_990), 4096);
        assert_eq!(default_maximum(3_900), 2048);
        assert_eq!(default_maximum(65_000), 7168);
        assert_eq!(recommended_for_mods(30), None);
        assert_eq!(recommended_for_mods(150), Some(6144));
        assert_eq!(recommended_for_mods(450), Some(10240));
        assert_eq!(recommendation_cap(7_990), 5632);
        assert_eq!(recommendation_cap(16_070), 13_824);
    }
}
