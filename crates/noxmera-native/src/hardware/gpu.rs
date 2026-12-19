//! What a graphics adapter's WMI name says about Minecraft's renderers. Sources and
//! the full tables: docs/performance/INSTANCE_OPTIMIZATION_HARDWARE_2026-12-17.md.
use super::Adapter;
use regex::Regex;
use std::sync::LazyLock;

/// Whether Sodium and the renderers built on it can draw with an adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Support {
    Yes,
    /// Below Sodium's official range, but current versions run on it: GCN 1-3 on
    /// AMD's frozen 2022 driver and Intel Gen7-Gen8.
    Legacy,
    No,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Class {
    pub support: Support,
    /// Shares system memory. A dedicated card next to it is the one that counts.
    pub integrated: bool,
    pub mesh_shaders: bool,
    /// Sodium closes the game with this driver.
    pub driver_refused: bool,
    /// Windows' basic display driver: the maker's driver is missing.
    pub missing_driver: bool,
    /// Basic driver, virtual machine or server console: it steps aside for any
    /// other adapter, which is the one with a working driver.
    pub fallback: bool,
}

impl Class {
    const fn new(support: Support, integrated: bool) -> Self {
        Self {
            support,
            integrated,
            mesh_shaders: false,
            driver_refused: false,
            missing_driver: false,
            fallback: false,
        }
    }

    fn draws(self) -> bool {
        matches!(self.support, Support::Yes | Support::Legacy) && !self.driver_refused
    }
}

/// What the adapters of this computer allow, judged on the dedicated cards when there
/// are any: an integrated chip next to one never decides.
#[derive(Default)]
pub(crate) struct Graphics {
    pub renderer: bool,
    /// Nvidium: mesh shaders and more than 2 GB of video memory.
    pub mesh_terrain: bool,
    /// Only integrated graphics, which take their memory from the system's.
    pub shares_memory: bool,
    pub driver_refused: bool,
    pub missing_driver: bool,
}

pub(crate) fn summary(adapters: &[Adapter], cpus: &[String]) -> Graphics {
    let mut real: Vec<_> = adapters
        .iter()
        .filter(|adapter| !adapter.display_only)
        .filter_map(|adapter| Some((adapter, classify(adapter, cpus)?)))
        .collect();
    let missing_driver = real.iter().any(|(_, class)| class.missing_driver);
    if real.iter().any(|(_, class)| !class.fallback) {
        real.retain(|(_, class)| !class.fallback);
    }
    let discrete: Vec<_> = real
        .iter()
        .filter(|(_, class)| !class.integrated)
        .copied()
        .collect();
    let used = if discrete.is_empty() {
        &real
    } else {
        &discrete
    };
    Graphics {
        renderer: !used.is_empty() && used.iter().all(|(_, class)| class.draws()),
        mesh_terrain: used.iter().any(|(adapter, class)| {
            class.mesh_shaders
                && !class.driver_refused
                && adapter.memory_bytes.is_none_or(|bytes| bytes >= 3 << 30)
        }),
        shares_memory: !real.is_empty() && discrete.is_empty(),
        driver_refused: used.iter().any(|(_, class)| class.driver_refused),
        missing_driver,
    }
}

