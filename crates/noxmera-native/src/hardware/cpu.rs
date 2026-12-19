//! Which processors run one thread slowly, from their WMI name. Minecraft's game logic
//! is mostly one thread, so this decides it better than the number of cores: an
//! i3-N305 has eight slow ones and an i3-12100 four fast ones. "Slow" is a PassMark
//! single-thread score under roughly 2300-2400; names near the line can fall on either
//! side, which only changes the order of the recommendations.
use regex::Regex;
use std::sync::LazyLock;

/// `None`: the name says nothing known.
fn slow_thread(name: &str) -> Option<bool> {
    let name = normalized(name);
    // Snapdragon X has "Oryon" in its name; the 7c, 850 and 8cx (Surface SQ1-SQ3)
    // have phone cores.
    if name.contains("oryon") {
        return Some(false);
    }
    if name.contains("snapdragon") || name.contains("microsoft sq") {
        return Some(true);
    }
    // Every Apple M chip, efficiency cores aside, runs one thread fast.
    if name.starts_with("apple m") {
        return Some(false);
    }
    if ["intel", "pentium", "celeron"]
        .iter()
        .any(|brand| name.contains(brand))
    {
        intel(&name)
    } else if name.contains("amd") {
        amd(&name)
    } else {
        None
    }
}

