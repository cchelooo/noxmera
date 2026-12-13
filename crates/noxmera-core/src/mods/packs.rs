//! Whether the instance's Minecraft accepts a resource or data pack, from the
//! formats its `pack.mcmeta` declares. Doubtful files are never reported.
use super::natural_cmp;
use crate::content::ContentKind;
use serde_json::Value;
use std::{cmp::Ordering, path::Path};

/// Major and minor. The minor exists since 1.21.9; before it is 0.
type Format = (u32, u32);
type Range = (Format, Format);

/// First and last release, resource pack format and data pack format (0 = none).
/// From minecraft.wiki/w/Pack_format; checked against `version.json` of 1.20.1,
/// 1.21.1, 26.2 and 26.3. A release missing here is read from its client JAR.
#[rustfmt::skip]
const RELEASES: &[(&str, &str, Format, Format)] = &[
    ("1.6.1", "1.8.9", (1, 0), (0, 0)),
    ("1.9", "1.10.2", (2, 0), (0, 0)),
    ("1.11", "1.12.2", (3, 0), (0, 0)),
    ("1.13", "1.14.4", (4, 0), (4, 0)),
    ("1.15", "1.16.1", (5, 0), (5, 0)),
    ("1.16.2", "1.16.5", (6, 0), (6, 0)),
    ("1.17", "1.17.1", (7, 0), (7, 0)),
    ("1.18", "1.18.1", (8, 0), (8, 0)),
    ("1.18.2", "1.18.2", (8, 0), (9, 0)),
    ("1.19", "1.19.2", (9, 0), (10, 0)),
    ("1.19.3", "1.19.3", (12, 0), (10, 0)),
    ("1.19.4", "1.19.4", (13, 0), (12, 0)),
    ("1.20", "1.20.1", (15, 0), (15, 0)),
    ("1.20.2", "1.20.2", (18, 0), (18, 0)),
    ("1.20.3", "1.20.4", (22, 0), (26, 0)),
    ("1.20.5", "1.20.6", (32, 0), (41, 0)),
    ("1.21", "1.21.1", (34, 0), (48, 0)),
    ("1.21.2", "1.21.3", (42, 0), (57, 0)),
    ("1.21.4", "1.21.4", (46, 0), (61, 0)),
    ("1.21.5", "1.21.5", (55, 0), (71, 0)),
    ("1.21.6", "1.21.6", (63, 0), (80, 0)),
    ("1.21.7", "1.21.8", (64, 0), (81, 0)),
    ("1.21.9", "1.21.10", (69, 0), (88, 0)),
    ("1.21.11", "1.21.11", (75, 0), (94, 1)),
    ("26.1", "26.1.2", (84, 0), (101, 1)),
    ("26.2", "26.2", (88, 0), (107, 1)),
    ("26.3", "26.3", (97, 1), (121, 0)),
    ("26.4", "26.4", (104, 0), (129, 0)),
];
/// 1.20.2 reads `supported_formats`.
const RANGES_SINCE: u32 = 18;

/// What a `pack.mcmeta` declares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Formats {
    main: Option<u32>,
    /// `supported_formats` (1.20.2 to 1.21.8).
    supported: Option<Range>,
    /// `min_format` and `max_format` (since 1.21.9).
    limits: Option<Range>,
    /// Something present could not be understood: judge nothing.
    unclear: bool,
}

/// A pack that the instance's Minecraft does not accept as its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackIssue {
    /// Minecraft does not even list it; otherwise it lists it as incompatible.
    pub hidden: bool,
    /// Releases it was made for ("26.1-26.3", "26.3+"); empty when unknown.
    pub made_for: String,
    /// The instance's release.
    pub minecraft: String,
}