/// `None` for a virtual, remote or mirror display: it never draws the game.
pub(crate) fn classify(adapter: &Adapter, cpus: &[String]) -> Option<Class> {
    static IGNORED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"virtual display|virtual monitor|virtual desktop monitor|indirect display|\bidd(cx)?\b|iddsampledriver|iddriver device|remote display adapter|mirror driver|parsec|spacedesk|displaylink|luminoncore|sudomaker|rustdesk|usb mobile monitor|\boray|gameviewer|todesk|mumu virtual",
        )
        .expect("graphics rule")
    });
    // Basic driver, virtual machines, server consoles and pre-2010 chipsets.
    static NO_ACCELERATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"hyper-v video|aspeed graphics|matrox g200|standard vga|vga compatible|red hat (qxl|virtio)|vmware svga|virtualbox graphics|parallels display|via chrome|unichrome|sis mirage|s3 graphics|\badreno",
        )
        .expect("graphics rule")
    });
    static BASIC: [&str; 6] = [
        "microsoft basic",
        "básico de microsoft",
        "básico da microsoft",
        "podstawowa karta graficzna microsoft",
        "microsoft temel görüntü",
        "microsoft 基本显示",
    ];
    let name = normalized(&adapter.name);
    if IGNORED.is_match(&name) {
        return None;
    }
    if adapter.basic_driver || BASIC.iter().any(|basic| name.contains(basic)) {
        return Some(Class {
            missing_driver: true,
            fallback: true,
            ..Class::new(Support::No, true)
        });
    }
    if NO_ACCELERATION.is_match(&name) {
        return Some(Class {
            fallback: !name.contains("adreno"),
            ..Class::new(Support::No, true)
        });
    }
    if name.contains("rtx spark") {
        // NVIDIA's Windows-on-Arm chip: nothing known about Minecraft on it.
        return Some(Class::new(Support::Unknown, true));
    }
    let driver = adapter.driver.as_deref();
    if ["nvidia", "geforce", "quadro", "titan"]
        .iter()
        .any(|brand| name.contains(brand))
    {
        let generation = nvidia(&name);
        return Some(Class {
            mesh_shaders: generation.is_some_and(Nvidia::mesh_shaders),
            driver_refused: driver.is_some_and(sodium_refuses_driver),
            ..Class::new(
                match generation.and_then(Nvidia::renderer) {
                    Some(true) => Support::Yes,
                    Some(false) => Support::No,
                    None => Support::Unknown,
                },
                name.contains(" ion"),
            )
        });
    }
    // Apple silicon: Sodium draws on it (OpenGL over Metal); its memory is the system's.
    if name.starts_with("apple m") {
        return Some(Class::new(Support::Yes, true));
    }
    if name.contains("intel") || name.contains("express chipset") {
        return Some(intel(&name, driver, cpus));
    }
    if ["radeon", "amd", "firepro", "firegl"]
        .iter()
        .any(|brand| name.contains(brand))
        || name.starts_with("ati ")
    {
        return Some(amd(&name));
    }
    Some(Class::new(Support::Unknown, false))
}

/// Intel Gen7 drivers before 15.33.53.5161 (Windows reports 10.18.10.5161) make
/// Sodium and Embeddium close the game.
fn old_gen7_driver(version: &str) -> bool {
    let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts.is_some_and(|parts| parts.len() == 4 && parts[..] < [10, 18, 10, 5161][..])
}

fn intel(name: &str, driver: Option<&str>, cpus: &[String]) -> Class {
    use Support::*;
    // (pattern, support, integrated, Gen7)
    static NAMES: LazyLock<Vec<(Regex, Support, bool, bool)>> = LazyLock::new(|| {
        let rule = |pattern: &str, support, integrated, gen7| {
            (
                Regex::new(pattern).expect("graphics rule"),
                support,
                integrated,
                gen7,
            )
        };
        vec![
            // Integrated Arc (Meteor Lake to Panther Lake) before the Arc cards.
            rule(
                r"\barc (pro )?(graphics$|1[34]0[tv]\b|b3[79]0\b|g3\b)",
                Yes,
                true,
                false,
            ),
            rule(r"\barc\b", Yes, false, false),
            rule(r"iris xe max", Yes, false, false),
            rule(
                r"iris xe|iris plus|uhd graphics|^intel graphics$",
                Yes,
                true,
                false,
            ),
            rule(r"\biris (pro )?(graphics )?p?5\d\d\b", Yes, true, false),
            rule(
                r"\bhd graphics p?(50[05]|51[05]|52\d|53[05]|61\d|62\d|63[05])\b|hd graphics,? gen11",
                Yes,
                true,
                false,
            ),
            rule(
                r"\biris (pro )?(graphics )?p?(5[12]00|6[123]00)\b|\bhd graphics p?(4[2-7]00|5000|5[3-7]00|6000|40[05])\b",
                Legacy,
                true,
                false,
            ),
            rule(r"\bhd graphics p?(2500|4000)\b", Legacy, true, true),
            // OpenGL 3.1 or older: Minecraft 1.17 and later do not start.
            rule(
                r"\bhd graphics p?(2000|3000)\b|express chipset|graphics media accelerator|\bgma\b",
                No,
                true,
                false,
            ),
        ]
    });
    // A bare "HD Graphics" is Gen5 to Gen8: the processor tells which.
    static PROCESSORS: LazyLock<Vec<(Regex, Support, bool)>> = LazyLock::new(|| {
        let rule = |pattern: &str, support, gen7| {
            (Regex::new(pattern).expect("graphics rule"), support, gen7)
        };
        vec![
            rule(
                r"\bcore i[357] cpu ([mul]{1,2} )?\d{3}\b|\bpentium.* (g69\d\d|p6\d{3}|u5\d{3})\b|\bceleron.* (p4\d{3}|u3\d{3}|g1101)\b|\bi[357]-2\d{3}|\bpentium.* (b9\d0|9[5-9]7|g[68]\d\d)t?\b|\bceleron.* (b7\d0|b8\d\d|[78]\d7|g[45]\d\d)t?\b",
                No,
                false,
            ),
            rule(
                r"\bi[357]-3\d{3}|\bpentium.* (g2\d{3}t?|2\d{3}[mu]|n35\d\d|j2\d{3})\b|\bceleron.* (g16\d\dt?|10\d\d[a-z]{1,2}|927ue|n2[89]\d\d|j1\d{3})\b|\batom.* (z3\d{3}[a-z]?|e38\d\d)\b",
                Legacy,
                true,
            ),
            rule(
                r"\bi[357]-[45]\d{3}|\bm-5y|\bpentium.* (g3\d{3}(t|te)?|35\d\d[muy]|38\d5u|n37\d0)\b|\bceleron.* (g18\d\d(t|te)?|29\d\d[muy]|3[27]\d5u|n3[01]\d0)\b|\batom.* x[57]-[ez]8",
                Legacy,
                false,
            ),
        ]
    });
    let found = NAMES
        .iter()
        .find(|(rule, ..)| rule.is_match(name))
        .map(|(_, support, integrated, gen7)| (*support, *integrated, *gen7));
    let (support, integrated, gen7) = match found {
        Some(found) => found,
        None if name.ends_with("hd graphics") || name.ends_with("hd graphics family") => {
            let processor = cpus.first().map(|cpu| normalized(cpu)).unwrap_or_default();
            PROCESSORS
                .iter()
                .find(|(rule, ..)| rule.is_match(&processor))
                .map_or((Unknown, true, false), |(_, support, gen7)| {
                    (*support, true, *gen7)
                })
        }
        None => (Unknown, true, false),
    };
    Class {
        driver_refused: gen7 && driver.is_some_and(old_gen7_driver),
        ..Class::new(support, integrated)
    }
}

