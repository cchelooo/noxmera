//! Loader ranges are evaluated against the available files, never inferred from filenames.
use std::cmp::Ordering;

#[derive(Clone, Debug)]
pub struct Range {
    pub alternatives: Vec<String>,
    pub maven: bool,
}
impl Range {
    pub fn matches(&self, version: &str) -> Result<bool, String> {
        let mut matched = false;
        for range in &self.alternatives {
            matched |= if self.maven {
                maven(range, version)?
            } else {
                fabric(range, version)?
            };
        }
        Ok(matched)
    }
}
fn numeric(value: &str) -> Result<(Vec<u64>, semver::Prerelease), String> {
    let core = value.split('+').next().unwrap_or(value);
    let (numbers, pre) = core.split_once('-').unwrap_or((core, ""));
    let numbers: Result<Vec<u64>, _> = numbers.split('.').map(str::parse).collect();
    let numbers = numbers.map_err(|_| format!("Versión no comparable con seguridad: {value}"))?;
    if numbers.is_empty() || numbers.len() > 16 {
        return Err("Versión numérica inválida".into());
    }
    Ok((
        numbers,
        semver::Prerelease::new(pre).map_err(|_| format!("Prerelease no compatible: {value}"))?,
    ))
}
fn compare(a: &str, b: &str) -> Result<Ordering, String> {
    // Fabric uses an explicit empty prerelease ("2-") as the lower bound of
    // all prereleases. semver::Prerelease::EMPTY alone means a final release.
    let empty_a = a.split('+').next().is_some_and(|core| core.ends_with('-'));
    let empty_b = b.split('+').next().is_some_and(|core| core.ends_with('-'));
    let (a, ap) = numeric(a)?;
    let (b, bp) = numeric(b)?;
    for i in 0..a.len().max(b.len()) {
        let order = a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0));
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    if empty_a || empty_b {
        return Ok(match (empty_a, empty_b) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => Ordering::Equal,
        });
    }
    Ok(match (ap.is_empty(), bp.is_empty()) {
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => ap.cmp(&bp),
    })
}
fn fabric(range: &str, version: &str) -> Result<bool, String> {
    let mut result = true;
    let range = range.trim();
    if range.is_empty() {
        return Ok(true);
    }
    for term in range.split_whitespace() {
        if term == "*" {
            continue;
        }
        let (op, value) = [">=", "<=", ">", "<", "=", "~", "^"]
            .into_iter()
            .find_map(|op| term.strip_prefix(op).map(|v| (op, v)))
            .unwrap_or(("=", term));
        if value.is_empty() {
            return Err(format!("Rango no compatible: {range}"));
        }
        // Build metadata (after `+`) never takes part in comparisons, wildcards included:
        // `>=2.3.0+26.2.x` is `>=2.3.0`.
        let pieces: Vec<_> = value
            .split('+')
            .next()
            .unwrap_or(value)
            .split('.')
            .collect();
        if pieces.iter().any(|p| matches!(*p, "*" | "x" | "X")) {
            if op != "=" {
                return Err(format!("Comodín con operador no compatible: {range}"));
            }
            let first = pieces
                .iter()
                .position(|p| matches!(*p, "*" | "x" | "X"))
                .unwrap();
            if pieces[first..]
                .iter()
                .any(|p| !matches!(*p, "*" | "x" | "X"))
            {
                return Err("Comodín inválido".into());
            }
            let (actual, _) = numeric(version)?;
            let expected: Result<Vec<u64>, _> =
                pieces[..first].iter().map(|p| p.parse::<u64>()).collect();
            let expected = expected.map_err(|_| "Comodín no numérico")?;
            result &= expected
                .iter()
                .enumerate()
                .all(|(i, v)| actual.get(i).unwrap_or(&0) == v);
            continue;
        }
        if op == "=" {
            result &= match (numeric(version), numeric(value)) {
                (Ok(_), Ok(_)) => compare(version, value)? == Ordering::Equal,
                _ => version == value,
            };
            continue;
        }
        let order = compare(version, value)?;
        result &= match op {
            ">=" => order != Ordering::Less,
            "<=" => order != Ordering::Greater,
            ">" => order == Ordering::Greater,
            "<" => order == Ordering::Less,
            "~" | "^" => {
                let (actual, _) = numeric(version)?;
                let (expected, _) = numeric(value)?;
                order != Ordering::Less
                    && actual[0] == expected[0]
                    && (op == "^" || actual.get(1).unwrap_or(&0) == expected.get(1).unwrap_or(&0))
            }
            _ => unreachable!(),
        };
    }
    Ok(result)
}
fn maven(range: &str, version: &str) -> Result<bool, String> {
    let mut rest = range.trim();
    if rest.is_empty() {
        return Ok(true);
    }
    // A bare Maven version is a recommendation, not a hard restriction.
    if !rest.starts_with(['[', '(']) {
        return Ok(true);
    }
    if !version.chars().all(|c| c.is_ascii_digit() || c == '.')
        || !rest
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | '[' | ']' | '(' | ')' | ',' | ' '))
    {
        return Err(
            "El rango Maven usa calificadores que aún no se pueden comparar con seguridad".into(),
        );
    }
    let mut result = false;
    while !rest.is_empty() {
        let end = rest.find([']', ')']).ok_or("Rango Maven sin cierre")?;
        let part = &rest[..=end];
        let inside = &part[1..end];
        let lower_inclusive = part.starts_with('[');
        let upper_inclusive = part.ends_with(']');
        if let Some((lower, upper)) = inside.split_once(',') {
            let lower = lower.trim();
            let upper = upper.trim();
            let low = if lower.is_empty() {
                true
            } else {
                let c = compare(version, lower)?;
                c == Ordering::Greater || lower_inclusive && c == Ordering::Equal
            };
            let high = if upper.is_empty() {
                true
            } else {
                let c = compare(version, upper)?;
                c == Ordering::Less || upper_inclusive && c == Ordering::Equal
            };
            result |= low && high;
        } else {
            if !lower_inclusive || !upper_inclusive {
                return Err("Rango Maven exacto inválido".into());
            }
            result |= compare(version, inside.trim())? == Ordering::Equal;
        }
        rest = rest[end + 1..].trim();
        if !rest.is_empty() {
            rest = rest.strip_prefix(',').ok_or("Unión Maven inválida")?.trim();
        }
    }
    Ok(result)
}