impl Formats {
    /// From the `pack` object of a `pack.mcmeta`.
    pub(super) fn read(pack: &Value) -> Self {
        let mut unclear = false;
        // Absent is `None`; present but not understood leaves the pack unjudged.
        macro_rules! field {
            ($name:literal, $read:expr) => {
                match pack.get($name) {
                    None => None,
                    Some(value) => {
                        let read = $read(value);
                        unclear |= read.is_none();
                        read
                    }
                }
            };
        }
        let main = field!("pack_format", number);
        let supported = field!("supported_formats", supported);
        let minimum = field!("min_format", |value| format(value, 0));
        let maximum = field!("max_format", |value| format(value, u32::MAX));
        unclear |= minimum.is_some() != maximum.is_some();
        Self {
            main,
            supported,
            limits: minimum.zip(maximum),
            unclear,
        }
    }
    /// For the list's Version column.
    pub(super) fn label(&self) -> String {
        match (self.main, self.limits.or(self.supported)) {
            (Some(main), _) => main.to_string(),
            (None, Some(((low, _), (high, _)))) if low == high => low.to_string(),
            (None, Some(((low, _), (high, _)))) => format!("{low}-{high}"),
            (None, None) => String::new(),
        }
    }
    /// The formats a Minecraft of `format` reads; `None` when it finds none,
    /// and then it does not list the pack.
    fn read_by(&self, format: Format, minor_versions: bool) -> Option<Range> {
        if minor_versions && let Some(limits) = self.limits {
            return Some(limits);
        }
        let main = self.main.map(|main| ((main, 0), (main, u32::MAX)));
        match (main, self.supported) {
            // It ignores a range that leaves out the main format.
            (Some(main), Some(range)) if format.0 >= RANGES_SINCE && contains(range, main.0) => {
                Some(range)
            }
            (None, Some(range)) if minor_versions => Some(range),
            (main, _) => main,
        }
    }
    pub(super) fn issue(&self, kind: ContentKind, game: &Game) -> Option<PackIssue> {
        if self.unclear {
            return None;
        }
        let read = self.read_by(game.format, game.format.0 >= minors_since(kind));
        if read.is_some_and(|range| contains(range, game.format)) {
            return None;
        }
        let declared = self
            .limits
            .or(self.supported)
            .or(self.main.map(|main| ((main, 0), (main, u32::MAX))));
        Some(PackIssue {
            hidden: read.is_none(),
            made_for: declared.map_or(String::new(), |range| releases(kind, range)),
            minecraft: game.version.clone(),
        })
    }
}

/// The instance's release and the pack format it expects.
pub(super) struct Game {
    version: String,
    format: Format,
}
impl Game {
    /// `None` when packs are not judged: shaders have no format, releases before
    /// 1.9 do not check it, and snapshots or unknown releases are left alone.
    pub(super) fn find(kind: ContentKind, version: &str, root: &Path) -> Option<Self> {
        if !matches!(kind, ContentKind::ResourcePack | ContentKind::DataPack)
            || version.is_empty()
            || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return None;
        }
        let known = RELEASES.iter().find(|(first, last, ..)| {
            natural_cmp(first, version) != Ordering::Greater
                && natural_cmp(version, last) != Ordering::Greater
        });
        let format = match known {
            Some(row) => pick(kind, row),
            None if natural_cmp(version, "1.21.11") == Ordering::Greater => {
                client_format(kind, version, root)?
            }
            None => return None,
        };
        let checked = if kind == ContentKind::ResourcePack {
            2
        } else {
            4
        };
        (format.0 >= checked).then(|| Self {
            version: version.to_owned(),
            format,
        })
    }
}
/// `pack_version` of the `version.json` inside a downloaded client JAR.
fn client_format(kind: ContentKind, version: &str, root: &Path) -> Option<Format> {
    let path = crate::storage::safe_relative(root, &format!("versions/{version}/{version}.jar"));
    let mut zip = super::archive(&path.ok()?).ok()?;
    let bytes = super::read_entry(&mut zip, "version.json", super::TEXT_LIMIT).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let name = if kind == ContentKind::ResourcePack {
        "resource"
    } else {
        "data"
    };
    let pack = value.get("pack_version")?;
    let part = |suffix: &str| pack.get(format!("{name}{suffix}")).and_then(number);
    Some((
        part("_major").or_else(|| part(""))?,
        part("_minor").unwrap_or(0),
    ))
}