fn amd(name: &str) -> Class {
    use Support::*;
    // (pattern, support, integrated); first match wins.
    static RULES: LazyLock<Vec<(Regex, Support, bool)>> = LazyLock::new(|| {
        let rule = |pattern: &str, support, integrated| {
            (
                Regex::new(pattern).expect("graphics rule"),
                support,
                integrated,
            )
        };
        vec![
            // TeraScale and older: OpenGL 3.3 at most, or no driver for it.
            rule(r"\bxpress\b", No, true),
            rule(
                r"^ati\b|\bmobility radeon\b|\bradeon x\d{3,4}\b|\bhd [234]\d{3}\b|\bfirepro (v\d{4}|m(2000|5950|7820|8900)|2\d{3})\b",
                No,
                false,
            ),
            rule(r"\bfirepro\b", Legacy, false),
        ]
    });
    static AFTER_HD: LazyLock<Vec<(Regex, Support, bool)>> = LazyLock::new(|| {
        let rule = |pattern: &str, support, integrated| {
            (
                Regex::new(pattern).expect("graphics rule"),
                support,
                integrated,
            )
        };
        vec![
            rule(r"\br5 2(20|30|35x?)\b", No, false),
            // "RX" does not mean a card: Vega 3-11 are Ryzen graphics.
            rule(r"\b(rx )?vega (2|3|6|7|8|9|10|11)\b", Yes, true),
            rule(r"\brx 455\b", Legacy, false),
            rule(
                r"\brx [5-9]\d{3}|\bai pro r9\d{3}|\bpro w[5-7]\d{3}|\bpro v620|\bpro 5[3-7]\d{2}m?\b",
                Yes,
                false,
            ),
            rule(
                r"\brx vega\b|\bradeon vii\b|\bvega (56|64|frontier|ii|20|48)\b|\bpro vii\b",
                Yes,
                false,
            ),
            rule(
                r"\brx (4[6-9]\d|5[4-9]\d)\b|\brx 640\b|\bwx ?\d{4}\b|\bpro (4[56]\d|5[5-8]\dx?)\b|\bradeon (540|550|630)x?\b|\bradeon 500 series",
                Yes,
                false,
            ),
            rule(
                r"\bradeon (6[1-8]0m|7[468]0m|8[468]0m|890m|80[4-6]0s)\b|^(amd )?radeon (pro )?graphics$|^(amd )?radeon [3579]$|^amd custom gpu 0(405|932)$",
                Yes,
                true,
            ),
            rule(r"\br[2-7]e? graphics\b", Legacy, true),
            rule(
                r"\br[579] (m?\d{3}x?|fury|nano|\d{3} series)|\bradeon (520|530|535|610|620|625)\b|\bpro duo\b",
                Legacy,
                false,
            ),
        ]
    });
    static HD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bhd (\d{4})([a-z]*)\b").expect("graphics rule"));
    let first = |rules: &[(Regex, Support, bool)]| {
        rules
            .iter()
            .find(|(rule, ..)| rule.is_match(name))
            .map(|(_, support, integrated)| Class::new(*support, *integrated))
    };
    if let Some(class) = first(RULES.as_slice()) {
        return class;
    }
    if let Some(model) = HD.captures(name) {
        let number: u32 = model[1].parse().unwrap_or_default();
        // HD 7000 and 8000 mix TeraScale and GCN under one series.
        return if model[2].starts_with(['g', 'd']) {
            Class::new(No, true)
        } else if (7700..=7990).contains(&number) || (8500..=8990).contains(&number) {
            Class::new(Legacy, false)
        } else if (8180..=8400).contains(&number) && number != 8350 {
            Class::new(Legacy, true)
        } else {
            Class::new(No, false)
        };
    }
    first(AFTER_HD.as_slice()).unwrap_or(Class::new(Unknown, false))
}