/// Lower case, without (R)/(TM) and with single spaces: WMI pads and marks names freely.
fn normalized(name: &str) -> String {
    let mut name = name.to_lowercase();
    for mark in ["(r)", "(tm)", "®", "™"] {
        name = name.replace(mark, " ");
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Prioritize the mods that shorten game ticks. `cores` are those of one processor.
pub(crate) fn weak_for_ticks(names: &[String], cores: Option<u32>) -> bool {
    let few = |limit| cores.is_some_and(|cores| cores <= limit);
    match names.first().and_then(|name| slow_thread(name)) {
        Some(slow) => slow || few(2),
        None => few(4),
    }
}

fn amd(name: &str) -> Option<bool> {
    static SLOW: LazyLock<Regex> = LazyLock::new(|| {
        let models = [
            // Zen and Zen+, then Zen+ laptops (3500U is not a 3600).
            r"ryzen [3579] [12]\d{3}",
            r"ryzen [3579] 3\d{3}[ughc]",
            r"threadripper [12]\d{3}",
            r"epyc 7\d\d1",
            // Mendocino: Zen 2 with two to four cores and little cache.
            r"ryzen [357] 7\d2\d[uc]",
            r"ryzen [35] [34]0\b",
            // Zen 2 laptops and handhelds. 5500U is Zen 2; 5600U and 5500 are not.
            r"ryzen [3579] 4\d{3}u",
            r"ryzen [357] 5[357]00u",
            r"ryzen z2 a\b",
        ];
        Regex::new(&models.join("|")).expect("processor rule")
    });
    // Unreleased parts carry a code instead of a model.
    if name.contains("sample") || name.contains("unknown") {
        return None;
    }
    let name = name.replace(" pro ", " ");
    // Phenom, Athlon, FX, A/E-series and the Steam Deck's "Custom APU".
    Some(!(name.contains("ryzen") || name.contains("epyc")) || SLOW.is_match(&name))
}

struct Intel {
    fast_budget: Regex,
    budget: Regex,
    small_cores: Regex,
    low_power: Regex,
    old_xeon: Regex,
    core_i: Regex,
    old_but_fast: Regex,
    numbered: Regex,
    first_generation: Regex,
}

fn intel(name: &str) -> Option<bool> {
    static RULES: LazyLock<Intel> = LazyLock::new(|| {
        let rule = |pattern| Regex::new(pattern).expect("processor rule");
        Intel {
            fast_budget: rule(r"\bpentium (gold )?(8500|8505|g74\d\d)\b|\bceleron g69\d\d\b"),
            budget: rule(r"\b(atom|celeron|pentium|core ?2|core (duo|solo)|quark)\b"),
            // N95, N100, i3-N305, 3 N355.
            small_cores: rule(r"\bn\d{2,3}\b"),
            low_power: rule(r"\bcore m\d?-|\b[5-8]y\d\d\b|-l1[36]g"),
            old_xeon: rule(r"\be[357]-|\b[elwx]\d{4}\b"),
            core_i: rule(r"\bi[3579]-(\d{4,5})([a-z]*)"),
            old_but_fast: rule(
                r"\bi7-(4790k|6700k|7700k?)\b|\bi5-7600k?\b|\bi[79]-(6[89]\d\d[kx]|7[6-9]\d\dxe?)\b",
            ),
            numbered: rule(r"\bcore (ultra|[3579]) |\bu300\b|\bintel (processor )?300t?\b"),
            first_generation: rule(r"\bi[3579]\b"),
        }
    });
    let rules = &*RULES;
    if rules.fast_budget.is_match(name) {
        return Some(false);
    }
    if [&rules.budget, &rules.small_cores, &rules.low_power]
        .iter()
        .any(|rule| rule.is_match(name))
    {
        return Some(true);
    }
    if name.contains("xeon") {
        return rules.old_xeon.is_match(name).then_some(true);
    }
    if let Some(model) = rules.core_i.captures(name) {
        let (number, suffix) = (&model[1], &model[2]);
        // i5-8250U is 8th gen; i5-1135G7 and i3-10100 are 11th and 10th.
        let digits = if number.len() == 5 || number.starts_with('1') {
            2
        } else {
            1
        };
        let generation: u32 = number[..digits].parse().ok()?;
        return Some(match generation {
            0..=7 => !rules.old_but_fast.is_match(name),
            8..=10 => suffix.starts_with(['u', 'y', 't', 'g']),
            _ => false,
        });
    }
    if rules.numbered.is_match(name) {
        return Some(false);
    }
    // "Core(TM) i7 CPU 860": the first generation has no hyphen.
    rules.first_generation.is_match(name).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(cases: &[(&str, u32, bool)]) {
        for (name, cores, weak) in cases {
            assert_eq!(
                weak_for_ticks(&[(*name).to_owned()], Some(*cores)),
                *weak,
                "{name}"
            );
        }
    }

    #[test]
    fn amd_names_say_more_than_the_number_of_cores() {
        check(&[
            ("AMD Phenom(tm) II X6 1090T Processor", 6, true),
            ("AMD FX(tm)-8350 Eight-Core Processor", 8, true),
            ("AMD A10-7850K Radeon R7, 12 Compute Cores 4C+8G", 4, true),
            ("AMD Athlon Silver 3050U with Radeon Graphics", 2, true),
            ("AMD Custom APU 0405", 4, true),
            ("AMD Ryzen 7 1700 Eight-Core Processor", 8, true),
            ("AMD Ryzen 5 2600 Six-Core Processor", 6, true),
            ("AMD Ryzen 5 3500U with Radeon Vega Mobile Gfx", 4, true),
            ("AMD Ryzen 5 PRO 4650U with Radeon Graphics", 6, true),
            ("AMD Ryzen 5 5500U with Radeon Graphics", 6, true),
            ("AMD Ryzen 5 7520U with Radeon Graphics", 4, true),
            ("AMD Ryzen Threadripper 1950X 16-Core Processor", 16, true),
            ("AMD Ryzen 5 3600 6-Core Processor", 6, false),
            ("AMD Ryzen 3 3100 4-Core Processor", 4, false),
            ("AMD Ryzen 5 5500", 6, false),
            ("AMD Ryzen 5 5600U with Radeon Graphics", 6, false),
            ("AMD Ryzen 3 5300G with Radeon Graphics", 4, false),
            ("AMD Ryzen 7 5800X3D 8-Core Processor", 8, false),
            ("AMD Ryzen 7 7800X3D 8-Core Processor", 8, false),
            ("AMD Ryzen 5 7235HS with Radeon Graphics", 4, false),
            ("AMD Ryzen AI 9 HX 370 w/ Radeon 890M", 12, false),
            ("AMD Ryzen Z1 Extreme", 8, false),
            ("AMD Eng Sample: 100-000000061-07_40/30_N", 8, false),
        ]);
    }

    #[test]
    fn apple_m_chips_run_one_thread_fast() {
        // A base M1 has four performance cores; the name decides, not the count.
        check(&[("Apple M1", 8, false), ("Apple M5", 10, false)]);
    }

    #[test]
    fn snapdragon_names_tell_oryon_from_phone_cores() {
        check(&[
            (
                "Snapdragon(R) X Elite - X1E80100 - Qualcomm(R) Oryon(TM) CPU",
                12,
                false,
            ),
            (
                "Snapdragon(R) X 10-core X1P64100 @ 3.40 GHz Qualcomm Oryon CPU",
                10,
                false,
            ),
            ("Snapdragon (TM) 8cx Gen 3 @ 3.0 GHz", 8, true),
            ("Snapdragon(TM) 7c Gen 2 @ 2.55 GHz", 8, true),
            ("Microsoft SQ2 @ 3.15 GHz", 8, true),
        ]);
    }

    #[test]
    fn intel_names_say_more_than_the_number_of_cores() {
        check(&[
            ("Intel(R) N95", 4, true),
            ("Intel(R) Core(TM) i3-N305", 8, true),
            ("Intel(R) Core(TM) 3 N355", 8, true),
            ("Intel(R) Core(TM) 3 304", 5, false),
            ("12th Gen Intel(R) Core(TM) i3-12100", 4, false),
            ("11th Gen Intel(R) Core(TM) i7-1165G7 @ 2.80GHz", 4, false),
            ("Intel(R) Core(TM) i7-7700K CPU @ 4.20GHz", 4, false),
            ("Intel(R) Core(TM) i7-7700HQ CPU @ 2.80GHz", 4, true),
            ("13th Gen Intel(R) CoreT i5-1350P", 12, false),
            ("Intel(R) Core(TM) i3-1005G1 CPU @ 1.20GHz", 2, true),
            ("Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz", 4, true),
            ("Intel(R) Core(TM) i5-9400F CPU @ 2.90GHz", 6, false),
            ("Intel(R) Core(TM) i7 CPU         860  @ 2.80GHz", 4, true),
            ("Intel(R) Xeon(R) CPU E5-2696 v3 @ 2.30GHz", 18, true),
            ("Intel(R) Celeron(R) 7305", 5, true),
            ("Intel(R) Pentium(R) Gold 8505", 5, false),
            ("Intel(R) Pentium(R) Gold G7400", 2, true),
            ("Intel(R) Processor 5Y70 CPU @ 1.10GHz", 2, true),
            ("Pentium(R) Dual-Core CPU       T4200  @ 2.00GHz", 2, true),
            ("Intel Atom(R) x6425RE Processor @ 1.90GHz", 4, true),
            ("Intel(R) Core(TM) i5-L16G7 CPU @ 1.40GHz", 5, true),
            ("Intel(R) Core(TM) Ultra 7 155H", 16, false),
            ("Intel(R) Core(TM) Ultra 9 288V", 8, false),
            // Unknown names fall back to the cores.
            ("Intel(R) Xeon(R) Gold 6154 CPU @ 3.00GHz", 18, false),
            ("Genuine Intel(R) CPU 0000 @ 2.20GHz", 4, true),
        ]);
        assert!(!weak_for_ticks(&[], None));
    }
}