fn pick(kind: ContentKind, row: &(&str, &str, Format, Format)) -> Format {
    if kind == ContentKind::ResourcePack {
        row.2
    } else {
        row.3
    }
}
/// First format with minor versions (1.21.9).
fn minors_since(kind: ContentKind) -> u32 {
    if kind == ContentKind::ResourcePack {
        69
    } else {
        88
    }
}
fn contains(range: Range, format: Format) -> bool {
    range.0 <= format && format <= range.1
}
/// The releases whose format is in `range`, as the user knows them.
fn releases(kind: ContentKind, range: Range) -> String {
    let mut inside = RELEASES
        .iter()
        .filter(|row| contains(range, pick(kind, row)));
    let Some(first) = inside.next() else {
        return String::new();
    };
    let last = inside.next_back().unwrap_or(first);
    let newest = RELEASES.last().map(|row| pick(kind, row));
    if newest.is_some_and(|newest| range.1.0 > newest.0) {
        format!("{}+", first.0)
    } else if first.0 == last.1 {
        first.0.to_owned()
    } else {
        format!("{}-{}", first.0, last.1)
    }
}
fn number(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|value| value.try_into().ok())
}
/// A format as `97`, `[97]` or `[97, 1]`; `minor` when it names none.
fn format(value: &Value, minor: u32) -> Option<Format> {
    match value.as_array().map(Vec::as_slice) {
        None => Some((number(value)?, minor)),
        Some([major]) => Some((number(major)?, minor)),
        Some([major, minor]) => Some((number(major)?, number(minor)?)),
        Some(_) => None,
    }
}
/// `18`, `[18, 34]` or `{"min_inclusive": 18, "max_inclusive": 34}`.
fn supported(value: &Value) -> Option<Range> {
    let (low, high) = if let Some(only) = number(value) {
        (only, only)
    } else if let Some([low, high]) = value.as_array().map(Vec::as_slice) {
        (number(low)?, number(high)?)
    } else {
        (
            number(value.get("min_inclusive")?)?,
            number(value.get("max_inclusive")?)?,
        )
    };
    Some(((low, 0), (high, u32::MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContentKind::{DataPack, ResourcePack, Shader};

    fn issue(kind: ContentKind, minecraft: &str, pack: Value) -> Option<(bool, String)> {
        let game = Game::find(kind, minecraft, Path::new("missing"))?;
        Formats::read(&pack)
            .issue(kind, &game)
            .map(|issue| (issue.hidden, issue.made_for))
    }
    fn found(hidden: bool, made_for: &str) -> Option<(bool, String)> {
        Some((hidden, made_for.to_owned()))
    }

    /// Vanilla Tweaks for 26.1-26.3 in the 1.21.1 of the Noxmera SMP.
    #[test]
    fn a_pack_without_pack_format_is_not_listed_before_1_21_9() {
        let pack = serde_json::json!({"min_format": 84, "max_format": 97, "description": ""});
        assert_eq!(
            issue(ResourcePack, "1.21.1", pack.clone()),
            found(true, "26.1-26.3")
        );
        assert_eq!(issue(ResourcePack, "26.1.1", pack.clone()), None);
        assert_eq!(issue(ResourcePack, "26.3", pack.clone()), None);
        assert_eq!(
            issue(ResourcePack, "26.4", pack.clone()),
            found(false, "26.1-26.3")
        );
        // No format at all.
        let empty = serde_json::json!({"description": ""});
        assert_eq!(
            issue(ResourcePack, "1.21.1", empty.clone()),
            found(true, "")
        );
        assert_eq!(issue(ResourcePack, "26.3", empty), found(true, ""));
    }

    #[test]
    fn a_pack_of_another_release_is_listed_as_incompatible() {
        let pack = serde_json::json!({"pack_format": 34});
        assert_eq!(issue(ResourcePack, "1.21", pack.clone()), None);
        assert_eq!(
            issue(ResourcePack, "1.20.1", pack.clone()),
            found(false, "1.21-1.21.1")
        );
        // The same number means another release in a data pack.
        let data = serde_json::json!({"pack_format": 48});
        assert_eq!(issue(DataPack, "1.21.1", data.clone()), None);
        assert_eq!(issue(DataPack, "26.3", data), found(false, "1.21-1.21.1"));
        let ancient = serde_json::json!({"pack_format": 3});
        assert_eq!(issue(ResourcePack, "1.12.2", ancient.clone()), None);
        assert_eq!(
            issue(ResourcePack, "1.16.5", ancient),
            found(false, "1.11-1.12.2")
        );
    }

    #[test]
    fn supported_ranges_count_in_the_releases_that_read_them() {
        for range in [
            serde_json::json!([15, 46]),
            serde_json::json!({"min_inclusive": 15, "max_inclusive": 46}),
        ] {
            let pack = serde_json::json!({"pack_format": 15, "supported_formats": range});
            assert_eq!(issue(ResourcePack, "1.21.4", pack.clone()), None);
            assert_eq!(
                issue(ResourcePack, "1.21.5", pack.clone()),
                found(false, "1.20-1.21.4")
            );
            // 1.19.4 only reads pack_format.
            assert_eq!(
                issue(ResourcePack, "1.19.4", pack.clone()),
                found(false, "1.20-1.21.4")
            );
            assert_eq!(issue(ResourcePack, "1.20.1", pack), None);
        }
        // Minor versions: a bare maximum covers all of them, [97, 0] only that one.
        let pack =
            |maximum: Value| serde_json::json!({"min_format": [88, 0], "max_format": maximum});
        assert_eq!(issue(ResourcePack, "26.3", pack(97.into())), None);
        assert_eq!(
            issue(ResourcePack, "26.3", pack(serde_json::json!([97, 0]))),
            found(false, "26.2")
        );
        assert_eq!(
            issue(ResourcePack, "26.1", pack(999.into())),
            found(false, "26.2+")
        );
    }

    #[test]
    fn doubtful_packs_and_versions_are_not_judged() {
        let pack = serde_json::json!({"pack_format": 34});
        for version in ["1.8.9", "25w31a", "26.3-rc-1", "", "27.1", "1.21.1-fixture"] {
            assert_eq!(
                issue(ResourcePack, version, pack.clone()),
                None,
                "{version}"
            );
        }
        assert_eq!(issue(DataPack, "1.12.2", pack.clone()), None);
        assert_eq!(issue(Shader, "1.20.1", pack), None);
        for odd in [
            serde_json::json!({"pack_format": "34"}),
            serde_json::json!({"min_format": 84}),
            serde_json::json!({"pack_format": 34, "supported_formats": "all"}),
        ] {
            assert_eq!(issue(ResourcePack, "1.20.1", odd.clone()), None, "{odd}");
        }
    }

    #[test]
    fn an_unknown_release_is_read_from_its_client_jar() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("versions/27.1");
        std::fs::create_dir_all(&folder).unwrap();
        let mut jar = zip::ZipWriter::new(std::fs::File::create(folder.join("27.1.jar")).unwrap());
        jar.start_file("version.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(br#"{"pack_version":{"resource_major":120,"resource_minor":2,"data_major":140,"data_minor":0}}"#)
            .unwrap();
        jar.finish().unwrap();
        let game = Game::find(ResourcePack, "27.1", root.path()).unwrap();
        assert_eq!(game.format, (120, 2));
        let pack = serde_json::json!({"pack_format": 34});
        assert!(
            !Formats::read(&pack)
                .issue(ResourcePack, &game)
                .unwrap()
                .hidden
        );
    }

    #[test]
    fn the_table_is_in_order() {
        for pair in RELEASES.windows(2) {
            assert_eq!(
                natural_cmp(pair[0].1, pair[1].0),
                Ordering::Less,
                "{pair:?}"
            );
            assert!(pair[0].2 <= pair[1].2 && pair[0].3 <= pair[1].3, "{pair:?}");
        }
    }
}