/// An NVIDIA generation, as far as Minecraft's renderers care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nvidia {
    /// Turing and newer: mesh shaders (Nvidium) and Vulkan.
    Turing,
    /// Maxwell, Pascal and Volta: Sodium and Vulkan, no mesh shaders.
    Pascal,
    /// GTX 860M: Kepler or Maxwell under one name.
    Ambiguous,
    /// Fermi and Kepler: Sodium, but no Vulkan backend (VulkanMod crashes on 1.21.11+).
    Kepler,
    /// GeForce 8/9/200/300: OpenGL 3.3 only, below what Sodium supports.
    Tesla,
    /// GeForce FX/6/7: no usable renderer.
    Ancient,
}

impl Nvidia {
    pub(crate) fn renderer(self) -> Option<bool> {
        match self {
            Self::Turing | Self::Pascal | Self::Ambiguous | Self::Kepler => Some(true),
            Self::Tesla => None,
            Self::Ancient => Some(false),
        }
    }
    pub(crate) fn mesh_shaders(self) -> bool {
        self == Self::Turing
    }
}

/// Lower case, without (R)/(TM) and with single spaces. AMD's names also come as
/// "RadeonT", "Radeon TM" and "RX5600".
pub(crate) fn normalized(name: &str) -> String {
    static RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\brx(\d)").expect("graphics rule"));
    let mut name = name.to_lowercase();
    for mark in ["(r)", "(tm)", "(c)", "®", "™"] {
        name = name.replace(mark, " ");
    }
    let name = name.replace("radeont", "radeon");
    let name = RX.replace_all(&name, "rx $1");
    name.split_whitespace()
        .filter(|word| *word != "tm")
        .collect::<Vec<_>>()
        .join(" ")
}

/// `None` for other brands and for NVIDIA names no rule knows (data centre, mining).
pub(crate) fn nvidia(name: &str) -> Option<Nvidia> {
    static RULES: LazyLock<[(Nvidia, Regex); 7]> = LazyLock::new(|| {
        let rule = |class, patterns: &[&str]| {
            (
                class,
                Regex::new(&patterns.join("|")).expect("graphics rule"),
            )
        };
        [
            rule(
                Nvidia::Turing,
                &[
                    r"\brtx",
                    r"\bgtx 16[356]0\b",
                    r"\bmx ?(450|550|570)\b",
                    r"\b(nvidia|quadro) t(400e?|500|550|600|1000|1200|2000)\b",
                ],
            ),
            // Maxwell Quadro K cards before the Kepler ones.
            rule(Nvidia::Pascal, &[r"quadro k(1200|2200m?|620m?)\b"]),
            rule(
                Nvidia::Ancient,
                &[
                    r"geforce (fx|go|pcx|[67]\d{3})",
                    r"geforce ?[234]\b",
                    r"quadro ?[24] ",
                    r"quadro fx (go)?(330|350m?|500|540m?|550|560m?|700|1000|1100|1300|1400|1500m?|2000|2500m|3000|3400|3450|3500|4000|4500|5500)\b",
                    r"quadro nvs (50|55|110m|120m|210s|280|285|400|440|510m)\b",
                ],
            ),
            rule(
                Nvidia::Tesla,
                &[
                    r"geforce [89]\d{3}",
                    r"geforce g ?\d{3}m?\b",
                    r"geforce (205|210|3\d\d|405)m?\b",
                    r"\bgt (1[2-4]0|2\d0|3\d\d|415\b)m?\b",
                    r"\bgts [123]\d0m?\b",
                    r"\bgtx 2\d\dm?\b",
                    r"quadro (fx|cx|vx|400\b)",
                    r"\bnvs (1\d\dm|2\d\dm?|300|320m|420|450|[235]100m)\b",
                    r"\bion\b",
                ],
            ),
            rule(Nvidia::Ambiguous, &[r"\bgtx 860m\b"]),
            rule(
                Nvidia::Kepler,
                &[
                    r"geforce (410|510|605|6[12]\d|705|710|720|8[0-2]\d|825|9[12]0)[am]?\b",
                    r"\bgt ([4-7]\d\d|8[0-2]0)(m|mx|a)?\b",
                    r"\bgts 450\b",
                    r"\bgtx ([4-6]\d\d|7[6-9]\d)(m|mx|a)?\b",
                    r"\bgtx 8[78]0m\b",
                    r"\bgtx titan( black| z)?$",
                    r"quadro k\d",
                    r"quadro (410|[1-7]000[md]?|5010m|[56]00m?)\b",
                    r"\bnvs (310|315|510|4200m|5200m|5400m)\b",
                ],
            ),
            rule(
                Nvidia::Pascal,
                &[
                    r"geforce (8[34]\d|9[2-4]\d)(m|mx|a)\b",
                    r"\bgtx (745|750|850|9\d\d|10\d0)",
                    r"\bgt 10[13]0\b",
                    r"\bmx ?(110|130|150|230|250|330|350)\b",
                    r"\btitan\b",
                    r"quadro (m|p|gp|gv)\d",
                    r"\bnvs 810\b",
                ],
            ),
        ]
    });
    let name = normalized(name);
    if !["nvidia", "geforce", "quadro", "titan"]
        .iter()
        .any(|brand| name.contains(brand))
    {
        return None;
    }
    RULES
        .iter()
        .find(|(_, rule)| rule.is_match(&name))
        .map(|(class, _)| *class)
}

/// The NVIDIA driver number behind a WMI `DriverVersion` (31.0.15.3623 → 536.23),
/// decoded as Sodium does.
pub(crate) fn nvidia_driver(version: &str) -> Option<(u32, u32)> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    let [_, _, build, revision] = parts[..] else {
        return None;
    };
    let merged = build.checked_sub(10)? * 10_000 + revision;
    Some((merged / 100, merged % 100))
}

/// Sodium refuses to start on these NVIDIA drivers (its bug 1486): 526.47 up to 536.22.
pub(crate) fn sodium_refuses_driver(version: &str) -> bool {
    nvidia_driver(version).is_some_and(|driver| ((526, 47)..(536, 23)).contains(&driver))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, cpu: &str) -> Option<Class> {
        let cpus: Vec<String> = [cpu]
            .into_iter()
            .filter(|cpu| !cpu.is_empty())
            .map(Into::into)
            .collect();
        classify(&name.into(), &cpus)
    }

    fn check(cases: &[(&str, &str, Support, bool)]) {
        for (name, cpu, support, integrated) in cases {
            let found = class(name, cpu).unwrap_or_else(|| panic!("{name} was ignored"));
            assert_eq!(
                (found.support, found.integrated),
                (*support, *integrated),
                "{name} + {cpu}"
            );
        }
    }

    #[test]
    fn apple_silicon_draws_and_shares_memory() {
        check(&[
            ("Apple M1", "Apple M1", Support::Yes, true),
            ("Apple M5 Max", "Apple M5 Max", Support::Yes, true),
        ]);
        let graphics = summary(&["Apple M2".into()], &["Apple M2".into()]);
        assert!(graphics.renderer && graphics.shares_memory && !graphics.mesh_terrain);
    }

    #[test]
    fn intel_names_and_bare_hd_graphics_by_processor() {
        use Support::*;
        check(&[
            (
                "Mobile Intel(R) 4 Series Express Chipset Family",
                "Intel(R) Core(TM)2 Duo CPU T6600 @ 2.20GHz",
                No,
                true,
            ),
            (
                "Intel(R) Graphics Media Accelerator HD",
                "Intel(R) Core(TM) i3 CPU 530 @ 2.93GHz",
                No,
                true,
            ),
            (
                "Intel(R) HD Graphics",
                "Intel(R) Core(TM) i5 CPU M 520 @ 2.40GHz",
                No,
                true,
            ),
            (
                "Intel(R) HD Graphics",
                "Intel(R) Pentium(R) CPU G620 @ 2.60GHz",
                No,
                true,
            ),
            (
                "Intel(R) HD Graphics",
                "Intel(R) Celeron(R) CPU N2840 @ 2.16GHz",
                Legacy,
                true,
            ),
            (
                "Intel(R) HD Graphics",
                "Intel(R) Pentium(R) CPU G3258 @ 3.20GHz",
                Legacy,
                true,
            ),
            (
                "Intel(R) HD Graphics",
                "Intel(R) Celeron(R) CPU N3050 @ 1.60GHz",
                Legacy,
                true,
            ),
            (
                "Intel(R) HD Graphics Family",
                "Intel(R) Core(TM) i5-2410M CPU @ 2.30GHz",
                No,
                true,
            ),
            (
                "Intel(R) HD Graphics Family",
                "Intel(R) Core(TM) i5-4200U CPU @ 1.60GHz",
                Legacy,
                true,
            ),
            ("Intel(R) HD Graphics", "", Unknown, true),
            ("Intel(R) HD Graphics 3000", "", No, true),
            ("Intel(R) HD Graphics 4000", "", Legacy, true),
            ("Intel(R) HD Graphics P4600", "", Legacy, true),
            ("Intel(R) HD Graphics 5500", "", Legacy, true),
            ("Intel(R) HD Graphics 405", "", Legacy, true),
            ("Intel(R) HD Graphics 500", "", Yes, true),
            ("Intel(R) HD Graphics 520", "", Yes, true),
            ("Intel(R) HD Graphics Gen11", "", Yes, true),
            ("Intel(R) Iris(TM) Graphics 5100", "", Legacy, true),
            ("Intel(R) Iris(TM) Pro Graphics 580", "", Yes, true),
            ("Intel(R) Iris(R) Plus Graphics", "", Yes, true),
            ("Intel(R) UHD Graphics", "", Yes, true),
            ("Intel(R) UHD Graphics 620", "", Yes, true),
            ("Intel(R) Iris(R) Xe Graphics", "", Yes, true),
            ("Intel(R) Iris(R) Xe MAX Graphics", "", Yes, false),
            ("Intel(R) Graphics", "", Yes, true),
            ("Intel(R) Arc(TM) Graphics", "", Yes, true),
            ("Intel(R) Arc(TM) Pro Graphics", "", Yes, true),
            ("Intel(R) Arc(TM) 140V GPU (16GB)", "", Yes, true),
            ("Intel(R) Arc(TM) Pro 140T GPU (32GB)", "", Yes, true),
            ("Intel(R) Arc(TM) B390 GPU", "", Yes, true),
            ("Intel(R) Arc(TM) A370M Graphics", "", Yes, false),
            ("Intel(R) Arc(TM) A310 LP Graphics", "", Yes, false),
            ("Intel(R) Arc(TM) Pro A40/A50 Graphics", "", Yes, false),
            ("Intel(R) Arc(TM) B580 Graphics", "", Yes, false),
            ("Intel(R) Arc(TM) Pro B50 Graphics", "", Yes, false),
        ]);
    }

    #[test]
    fn amd_names_separate_radeon_chips_from_cards() {
        use Support::*;
        check(&[
            (
                "AMD Radeon(TM) Graphics",
                "AMD Ryzen 5 5600G with Radeon Graphics",
                Yes,
                true,
            ),
            ("AMD Radeon Graphics", "AMD Ryzen Z1 Extreme", Yes, true),
            ("AMD Radeon (TM) Graphics", "", Yes, true),
            ("AMD Radeon TM Graphics", "", Yes, true),
            ("AMD Radeon(TM) RX Vega 11 Graphics", "", Yes, true),
            ("AMD Radeon(TM) Vega 8 Graphics", "", Yes, true),
            ("Radeon RX 580 Series", "", Yes, false),
            ("Radeon RX550/550 Series", "", Yes, false),
            ("AMD Radeon RX 9070 XT", "", Yes, false),
            ("AMD  Radeon RX 7800 XT", "", Yes, false),
            ("AMD Radeon RX 6700S", "", Yes, false),
            ("AMD Radeon RX5600", "", Yes, false),
            ("AMD RadeonT 660M", "", Yes, true),
            ("AMD Radeon(TM)  860M Graphics", "", Yes, true),
            ("AMD Radeon 780M Graphics", "", Yes, true),
            (
                "Radeon 7",
                "AMD Ryzen 7 8700G w/ Radeon 780M Graphics",
                Yes,
                true,
            ),
            ("AMD Radeon(TM) 610M", "", Yes, true),
            ("AMD Custom GPU 0405", "", Yes, true),
            ("Radeon RX Vega M GH Graphics", "", Yes, false),
            ("AMD Radeon 610 Series", "", Legacy, false),
            ("AMD Radeon (TM) R9 390 Series", "", Legacy, false),
            ("AMD Radeon R7 200 Series", "", Legacy, false),
            (
                "AMD Radeon(TM) R5 Graphics",
                "AMD A9-9420e RADEON R5, 5 COMPUTE CORES 2C+3G",
                Legacy,
                true,
            ),
            ("AMD Radeon HD 7800 Series", "", Legacy, false),
            ("AMD Radeon HD 8570", "", Legacy, false),
            ("AMD FirePro D700 (FireGL V)", "", Legacy, false),
            ("AMD Radeon HD 7500 Series", "", No, false),
            ("AMD Radeon HD 7600M Series", "", No, false),
            ("AMD Radeon HD 8570D", "", No, true),
            ("AMD Radeon HD R5 230", "", No, false),
            ("ATI Radeon HD 4800 Series", "", No, false),
            ("AMD FirePro V4800 (FireGL) Graphics Adapter", "", No, false),
            ("AMD 15D8:C8", "", Unknown, false),
        ]);
    }

    #[test]
    fn virtual_displays_are_ignored_and_basic_ones_draw_nothing() {
        use Support::*;
        for name in [
            "Parsec Virtual Display Adapter",
            "Meta Virtual Monitor",
            "Virtual Desktop Monitor",
            "Microsoft Remote Display Adapter",
            "SudoMaker Virtual Display Adapter",
            "Virtual Display Driver",
            "IddSampleDriver Device",
            "spacedesk Graphics Adapter",
            "DisplayLink USB Device",
            "LuminonCore IDDCX Adapter",
            "RustDeskIddDriver Device",
            "OrayIddDriver Device",
            "GameViewer Virtual Display Adapter",
            "Citrix Indirect Display Adapter",
        ] {
            assert_eq!(class(name, ""), None, "{name}");
        }
        check(&[
            ("Microsoft Basic Display Adapter", "", No, true),
            ("Adaptador de pantalla básico de Microsoft", "", No, true),
            ("VMware SVGA 3D", "", No, true),
            ("ASPEED Graphics Family(WDDM)", "", No, true),
            ("Qualcomm(R) Adreno(TM) X1-85 GPU", "", No, true),
            (
                "Snapdragon(R) X Elite - X1E78100 - Qualcomm(R) Adreno(TM) GPU",
                "",
                No,
                true,
            ),
            ("NVIDIA RTX Spark N1X", "", Unknown, true),
            ("Moore Threads MTT S80", "", Unknown, false),
        ]);
        assert!(
            class("Microsoft Basic Display Adapter", "")
                .unwrap()
                .missing_driver
        );
    }

    fn adapters(names: &[&str]) -> Vec<Adapter> {
        names.iter().map(|name| (*name).into()).collect()
    }

    #[test]
    fn a_dedicated_card_decides_over_integrated_chips() {
        let cpus = vec!["AMD Ryzen 7 7800X3D 8-Core Processor".to_owned()];
        let desktop = summary(
            &adapters(&[
                "AMD Radeon(TM) Graphics",
                "NVIDIA GeForce RTX 4070",
                "Parsec Virtual Display Adapter",
            ]),
            &cpus,
        );
        assert!(desktop.renderer && desktop.mesh_terrain && !desktop.shares_memory);

        let laptop = summary(
            &adapters(&["Intel(R) UHD Graphics 630", "NVIDIA GeForce GTX 1050 Ti"]),
            &[],
        );
        assert!(laptop.renderer && !laptop.mesh_terrain);

        // A card with no maker's driver shows as the basic adapter; the iGPU draws.
        let driverless = summary(
            &adapters(&[
                "Adaptador de pantalla básico de Microsoft",
                "Intel(R) Iris(R) Xe Graphics",
            ]),
            &[],
        );
        assert!(driverless.renderer && driverless.shares_memory && driverless.missing_driver);

        let basic = summary(&adapters(&["Microsoft Basic Display Adapter"]), &[]);
        assert!(!basic.renderer && basic.missing_driver);

        let server = summary(
            &adapters(&["ASPEED Graphics Family(WDDM)", "AMD Radeon RX 9070 XT"]),
            &[],
        );
        assert!(server.renderer && !server.shares_memory);
        let snapdragon = summary(&adapters(&["Qualcomm(R) Adreno(TM) X1-85 GPU"]), &[]);
        assert!(!snapdragon.renderer && snapdragon.shares_memory);

        let old_card = summary(
            &adapters(&["Intel(R) UHD Graphics", "NVIDIA GeForce 7300 GT"]),
            &[],
        );
        assert!(!old_card.renderer);

        assert!(!summary(&adapters(&["Parsec Virtual Display Adapter"]), &[]).renderer);
        assert!(!summary(&[], &[]).renderer);
    }

    #[test]
    fn drivers_and_video_memory_limit_what_is_offered() {
        let card = |name: &str, driver: &str, memory: Option<u64>| Adapter {
            name: name.into(),
            driver: Some(driver.into()),
            memory_bytes: memory,
            ..Default::default()
        };
        let refused = summary(
            &[card("NVIDIA GeForce RTX 3060", "31.0.15.2647", None)],
            &[],
        );
        assert!(!refused.renderer && refused.driver_refused && !refused.mesh_terrain);
        let current = summary(
            &[card("NVIDIA GeForce RTX 3060", "32.0.16.1047", None)],
            &[],
        );
        assert!(current.renderer && current.mesh_terrain);
        // Nvidium needs more video memory than an MX450's 2 GB.
        let small = summary(
            &[card("NVIDIA GeForce MX450", "32.0.16.1047", Some(2 << 30))],
            &[],
        );
        assert!(small.renderer && !small.mesh_terrain);

        let gen7 = |driver: &str| summary(&[card("Intel(R) HD Graphics 4000", driver, None)], &[]);
        assert!(gen7("10.18.10.4252").driver_refused);
        assert!(!gen7("10.18.10.4252").renderer);
        assert!(gen7("10.18.10.5161").renderer);
        assert!(!gen7("garbage").driver_refused);
    }

    #[test]
    fn nvidia_names_map_to_their_generation() {
        use Nvidia::*;
        for (name, class) in [
            ("NVIDIA GeForce MX450", Some(Turing)),
            ("NVIDIA GeForce MX350", Some(Pascal)),
            ("NVIDIA GeForce MX570 A", Some(Turing)),
            ("NVIDIA GeForce GTX 1650 Ti", Some(Turing)),
            ("NVIDIA GeForce GTX 1060 6GB", Some(Pascal)),
            ("NVIDIA GeForce GT 1030", Some(Pascal)),
            ("NVIDIA GeForce GT 730", Some(Kepler)),
            ("NVIDIA GeForce 920M", Some(Kepler)),
            ("NVIDIA GeForce 920MX", Some(Pascal)),
            ("NVIDIA GeForce GTX 860M", Some(Ambiguous)),
            ("NVIDIA Quadro K2200", Some(Pascal)),
            ("NVIDIA Quadro K2000M", Some(Kepler)),
            ("NVIDIA Quadro P2000", Some(Pascal)),
            ("NVIDIA Quadro T2000", Some(Turing)),
            ("Quadro M2200", Some(Pascal)),
            ("NVIDIA T500", Some(Turing)),
            ("NVIDIA RTX A500 Laptop GPU", Some(Turing)),
            (
                "NVIDIA RTX PRO 1000 Blackwell Generation Laptop GPU",
                Some(Turing),
            ),
            ("NVIDIA GeForce RTX 4070 Laptop GPU", Some(Turing)),
            ("NVIDIA TITAN RTX", Some(Turing)),
            ("NVIDIA TITAN Xp", Some(Pascal)),
            ("NVIDIA GeForce GTX TITAN", Some(Kepler)),
            ("NVIDIA GeForce 9400 GT", Some(Tesla)),
            ("NVIDIA GeForce 7300 GT", Some(Ancient)),
            ("AMD Radeon RX 7600", None),
            ("Intel(R) UHD Graphics 620", None),
        ] {
            assert_eq!(nvidia(name), class, "{name}");
        }
    }

    #[test]
    fn the_driver_sodium_refuses_is_read_from_its_windows_version() {
        assert_eq!(nvidia_driver("31.0.15.3623"), Some((536, 23)));
        assert_eq!(nvidia_driver("32.0.16.1047"), Some((610, 47)));
        assert!(sodium_refuses_driver("31.0.15.2647"));
        assert!(sodium_refuses_driver("31.0.15.3598"));
        assert!(!sodium_refuses_driver("31.0.15.3623"));
        assert!(!sodium_refuses_driver("30.0.14.7482"));
        assert!(!sodium_refuses_driver("garbage"));
    }
}
