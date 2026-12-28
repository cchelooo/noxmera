//! Instance review before playing: reads the enabled mods' own metadata for the
//! instance's loader (multi-loader JARs carry several), including mods bundled
//! inside other JARs, and reports what the loader would refuse: required mods
//! that are missing and declared incompatibilities whose version range clearly
//! matches what is installed. Anything uncertain (an unreadable version, an
//! unknown range syntax) is left out: the review must not raise false alarms.
use super::{TEXT_LIMIT, archive, fabric_json, is_enabled, is_mod, mcmod_entries};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::{Cursor, Read, Seek},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_JARS: usize = 2_000;
const MAX_NESTED_DEPTH: usize = 3;
const MAX_OVERRIDES: u64 = 1024 * 1024;
const NESTED_LIMIT: u64 = 64 * 1024 * 1024;
/// Provided by the game or the loader itself, never by a mod file.
const BUILT_IN: [&str; 12] = [
    "minecraft",
    "java",
    "fabricloader",
    "fabric-loader",
    "quilt_loader",
    "forge",
    "neoforge",
    "fml",
    "javafml",
    "lowcodefml",
    "mixinextras",
    "quilt_base_plugin",
];
/// Mods that register other IDs at runtime, invisible in their metadata
/// (Embeddium answers for Sodium so Iris and add-ons load on NeoForge/Forge).
const VIRTUAL: [(&str, &[&str]); 1] = [("embeddium", &["sodium", "rubidium", "magnesium"])];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    /// `requester` (in `file`) needs `dependency`, which no enabled mod provides.
    Missing {
        requester: String,
        file: String,
        dependency: String,
        version: String,
        /// What the copy of it that is turned off calls itself, if there is one.
        off: Option<String>,
    },
    /// The same mod ID in more than one enabled file (Forge/NeoForge refuse it;
    /// Fabric and Quilt silently pick the newest, so they are not reported).
    Duplicate { id: String, files: Vec<String> },
    /// `requester` (in `file`) does not accept the installed `version` of `dependency`.
    Version {
        requester: String,
        file: String,
        dependency: String,
        /// How the mod that provides `dependency` calls itself.
        name: String,
        version: String,
        /// The range it declares.
        accepted: String,
    },
    /// `first` declares it does not work with the installed `second`.
    Incompatible {
        first: String,
        first_file: String,
        second: String,
        second_file: String,
    },
}

impl Finding {
    /// The files to turn off so that the loader no longer refuses it.
    pub fn files(&self) -> &[String] {
        match self {
            Self::Missing { file, .. } | Self::Version { file, .. } => std::slice::from_ref(file),
            Self::Incompatible { first_file, .. } => std::slice::from_ref(first_file),
            Self::Duplicate { files, .. } => files.get(1..).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Flavor {
    Fabric,
    Quilt,
    LegacyForge,
    Forge,
    NeoForge,
}
impl Flavor {
    pub(super) fn from_loader(loader: &str, minecraft: &str) -> Option<Self> {
        Some(match loader.to_ascii_lowercase().as_str() {
            "fabric" => Self::Fabric,
            "quilt" => Self::Quilt,
            "forge" if legacy_forge_version(minecraft) => Self::LegacyForge,
            "forge" => Self::Forge,
            "neoforge" => Self::NeoForge,
            _ => return None,
        })
    }
    fn fabric_like(self) -> bool {
        matches!(self, Self::Fabric | Self::Quilt)
    }
}

fn legacy_forge_version(minecraft: &str) -> bool {
    minecraft
        .strip_prefix("1.")
        .and_then(|version| version.split(['.', '-']).next())
        .and_then(|minor| minor.parse::<u32>().ok())
        .is_some_and(|minor| minor <= 12)
}

#[derive(Clone, Default, Debug)]
pub(super) struct Declared {
    id: String,
    name: String,
    version: String,
    provides: Vec<String>,
    /// (mod ID, version wording)
    depends: Vec<(String, String)>,
    /// (mod ID, version wording of the broken versions)
    breaks: Vec<(String, String)>,
    /// Mods it works better with, or needs only on a server.
    optional: Vec<String>,
    /// Its author says that it only serves other mods.
    library: bool,
}
/// The mods bundled inside an archive.
#[derive(Default)]
struct Bundled {
    /// Version of each mod ID.
    ids: HashMap<String, String>,
    needs: BTreeSet<String>,
}
/// The badge that Mod Menu reads (`custom.modmenu` in Fabric, `modmenu` in Quilt).
fn is_library(modmenu: Option<&Value>) -> bool {
    let badges = modmenu.and_then(|m| m.get("badges")?.as_array());
    badges.is_some_and(|badges| badges.iter().any(|badge| badge == "library"))
}

fn entry_bytes<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let file = zip.by_name(name).ok()?;
    if file.size() > limit {
        return None;
    }
    // In one go: growing it takes up to three times a big nested JAR.
    let mut bytes = Vec::with_capacity(file.size() as usize);
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// A version as comparable items, like Maven: numbers in order, pre-release
/// words as negative values (so "0.8.0-beta.2" < "0.8.0"), other words such as
/// "neoforge" or "mc1.21" ignored, and build metadata after "+" dropped.
/// "1.21-2.2.32-neoforge" → [1, 21, 2, 2, 32]. `None` without any number.
type Version = Vec<i64>;
/// Marks a "-" group boundary inside a [`Version`].
const GROUP: i64 = -1;

fn parse_version(text: &str) -> Option<Version> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let text = text.split('+').next().unwrap_or(text);
    let mut items = Vec::new();
    // Like Maven, "-" starts a new group: "1.21.1-3.15.6" > "1.21-3.4.4" because
    // the group marker sorts below any number (and above pre-release words).
    for (index, group) in text.split('-').enumerate() {
        if index > 0 {
            items.push(GROUP);
        }
        for token in group.split(['.', '_']).filter(|t| !t.is_empty()) {
            if let Ok(number) = token.parse::<i64>() {
                items.push(number);
                continue;
            }
            // "beta2" / "rc1": the word, then its number.
            let word: String = token
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .collect();
            let rank = match word.to_ascii_lowercase().as_str() {
                "snapshot" => -6,
                "alpha" | "a" => -5,
                "beta" | "b" => -4,
                "milestone" | "m" => -3,
                "rc" | "cr" | "pre" | "preview" => -2,
                _ => continue,
            };
            items.push(rank);
            if let Ok(number) = token[word.len()..].parse::<i64>() {
                items.push(number);
            }
        }
    }
    // A trailing tag ("-neoforge") leaves an empty group: drop it.
    while items.last() == Some(&GROUP) {
        items.pop();
    }
    (items.first().is_some_and(|first| *first >= 0)).then_some(items)
}

/// Missing items count as 0, so a pre-release (negative) sorts before release.
fn compare(a: &Version, b: &Version) -> std::cmp::Ordering {
    for index in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(index).unwrap_or(&0), b.get(index).unwrap_or(&0));
        if x != y {
            return x.cmp(y);
        }
    }
    std::cmp::Ordering::Equal
}

/// Fabric/Quilt predicate: `*`, `>=1.2 <2`, `~1.2`, `^1`, `1.x`, `=1.2`, `1.2`,
/// alternatives joined by " or ". `None` when the syntax is not understood.
fn fabric_matches(spec: &str, version: &Version) -> Option<bool> {
    use std::cmp::Ordering::*;
    let mut any = false;
    for alternative in spec.split(" or ") {
        let mut all = true;
        for part in alternative.split_whitespace() {
            if part == "*" {
                continue;
            }
            let (operator, rest) = ["<=", ">=", "<", ">", "=", "~", "^"]
                .iter()
                .find_map(|op| part.strip_prefix(op).map(|rest| (*op, rest)))
                .unwrap_or(("", part));
            if rest.contains(['x', 'X', '*']) {
                // "1.x" / "1.2.*": equal on the given numbers.
                let prefix: Vec<i64> = rest
                    .split('.')
                    .take_while(|p| !matches!(*p, "x" | "X" | "*"))
                    .map(|p| p.parse().ok())
                    .collect::<Option<_>>()?;
                all &= version.iter().take(prefix.len()).eq(prefix.iter());
                continue;
            }
            let wanted = parse_version(rest)?;
            let order = compare(version, &wanted);
            all &= match operator {
                "<=" => order != Greater,
                ">=" => order != Less,
                "<" => order == Less,
                ">" => order == Greater,
                // "~1.2" → >=1.2 <1.3 ; "~1" → >=1 <2.
                "~" => {
                    let mut upper: Version = wanted.iter().take(2).copied().collect();
                    let last = upper.len() - 1;
                    upper[last] += 1;
                    order != Less && compare(version, &upper) == Less
                }
                "^" => order != Less && compare(version, &vec![wanted[0] + 1]) == Less,
                // "=1.2" and a bare "1.2" mean that exact release.
                _ => order == Equal,
            };
        }
        any |= all;
    }
    Some(any)
}

/// Compare a declared version using the same Fabric rules as the JAR review.
pub fn fabric_version_matches(spec: &str, version: &str) -> Option<bool> {
    fabric_matches(spec, &parse_version(version)?)
}

/// Maven range used by Forge/NeoForge: `[1,2)`, `(,4.5]`, `[8,)`, `[1.0]`,
/// several joined by commas. A bare version is only a recommendation (matches).
/// `None` when it is badly written, like `[1.0]]` or `[1,2`.
fn maven_matches(spec: &str, version: &Version) -> Option<bool> {
    use std::cmp::Ordering::*;
    let spec = spec.trim();
    if spec.is_empty() || spec == "*" || !spec.starts_with(['[', '(']) {
        return Some(true);
    }
    let mut ranges = Vec::new();
    let mut current = String::new();
    for character in spec.chars() {
        current.push(character);
        if matches!(character, ']' | ')') {
            ranges.push(std::mem::take(&mut current));
        }
    }
    if !current.trim_matches([',', ' ']).is_empty() {
        return None;
    }
    let mut any = false;
    for range in ranges {
        let range = range.trim_start_matches([',', ' ']);
        let open_low = range.starts_with('(');
        let open_high = range.ends_with(')');
        let inner = range.strip_prefix(['[', '('])?.strip_suffix([']', ')'])?;
        let (low, high) = match inner.split_once(',') {
            Some((low, high)) => (low.trim(), high.trim()),
            None => (inner.trim(), inner.trim()),
        };
        let mut inside = true;
        if !low.is_empty() {
            let order = compare(version, &parse_version(low)?);
            inside &= if open_low {
                order == Greater
            } else {
                order != Less
            };
        }
        if !high.is_empty() {
            let order = compare(version, &parse_version(high)?);
            inside &= if open_high {
                order == Less
            } else {
                order != Greater
            };
        }
        any |= inside;
    }
    Some(any)
}

fn version_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" or "),
        _ => "*".into(),
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn fabric(value: &Value) -> Declared {
    let pairs = |key: &str| -> Vec<(String, String)> {
        value
            .get(key)
            .and_then(Value::as_object)
            .map(|items| {
                items
                    .iter()
                    .map(|(id, v)| (id.clone(), version_text(v)))
                    .collect()
            })
            .unwrap_or_default()
    };
    Declared {
        id: text(value, "id"),
        name: text(value, "name"),
        version: text(value, "version"),
        provides: value
            .get("provides")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        depends: pairs("depends"),
        breaks: pairs("breaks"),
        optional: ["recommends", "suggests"]
            .into_iter()
            .flat_map(pairs)
            .map(|(id, _)| id)
            .collect(),
        library: is_library(value.get("custom").and_then(|c| c.get("modmenu"))),
    }
}

/// Quilt dependency entries are a string or `{ "id", "versions", "optional" }`.
fn quilt_entries(value: Option<&Value>, keep_optional: bool) -> Vec<(String, String)> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| match item {
                    Value::String(id) => Some((id.clone(), "*".into())),
                    Value::Object(map)
                        if keep_optional
                            || !map
                                .get("optional")
                                .and_then(Value::as_bool)
                                .unwrap_or(false) =>
                    {
                        let id = map.get("id")?.as_str()?.to_owned();
                        Some((id, map.get("versions").map_or("*".into(), version_text)))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn quilt(value: &Value) -> Declared {
    let loader = value.get("quilt_loader").cloned().unwrap_or_default();
    Declared {
        id: text(&loader, "id"),
        name: loader
            .get("metadata")
            .map(|m| text(m, "name"))
            .unwrap_or_default(),
        version: text(&loader, "version"),
        provides: quilt_entries(loader.get("provides"), true)
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
        depends: quilt_entries(loader.get("depends"), false),
        breaks: quilt_entries(loader.get("breaks"), true),
        // With the required ones, which are used all the same.
        optional: quilt_entries(loader.get("depends"), true)
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
        library: is_library(value.get("modmenu")),
    }
}

/// Forge/NeoForge `mods.toml`: every `[[mods]]` with its dependency table.
/// `${file.jarVersion}` versions come from the manifest.
fn forge(text: &str, manifest_version: &str) -> Vec<Declared> {
    let Ok(value) = toml::from_str::<toml::Value>(text) else {
        return vec![];
    };
    let dependencies = value.get("dependencies").and_then(toml::Value::as_table);
    let mut declared = Vec::new();
    for item in value
        .get("mods")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = item.get("modId").and_then(toml::Value::as_str) else {
            continue;
        };
        let raw = item
            .get("version")
            .and_then(toml::Value::as_str)
            .unwrap_or_default();
        let mut mod_ = Declared {
            id: id.to_owned(),
            name: item
                .get("displayName")
                .and_then(toml::Value::as_str)
                .unwrap_or(id)
                .to_owned(),
            version: if raw.contains("${") {
                manifest_version.to_owned()
            } else {
                raw.to_owned()
            },
            ..Default::default()
        };
        let list = dependencies
            .and_then(|table| table.get(id))
            .and_then(toml::Value::as_array);
        for dependency in list.into_iter().flatten() {
            let Some(other) = dependency.get("modId").and_then(toml::Value::as_str) else {
                continue;
            };
            // A server-only requirement does not stop the client.
            let side = dependency.get("side").and_then(toml::Value::as_str);
            if side.is_some_and(|side| side.eq_ignore_ascii_case("SERVER")) {
                mod_.optional.push(other.to_owned());
                continue;
            }
            let kind = dependency
                .get("type")
                .and_then(toml::Value::as_str)
                .map(str::to_ascii_lowercase);
            let mandatory = dependency.get("mandatory").and_then(toml::Value::as_bool);
            let range = dependency
                .get("versionRange")
                .and_then(toml::Value::as_str)
                .unwrap_or("*")
                .to_owned();
            match (kind.as_deref(), mandatory) {
                (Some("required"), _) | (None, Some(true)) => {
                    mod_.depends.push((other.to_owned(), range))
                }
                (Some("incompatible"), _) => mod_.breaks.push((other.to_owned(), range)),
                _ => mod_.optional.push(other.to_owned()),
            }
        }
        declared.push(mod_);
    }
    declared
}

fn legacy_forge<R: Read + Seek>(zip: &mut zip::ZipArchive<R>) -> Vec<Declared> {
    let Some(metadata) = entry_bytes(zip, "mcmod.info", TEXT_LIMIT)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Vec::new();
    };
    // Dependencies usually live in @Mod annotations. mcmod.info alone cannot
    // establish which requirements the loader enforces.
    mcmod_entries(&metadata)
        .iter()
        .filter_map(|item| {
            let id = item.get("modid")?.as_str()?;
            (!id.is_empty()).then(|| Declared {
                id: id.to_owned(),
                name: text(item, "name"),
                version: text(item, "version"),
                ..Default::default()
            })
        })
        .collect()
}

/// Mods one archive declares for `flavor`; what its bundled JARs bring goes to `bundled`.
fn read_archive<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    flavor: Flavor,
    depth: usize,
    bundled: &mut Bundled,
) -> Vec<Declared> {
    if flavor == Flavor::LegacyForge {
        return legacy_forge(zip);
    }
    let mut declared = Vec::new();
    let mut nested = Vec::new();
    let fabric_meta = |zip: &mut zip::ZipArchive<R>| {
        entry_bytes(zip, "fabric.mod.json", TEXT_LIMIT).and_then(|b| fabric_json::parse(&b).ok())
    };
    if flavor.fabric_like() {
        let quilt_meta = (flavor == Flavor::Quilt)
            .then(|| entry_bytes(zip, "quilt.mod.json", TEXT_LIMIT))
            .flatten()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if let Some(value) = quilt_meta {
            let jars = value.get("quilt_loader").and_then(|l| l.get("jars"));
            nested.extend(
                jars.and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
            declared.push(quilt(&value));
        } else if let Some(value) = fabric_meta(zip) {
            for jar in value
                .get("jars")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(file) = jar.get("file").and_then(Value::as_str) {
                    nested.push(file.to_owned());
                }
            }
            declared.push(fabric(&value));
        }
    } else {
        let names: &[&str] = if flavor == Flavor::NeoForge {
            &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"]
        } else {
            &["META-INF/mods.toml"]
        };
        let manifest = entry_bytes(zip, "META-INF/MANIFEST.MF", TEXT_LIMIT)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let version =
            super::manifest_attribute(&manifest, "Implementation-Version").unwrap_or_default();
        for name in names {
            if let Some(bytes) = entry_bytes(zip, name, TEXT_LIMIT)
                && let Ok(text) = std::str::from_utf8(&bytes)
            {
                declared.extend(forge(text, &version));
                break;
            }
        }
        // A JAR that only wraps its mod (Sinytra Connector, whose `connectormod` others
        // require): Forge loads the embedded JAR as if it were this one.
        if declared.is_empty()
            && depth < MAX_NESTED_DEPTH
            && let Some(path) = super::embedded_mod(&manifest)
            && let Some(bytes) = entry_bytes(zip, &path, NESTED_LIMIT)
            && let Ok(mut inner) = zip::ZipArchive::new(Cursor::new(bytes))
        {
            declared.extend(read_archive(&mut inner, flavor, depth + 1, bundled));
        }
        if let Some(bytes) = entry_bytes(zip, "META-INF/jarjar/metadata.json", TEXT_LIMIT)
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        {
            for jar in value
                .get("jars")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(path) = jar.get("path").and_then(Value::as_str) {
                    nested.push(path.to_owned());
                }
            }
        }
    }
    if depth < MAX_NESTED_DEPTH {
        for path in nested.into_iter().take(256) {
            let Some(bytes) = entry_bytes(zip, &path, NESTED_LIMIT) else {
                continue;
            };
            let Ok(mut inner) = zip::ZipArchive::new(Cursor::new(bytes)) else {
                continue;
            };
            for module in read_archive(&mut inner, flavor, depth + 1, bundled) {
                let needs = module.depends.iter().map(|(id, _)| id.clone());
                bundled.needs.extend(needs);
                for id in std::iter::once(&module.id).chain(&module.provides) {
                    bundled
                        .ids
                        .entry(id.clone())
                        .or_insert_with(|| module.version.clone());
                }
            }
        }
    }
    declared
}

fn name_of(declared: &Declared) -> String {
    if declared.name.trim().is_empty() {
        declared.id.clone()
    } else {
        declared.name.clone()
    }
}

/// Does the installed `version` fall in the broken range `spec`? `false` when
/// either cannot be read: an uncertain incompatibility is not reported.
fn breaks_installed(flavor: Flavor, spec: &str, version: &str) -> bool {
    let Some(installed) = parse_version(version) else {
        return spec.trim() == "*" && flavor.fabric_like();
    };
    let result = if flavor.fabric_like() {
        fabric_matches(spec, &installed)
    } else {
        maven_matches(spec, &installed)
    };
    result.unwrap_or(false)
}

/// One mods-folder archive and what it declares for the loader.
pub(super) struct Jar {
    name: String,
    declared: Vec<Declared>,
    /// About to be added or enabled (not yet active in the folder).
    incoming: bool,
}

/// Enabled mod archives of `folder`, sorted by name.
fn enabled_mods(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut mods = all_mods(folder);
    mods.retain(|(name, _)| is_enabled(name));
    mods.truncate(MAX_JARS);
    mods
}
/// A mod of the instance that the player has turned off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnedOff {
    pub file: String,
    pub name: String,
    pub version: String,
    /// The mod IDs that it brings, without those of the mods inside it.
    pub ids: Vec<String>,
}
impl TurnedOff {
    /// The name of its file once it is turned on.
    pub(crate) fn on(&self) -> &str {
        let end = self.file.len().saturating_sub(".disabled".len());
        self.file.get(..end).unwrap_or(&self.file)
    }
    /// Whether it is a newer version than `other`.
    pub(crate) fn newer(&self, other: &Self) -> bool {
        compare_versions(&self.version, &other.version) == Some(std::cmp::Ordering::Greater)
    }
}
pub(super) fn turned_off(folder: &Path, reader: &mut JarReader) -> Vec<TurnedOff> {
    let mut mods = all_mods(folder);
    mods.retain(|(name, _)| !is_enabled(name));
    let read = mods.into_iter().filter_map(|(file, path)| {
        let contents = reader.contents(&path)?;
        let own = contents.declared.first()?;
        Some(TurnedOff {
            file,
            name: name_of(own),
            version: own.version.clone(),
            ids: contents.own_ids().map(str::to_owned).collect(),
        })
    });
    read.collect()
}
/// Mod archives of `folder`, the disabled ones too, sorted by name.
fn all_mods(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .into_string()
                .ok()
                .map(|name| (name, entry.path()))
        })
        .filter(|(name, path)| is_mod(name) && path.is_file())
        .take(MAX_JARS * 2)
        .collect();
    entries.sort();
    entries
}

/// One version of a mod ID that is available, and the mods-folder file bringing it
/// (empty for the game and the loader).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Available {
    version: String,
    file: String,
}
/// Every version of each mod ID: several JARs can bundle the same library, and the
/// loader keeps one of them.
type Provided = HashMap<String, Vec<Available>>;

/// What one archive declares, and the mods bundled inside it (ID, version).
struct Contents {
    declared: Vec<Declared>,
    bundled: Vec<(String, String)>,
    /// What the bundled mods need.
    bundled_needs: BTreeSet<String>,
}
impl Contents {
    /// The mod IDs of the archive itself.
    fn own_ids(&self) -> impl Iterator<Item = &str> {
        self.declared.iter().flat_map(|mod_| {
            let aliases = VIRTUAL.iter().find(|(id, _)| *id == mod_.id);
            let aliases = aliases.map_or(&[][..], |(_, aliases)| *aliases);
            std::iter::once(mod_.id.as_str())
                .chain(mod_.provides.iter().map(String::as_str))
                .chain(aliases.iter().copied())
        })
    }
    /// Every mod ID that is there because of this archive.
    fn ids(&self) -> impl Iterator<Item = &str> {
        let bundled = self.bundled.iter().map(|(id, _)| id.as_str());
        self.own_ids().chain(bundled)
    }
    /// It carries a copy of `other`: it uses it, though it does not say so (Mod Menu and
    /// Text Placeholder API). What both carry inside says nothing.
    fn carries(&self, other: &Contents) -> bool {
        let mut own = other.own_ids();
        own.any(|id| self.bundled.iter().any(|(bundled, _)| bundled == id))
    }
    fn requires(&self, ids: &HashSet<&str>) -> bool {
        let mut required = self.declared.iter().flat_map(|mod_| &mod_.depends);
        required.any(|(id, _)| ids.contains(id.as_str()))
    }
    /// It requires one of `ids`, or does something with it when it is there.
    fn uses(&self, ids: &HashSet<&str>) -> bool {
        let mut optional = self.declared.iter().flat_map(|mod_| &mod_.optional);
        self.requires(ids)
            || optional.any(|id| ids.contains(id.as_str()))
            || self
                .bundled_needs
                .iter()
                .any(|id| ids.contains(id.as_str()))
    }
}
type Stamp = (u64, Option<std::time::SystemTime>);

/// Reads archives in full, each once: trying several versions of a mod checks the
/// same folder again and again. Dropped with the operation, so nothing stays in memory.
pub(crate) struct JarReader {
    flavor: Flavor,
    seen: HashMap<PathBuf, (Stamp, Option<Arc<Contents>>)>,
}
impl JarReader {
    pub(super) fn new(flavor: Flavor) -> Self {
        Self {
            flavor,
            seen: HashMap::new(),
        }
    }
    fn contents(&mut self, path: &Path) -> Option<Arc<Contents>> {
        let metadata = std::fs::metadata(path).ok()?;
        let stamp = (metadata.len(), metadata.modified().ok());
        if let Some((known, contents)) = self.seen.get(path)
            && *known == stamp
        {
            return contents.clone();
        }
        let contents = archive(path).ok().map(|mut zip| {
            let mut bundled = Bundled::default();
            let declared = read_archive(&mut zip, self.flavor, 0, &mut bundled);
            Arc::new(Contents {
                declared,
                bundled: bundled.ids.into_iter().collect(),
                bundled_needs: bundled.needs,
            })
        });
        self.seen.insert(path.to_owned(), (stamp, contents.clone()));
        contents
    }
}

/// Reads each archive (unreadable ones are skipped) and every mod ID available,
/// bundled modules included.
fn read_jars(entries: Vec<(String, PathBuf)>, reader: &mut JarReader) -> (Vec<Jar>, Provided) {
    let mut provided: Provided = BUILT_IN
        .iter()
        .map(|id| ((*id).to_owned(), vec![]))
        .collect();
    let mut jars = Vec::new();
    for (name, path) in entries {
        let Some(contents) = reader.contents(&path) else {
            continue;
        };
        let own = contents.declared.iter().flat_map(|mod_| {
            let aliases = VIRTUAL.iter().find(|(id, _)| *id == mod_.id);
            let aliases = aliases.map_or(&[][..], |(_, aliases)| *aliases);
            std::iter::once(&mod_.id)
                .chain(&mod_.provides)
                .map(|id| (id.clone(), mod_.version.clone()))
                .chain(aliases.iter().map(|id| ((*id).to_owned(), String::new())))
        });
        for (id, version) in own.chain(contents.bundled.iter().cloned()) {
            // The loader has its own copy, of a version that is not known here: an older
            // one bundled in a mod (MixinExtras) says nothing.
            if BUILT_IN.contains(&id.as_str()) {
                continue;
            }
            provided.entry(id).or_default().push(Available {
                version,
                file: name.clone(),
            });
        }
        jars.push(Jar {
            name,
            declared: contents.declared.clone(),
            incoming: false,
        });
    }
    (jars, provided)
}

fn by_id(jars: &[Jar]) -> HashMap<&str, (&Jar, &Declared)> {
    jars.iter()
        .flat_map(|jar| jar.declared.iter().map(move |m| (m.id.as_str(), (jar, m))))
        .collect()
}

/// What `mod_` (in `jar`) declares broken among the other archives, with whether
/// an incoming archive takes part.
fn broken_by(
    flavor: Flavor,
    by_id: &HashMap<&str, (&Jar, &Declared)>,
    jar: &Jar,
    mod_: &Declared,
) -> Vec<(Finding, bool)> {
    let mut result = Vec::new();
    for (other, spec) in &mod_.breaks {
        if let Some((other_jar, other_mod)) = by_id.get(other.as_str())
            && !std::ptr::eq(*other_jar, jar)
            && breaks_installed(flavor, spec, &other_mod.version)
            // Mods that adjust loading at runtime (Embeddium) are not judged here.
            && !VIRTUAL.iter().any(|(id, _)| id == other)
        {
            result.push((
                Finding::Incompatible {
                    first: name_of(mod_),
                    first_file: jar.name.clone(),
                    second: name_of(other_mod),
                    second_file: other_jar.name.clone(),
                },
                jar.incoming || other_jar.incoming,
            ));
        }
    }
    result
}

/// Every mod ID that the enabled mods of `folder` bring, also inside other JARs.
pub fn provided_ids(folder: &Path, loader: &str, minecraft: &str) -> HashSet<String> {
    let Some(flavor) = Flavor::from_loader(loader, minecraft) else {
        return HashSet::new();
    };
    let (_, provided) = read_jars(enabled_mods(folder), &mut JarReader::new(flavor));
    let brought = provided.into_iter().filter(|(_, from)| !from.is_empty());
    brought.map(|(id, _)| id).collect()
}

/// Review the enabled mods of `folder` for the instance's loader and Minecraft version.
pub fn review(folder: &Path, loader: &str, minecraft: &str) -> Vec<Finding> {
    let Some(flavor) = Flavor::from_loader(loader, minecraft) else {
        return vec![];
    };
    let mut reader = JarReader::new(flavor);
    let (jars, provided) = read_jars(enabled_mods(folder), &mut reader);
    let mut findings = Vec::new();
    if !flavor.fabric_like() {
        let mut owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for jar in &jars {
            for mod_ in jar.declared.iter().filter(|m| !m.id.is_empty()) {
                let files = owners.entry(&mod_.id).or_default();
                if !files.contains(&jar.name.as_str()) {
                    files.push(&jar.name);
                }
            }
        }
        for (id, files) in owners.into_iter().filter(|(_, files)| files.len() > 1) {
            findings.push(Finding::Duplicate {
                id: id.to_owned(),
                files: files.into_iter().map(str::to_owned).collect(),
            });
        }
    }
    let by_id = by_id(&jars);
    let overridden = Overrides::read(folder, flavor);
    let mut reported = HashSet::new();
    for jar in &jars {
        for mod_ in &jar.declared {
            for (dependency, version) in &mod_.depends {
                if overridden.covers(&mod_.id, dependency) {
                    continue;
                }
                match refusal(flavor, version, provided.get(dependency)) {
                    None => {}
                    // One download solves it for every mod that needs it.
                    Some(Refusal::Missing) if !reported.insert(dependency.clone()) => {}
                    Some(Refusal::Missing) => findings.push(Finding::Missing {
                        requester: name_of(mod_),
                        file: jar.name.clone(),
                        dependency: dependency.clone(),
                        version: version.clone(),
                        off: None,
                    }),
                    Some(Refusal::Version(present)) => findings.push(Finding::Version {
                        requester: name_of(mod_),
                        file: jar.name.clone(),
                        dependency: dependency.clone(),
                        name: by_id
                            .get(dependency.as_str())
                            .map_or_else(|| dependency.clone(), |(_, other)| name_of(other)),
                        version: present.version.clone(),
                        accepted: version.clone(),
                    }),
                }
            }
            findings.extend(
                broken_by(flavor, &by_id, jar, mod_)
                    .into_iter()
                    .map(|(finding, _)| finding),
            );
        }
    }
    if !reported.is_empty() {
        let copies = turned_off(folder, &mut reader);
        for finding in &mut findings {
            if let Finding::Missing {
                dependency, off, ..
            } = finding
            {
                let mut copies = copies.iter();
                let copy = copies.find(|copy| copy.ids.contains(dependency));
                *off = copy.map(|copy| copy.name.clone());
            }
        }
    }
    findings
}

/// A mod that only the ones that leave needed.
pub(super) struct Unneeded {
    pub file: String,
    pub name: String,
    pub version: String,
    /// Its author says that it only serves other mods.
    pub library: bool,
    /// Other unneeded ones that need it.
    pub needed_by: Vec<String>,
}
/// The mods that `leaving` needed and no other uses, not even an optional use or a
/// disabled mod, and then the ones that only those needed. `keep` leaves one out, with
/// everything it needs.
pub(super) fn unneeded(
    folder: &Path,
    leaving: &[String],
    reader: &mut JarReader,
    mut keep: impl FnMut(&Unneeded) -> bool,
) -> Vec<Unneeded> {
    let jars: Vec<_> = all_mods(folder)
        .into_iter()
        .filter_map(|(name, path)| Some((name, reader.contents(&path)?)))
        .collect();
    let (mut gone, mut left): (Vec<_>, Vec<_>) =
        jars.iter().partition(|(name, _)| leaving.contains(name));
    let mut found: Vec<Unneeded> = vec![];
    let mut kept: HashSet<&str> = HashSet::new();
    loop {
        let next = left.iter().position(|(name, contents)| {
            let Some(mod_) = contents.declared.first() else {
                return false;
            };
            let ids = contents.ids().collect();
            let needed = |other: &Contents| other.requires(&ids) || other.carries(contents);
            if kept.contains(name.as_str())
                || !gone.iter().any(|(_, other)| needed(other))
                || left
                    .iter()
                    .any(|(other, user)| other != name && (user.uses(&ids) || needed(user)))
            {
                return false;
            }
            let needing = gone.iter().filter(|(_, other)| needed(other));
            let item = Unneeded {
                file: name.clone(),
                name: name_of(mod_),
                version: mod_.version.clone(),
                library: contents.declared.iter().all(|mod_| mod_.library),
                needed_by: needing
                    .map(|(name, _)| name.clone())
                    .filter(|name| !leaving.contains(name))
                    .collect(),
            };
            if keep(&item) {
                kept.insert(name);
                return false;
            }
            found.push(item);
            true
        });
        let Some(next) = next else {
            return found;
        };
        gone.push(left.remove(next));
    }
}
/// Whether an enabled mod that stays requires something that `leaving` brings. Reads
/// little, and mostly from memory: a yes still has to be checked in full.
pub(super) fn may_need(folder: &Path, leaving: &[String], reader: &mut JarReader) -> bool {
    let brought: Vec<_> = leaving
        .iter()
        .filter_map(|name| reader.contents(&folder.join(name)))
        .collect();
    let ids: HashSet<&str> = brought.iter().flat_map(|contents| contents.ids()).collect();
    let flavor = reader.flavor;
    enabled_mods(folder).iter().any(|(name, path)| {
        let declared = || super::jar_cache::read(path, Some(flavor))?.1;
        !leaving.contains(name)
            && declared().is_some_and(|declared| {
                let mut required = declared.iter().flat_map(|mod_| &mod_.depends);
                required.any(|(id, _)| ids.contains(id.as_str()))
            })
    })
}

impl Jar {
    /// Top-level mods of an open archive, for the check before adding or enabling
    /// mods. Bundled JARs are not read: incompatibilities are only judged between
    /// top-level mods.
    pub(super) fn read<R: Read + Seek>(
        name: String,
        zip: &mut zip::ZipArchive<R>,
        flavor: Flavor,
        incoming: bool,
    ) -> Self {
        Self::from_declared(name, Self::declared(zip, flavor), incoming)
    }
    /// What [`Jar::read`] keeps of an archive, for caching between checks.
    pub(super) fn declared<R: Read + Seek>(
        zip: &mut zip::ZipArchive<R>,
        flavor: Flavor,
    ) -> Vec<Declared> {
        read_archive(zip, flavor, MAX_NESTED_DEPTH, &mut Bundled::default())
    }
    pub(super) fn from_declared(name: String, declared: Vec<Declared>, incoming: bool) -> Self {
        Self {
            name,
            declared,
            incoming,
        }
    }
}

/// A mod that a change of the mods folder would stop working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The mod that would not load, its version and its file.
    pub name: String,
    pub version: String,
    pub file: String,
    pub trouble: Trouble,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Nothing would provide `id` any more; `file` did.
    Without { id: String, file: String },
    /// Nothing provides `id`, and nothing did.
    Missing { id: String },
    /// It does not accept the version of `id` there would be, in `file`.
    Version {
        id: String,
        name: String,
        version: String,
        file: String,
        /// The range it declares.
        accepted: String,
    },
    /// It declares that it does not work with this other mod.
    Conflict {
        name: String,
        version: String,
        file: String,
    },
}
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = &self.name;
        match &self.trouble {
            Trouble::Without { id, .. } => write!(f, "{name} se quedaría sin {id}"),
            Trouble::Missing { id } => write!(f, "{name} necesita {id}, que no está instalado"),
            Trouble::Version { id, version, .. } => write!(f, "{name} no admite {id} {version}"),
            Trouble::Conflict {
                name: other,
                version,
                ..
            } => {
                let other = format!("{other} {version}");
                write!(f, "{name} declara que no funciona con {}", other.trim_end())
            }
        }
    }
}

/// The problems there would be after a change.
#[derive(Debug, Default)]
pub(super) struct Judged {
    /// The change causes them.
    pub new: Vec<Problem>,
    /// They were there before, and the change does not solve them.
    pub already: Vec<Problem>,
}

/// What would stop working if `leaving` left `folder` and `incoming` (name, path)
/// joined it, that works today: a requirement nobody covers any more, a version out
/// of the declared range, or a new incompatibility. Bundled JARs count. Uncertain
/// cases pass, as in [`review`].
/// `needs`: whether what the incoming files themselves require is judged. An undo
/// brings back what was there before the change (its needs were met, or not, before
/// it), and the player can choose to install without dependencies.
pub(super) fn problems(
    folder: &Path,
    leaving: &[String],
    incoming: &[(String, PathBuf)],
    needs: bool,
    reader: &mut JarReader,
) -> Judged {
    let flavor = reader.flavor;
    let before = enabled_mods(folder);
    let mut after: Vec<_> = before
        .iter()
        .filter(|(name, _)| !leaving.contains(name))
        .cloned()
        .collect();
    after.extend(incoming.iter().cloned());
    let (old_jars, old) = read_jars(before, reader);
    let (mut jars, new) = read_jars(after, reader);
    for jar in &mut jars {
        jar.incoming = incoming.iter().any(|(name, _)| *name == jar.name);
    }
    let by_id = by_id(&jars);
    let overridden = Overrides::read(folder, flavor);
    let mut found = Judged::default();
    for jar in jars.iter().filter(|jar| needs || !jar.incoming) {
        for mod_ in &jar.declared {
            for (id, spec) in &mod_.depends {
                if overridden.covers(&mod_.id, id) {
                    continue;
                }
                let Some(refusal) = refusal(flavor, spec, new.get(id)) else {
                    continue;
                };
                let previous = old.get(id);
                let (list, trouble) = match (refusal, previous) {
                    (Refusal::Missing, Some(previous)) => (
                        &mut found.new,
                        Trouble::Without {
                            id: id.clone(),
                            file: previous
                                .first()
                                .map_or_else(String::new, |p| p.file.clone()),
                        },
                    ),
                    (Refusal::Missing, None) => (
                        if jar.incoming {
                            &mut found.new
                        } else {
                            &mut found.already
                        },
                        Trouble::Missing { id: id.clone() },
                    ),
                    (Refusal::Version(refused), previous) => {
                        let worked = previous.is_some_and(|old| {
                            old.iter().any(|v| accepts(flavor, spec, v) == Some(true))
                        });
                        let list = if jar.incoming || worked {
                            &mut found.new
                        } else if refusal_before(flavor, spec, previous) {
                            &mut found.already
                        } else {
                            // Nobody knows whether it worked.
                            continue;
                        };
                        let trouble = Trouble::Version {
                            id: id.clone(),
                            name: by_id
                                .get(id.as_str())
                                .map_or_else(|| id.clone(), |(_, other)| name_of(other)),
                            version: refused.version.clone(),
                            file: refused.file.clone(),
                            accepted: spec.clone(),
                        };
                        (list, trouble)
                    }
                };
                list.push(Problem {
                    name: name_of(mod_),
                    version: mod_.version.clone(),
                    file: jar.name.clone(),
                    trouble,
                });
            }
        }
    }
    let known: Vec<_> = broken_pairs(flavor, &old_jars)
        .into_iter()
        .map(|(problem, _)| problem)
        .collect();
    for (problem, incoming) in broken_pairs(flavor, &jars) {
        // One that is already there does not stop the change, unless a new file
        // takes part: the loader's answer to the change is still a refusal.
        if incoming || !known.contains(&problem) {
            found.new.push(problem);
        } else {
            found.already.push(problem);
        }
    }
    found
}

/// Whether the loader takes `available` for the range `spec`; `None` when unreadable.
fn accepts(flavor: Flavor, spec: &str, available: &Available) -> Option<bool> {
    let version = parse_version(&available.version)?;
    if flavor.fabric_like() {
        fabric_matches(spec, &version)
    } else {
        maven_matches(spec, &version)
    }
}
/// Whether a version called `name` by its publisher (`1.8.4F`) is in the range `spec`.
/// `None` when the name does not say, as with the game's version beside it
/// (`mc1.21.1-0.8.15`). Only a hint: the JAR has the last word.
pub(crate) fn named_in_range(fabric_like: bool, spec: &str, name: &str) -> Option<bool> {
    let name = name.split('+').next()?;
    let mut numbers = name
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .map(|part| part.trim_matches('.'))
        .filter(|part| part.contains('.'));
    let version = parse_version(numbers.next()?)?;
    if numbers.next().is_some() {
        return None;
    }
    if fabric_like {
        fabric_matches(spec, &version)
    } else {
        maven_matches(spec, &version)
    }
}
/// Why a requirement is not met.
enum Refusal<'a> {
    Missing,
    /// None of the available versions is accepted; the first one.
    Version(&'a Available),
}
/// `None` when it is met, or when a version or range cannot be read.
fn refusal<'a>(
    flavor: Flavor,
    spec: &str,
    available: Option<&'a Vec<Available>>,
) -> Option<Refusal<'a>> {
    let Some(versions) = available else {
        return Some(Refusal::Missing);
    };
    let refused = |v| accepts(flavor, spec, v) == Some(false);
    (!versions.is_empty() && versions.iter().all(refused)).then(|| Refusal::Version(&versions[0]))
}
fn refusal_before(flavor: Flavor, spec: &str, previous: Option<&Vec<Available>>) -> bool {
    refusal(flavor, spec, previous).is_some()
}

/// Requirements that the player changed by hand in Fabric's own file, which the loader
/// reads instead of what the mods declare.
#[derive(Default)]
struct Overrides(serde_json::Map<String, Value>);
impl Overrides {
    fn read(mods: &Path, flavor: Flavor) -> Self {
        let read = || {
            let file = mods
                .parent()?
                .join("config/fabric_loader_dependencies.json");
            let small = std::fs::metadata(&file).ok()?.len() <= MAX_OVERRIDES;
            let bytes = std::fs::read(file).ok().filter(|_| small)?;
            let mut value: Value = serde_json::from_slice(&bytes).ok()?;
            match value.get_mut("overrides")?.take() {
                Value::Object(mods) => Some(Self(mods)),
                _ => None,
            }
        };
        let used = flavor.fabric_like();
        used.then(read).flatten().unwrap_or_default()
    }
    /// What `mod_` says about `dependency` is not what counts.
    fn covers(&self, mod_: &str, dependency: &str) -> bool {
        self.0.get(mod_).is_some_and(|changes| {
            let named = |key: &str| {
                changes
                    .get(key)
                    .is_some_and(|v| v.get(dependency).is_some())
            };
            changes.get("depends").is_some() || named("+depends") || named("-depends")
        })
    }
}

/// Every declared incompatibility between `jars`, with whether an incoming one takes part.
fn broken_pairs(flavor: Flavor, jars: &[Jar]) -> Vec<(Problem, bool)> {
    let by_id = by_id(jars);
    let version = |file: &str, name: &str| {
        jars.iter()
            .filter(|jar| jar.name == file)
            .flat_map(|jar| &jar.declared)
            .find(|mod_| name_of(mod_) == name)
            .map_or_else(String::new, |mod_| mod_.version.clone())
    };
    let mut found = Vec::new();
    for jar in jars {
        for mod_ in &jar.declared {
            for (finding, incoming) in broken_by(flavor, &by_id, jar, mod_) {
                if let Finding::Incompatible {
                    first,
                    first_file,
                    second,
                    second_file,
                } = finding
                {
                    let problem = Problem {
                        name: first,
                        version: mod_.version.clone(),
                        file: first_file,
                        trouble: Trouble::Conflict {
                            version: version(&second_file, &second),
                            name: second,
                            file: second_file,
                        },
                    };
                    found.push((problem, incoming));
                }
            }
        }
    }
    found
}

/// How the version that a JAR declares compares with another one, when both can be read.
pub(crate) fn compare_versions(first: &str, second: &str) -> Option<std::cmp::Ordering> {
    Some(compare(&parse_version(first)?, &parse_version(second)?))
}
/// The version that `path` declares for the first of `ids` it has.
pub(super) fn declared_version(path: &Path, flavor: Flavor, ids: &[String]) -> Option<String> {
    let mut zip = archive(path).ok()?;
    Jar::declared(&mut zip, flavor)
        .into_iter()
        .find(|mod_| ids.contains(&mod_.id))
        .map(|mod_| mod_.version)
        .filter(|version| !version.is_empty())
}

/// The first declared incompatibility, in either direction, between incoming
/// archives and the others (or among themselves) that the loader would refuse.
/// Same rules as [`review`], so uncertain cases pass.
pub(super) fn incoming_conflict(flavor: Flavor, jars: &[Jar]) -> Option<Finding> {
    let by_id = by_id(jars);
    jars.iter()
        .flat_map(|jar| {
            jar.declared
                .iter()
                .flat_map(|mod_| broken_by(flavor, &by_id, jar, mod_))
                .collect::<Vec<_>>()
        })
        .find_map(|(finding, incoming)| incoming.then_some(finding))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn fabric_mod(id: &str, version: &str, extra: &str) -> Vec<u8> {
        format!(
            r#"{{"schemaVersion":1,"id":"{id}","name":"{id} mod","version":"{version}"{extra}}}"#
        )
        .into_bytes()
    }

    fn v(text: &str) -> Version {
        parse_version(text).unwrap()
    }

    #[test]
    fn version_ranges_follow_fabric_and_maven_rules() {
        assert!(!fabric_matches("<=1.10.8", &v("1.10.9+mc26.1.1")).unwrap());
        assert!(fabric_matches("<=1.10.8", &v("1.10.8")).unwrap());
        assert!(
            fabric_matches("<0.8.0", &v("0.8.0-beta.2")).unwrap(),
            "pre-release is older"
        );
        assert!(fabric_matches(">=1.2 <2", &v("1.9")).unwrap());
        assert!(fabric_matches("1.x", &v("1.20.1")).unwrap());
        assert!(fabric_matches("~1.2", &v("1.2.9")).unwrap());
        assert!(!fabric_matches("~1.2", &v("1.3")).unwrap());
        assert!(fabric_matches("^1.2", &v("1.9")).unwrap());
        assert!(fabric_matches("<1 or >=3", &v("3.1")).unwrap());
        assert!(fabric_matches("*", &v("9")).unwrap());
        assert!(maven_matches("(,4.5]", &v("4.5")).unwrap());
        assert!(!maven_matches("(,4.5]", &v("4.8.4")).unwrap());
        assert!(maven_matches("[8,)", &v("9.2.14")).unwrap());
        assert!(!maven_matches("[1.21.1,1.21.2)", &v("1.21.2")).unwrap());
        assert!(maven_matches("[1.0]", &v("1.0.0")).unwrap());
        assert!(maven_matches("[1,2),[3,4)", &v("3.5")).unwrap());
        assert!(maven_matches("[1,2) , [3,4)", &v("3.5")).unwrap());
        // Badly written by the author: unknown, not a mismatch.
        for spec in ["[1.0]]", "[1,2))", "[1,2", "[", "[)]", "[1,2)3"] {
            assert_eq!(maven_matches(spec, &v("1.5")), None, "{spec}");
        }
        assert!(
            maven_matches("1.0", &v("0.1")).unwrap(),
            "bare versions only recommend"
        );
        // From Craftoria: versions with a game prefix and a loader tag.
        assert!(!maven_matches("(,1.21-1.1.4-neoforge]", &v("1.21-2.2.32-neoforge")).unwrap());
        assert!(maven_matches("(,1.21-1.1.4-neoforge]", &v("1.21-1.1.4-neoforge")).unwrap());
        assert!(!maven_matches("(,1.21-2.0.5]", &v("1.21-2.0.12")).unwrap());
        assert!(fabric_matches("<0.8.0", &v("0.8.0-beta2")).unwrap());
        assert!(fabric_matches("<0.6.0", &v("0.6.0-rc.1+mc1.21")).unwrap());
        assert!(parse_version("neoforge").is_none());
        // Minecraft 1.21.1 builds are newer than any 1.21 build.
        assert!(!maven_matches("(,1.21-3.4.4]", &v("1.21.1-3.15.6")).unwrap());
        assert!(maven_matches("(,1.21-3.4.4]", &v("1.21-3.4.4")).unwrap());
    }

    #[test]
    fn a_published_name_is_a_hint_only_when_it_has_one_version() {
        let hint = |name| named_in_range(true, ">=1.8.4+1.21.1", name);
        assert_eq!(hint("1.8.4F"), Some(true));
        assert_eq!(hint("1.8.2"), Some(false));
        assert_eq!(hint("v1.9.0+1.21.1"), Some(true));
        assert_eq!(hint("mc1.21.1-0.8.15-fabric"), None);
        assert_eq!(hint("release"), None);
    }

    #[test]
    fn a_version_out_of_the_declared_range_is_reported_unless_the_player_overrode_it() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("mods");
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, id: &str, version: &str, extra: &str| {
            let bytes = jar(&[("fabric.mod.json", &fabric_mod(id, version, extra))]);
            std::fs::write(folder.join(name), bytes).unwrap();
        };
        write("api.jar", "api", "0.116.14+1.21.1", "");
        write("odd.jar", "odd", "unspecified", "");
        write(
            "new.jar",
            "new",
            "1.5.3",
            r#","depends":{"api":">=0.116.17+1.21.1","odd":">=2","java":">=99"}"#,
        );
        write(
            "fine.jar",
            "fine",
            "1",
            r#","depends":{"api":">=0.116.14"}"#,
        );
        let bundled = jar(&[("fabric.mod.json", &fabric_mod("mixinextras", "0.5.4", ""))]);
        let bundles = fabric_mod("bundler", "1", r#","jars":[{"file":"mixinextras.jar"}]"#);
        std::fs::write(
            folder.join("bundler.jar"),
            jar(&[("fabric.mod.json", &bundles), ("mixinextras.jar", &bundled)]),
        )
        .unwrap();
        write(
            "lithium.jar",
            "lithium",
            "1",
            r#","depends":{"mixinextras":">=0.5.5"}"#,
        );
        // Only what is certain: neither the unreadable version nor what the game brings.
        assert_eq!(
            review(&folder, "fabric", "1.21.1"),
            [Finding::Version {
                requester: "new mod".into(),
                file: "new.jar".into(),
                dependency: "api".into(),
                name: "api mod".into(),
                version: "0.116.14+1.21.1".into(),
                accepted: ">=0.116.17+1.21.1".into(),
            }]
        );
        let config = root.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("fabric_loader_dependencies.json"),
            r#"{"version":1,"overrides":{"new":{"-depends":{"api":""}}}}"#,
        )
        .unwrap();
        assert_eq!(review(&folder, "fabric", "1.21.1"), []);
    }

    #[test]
    fn fabric_reports_real_problems_but_not_bundled_modules_or_old_breaks() {
        let folder = tempfile::tempdir().unwrap();
        let write =
            |name: &str, bytes: Vec<u8>| std::fs::write(folder.path().join(name), bytes).unwrap();
        let module = jar(&[(
            "fabric.mod.json",
            &fabric_mod("fabric-resource-loader-v0", "1.0", ""),
        )]);
        write(
            "fabric-api.jar",
            jar(&[
                (
                    "fabric.mod.json",
                    &fabric_mod(
                        "fabric-api",
                        "0.155.3",
                        r#","provides":["fabric"],"jars":[{"file":"META-INF/jars/loader.jar"}]"#,
                    ),
                ),
                ("META-INF/jars/loader.jar", &module),
            ]),
        );
        // Sodium breaks old Iris only: the installed 1.10.9 is fine; OptiFabric is not.
        write(
            "sodium.jar",
            jar(&[(
                "fabric.mod.json",
                &fabric_mod(
                    "sodium",
                    "0.8.10",
                    r#","depends":{"minecraft":"*","fabric-resource-loader-v0":"*","fabric":"*"},"breaks":{"iris":"<=1.10.8","optifabric":"*","fabric-api":"<0.145.1"}"#,
                ),
            )]),
        );
        write(
            "iris.jar",
            jar(&[(
                "fabric.mod.json",
                &fabric_mod("iris", "1.10.9+mc26.1.1", ""),
            )]),
        );
        write(
            "optifabric.jar",
            jar(&[("fabric.mod.json", &fabric_mod("optifabric", "1.14", ""))]),
        );
        write(
            "extra.jar",
            jar(&[(
                "fabric.mod.json",
                &fabric_mod("sodium-extra", "0.8", r#","depends":{"reeses":"*"}"#),
            )]),
        );
        write(
            "jei-1.jar",
            jar(&[("fabric.mod.json", &fabric_mod("jei", "1", ""))]),
        );
        write(
            "jei-2.jar",
            jar(&[("fabric.mod.json", &fabric_mod("jei", "2", ""))]),
        );
        write(
            "off.jar.disabled",
            jar(&[(
                "fabric.mod.json",
                &fabric_mod("off", "1", r#","depends":{"ghost":"*"}"#),
            )]),
        );
        let findings = review(folder.path(), "fabric", "1.21.11");
        assert_eq!(
            findings,
            [
                Finding::Missing {
                    requester: "sodium-extra mod".into(),
                    file: "extra.jar".into(),
                    dependency: "reeses".into(),
                    version: "*".into(),
                    off: None,
                },
                Finding::Incompatible {
                    first: "sodium mod".into(),
                    first_file: "sodium.jar".into(),
                    second: "optifabric mod".into(),
                    second_file: "optifabric.jar".into(),
                },
            ],
            "Fabric picks the newest duplicate itself"
        );
    }

    #[test]
    fn neoforge_reads_its_own_metadata_jarjar_and_virtual_ids() {
        let folder = tempfile::tempdir().unwrap();
        let write =
            |name: &str, bytes: Vec<u8>| std::fs::write(folder.path().join(name), bytes).unwrap();
        // A multi-loader JAR: its Fabric metadata must be ignored on NeoForge.
        write(
            "ambient.jar",
            jar(&[
                (
                    "fabric.mod.json",
                    &fabric_mod("ambientsounds", "6", r#","depends":{"fabric-api":"*"}"#),
                ),
                (
                    "META-INF/neoforge.mods.toml",
                    b"[[mods]]\nmodId=\"ambientsounds\"\nversion=\"6.3.8\"\n",
                ),
            ]),
        );
        // Kotlin for Forge only bundles its mod through jarjar.
        let inner = jar(&[(
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId=\"kotlinforforge\"\nversion=\"5.3.0\"\n",
        )]);
        write(
            "kff.jar",
            jar(&[
                (
                    "META-INF/jarjar/metadata.json",
                    br#"{"jars":[{"path":"META-INF/jarjar/kff.jar"}]}"#,
                ),
                ("META-INF/jarjar/kff.jar", &inner),
            ]),
        );
        let geckolib = "[[mods]]\nmodId=\"geckolib\"\nversion=\"${file.jarVersion}\"\n";
        write(
            "geckolib.jar",
            jar(&[
                ("META-INF/neoforge.mods.toml", geckolib.as_bytes()),
                (
                    "META-INF/MANIFEST.MF",
                    b"Manifest-Version: 1.0\nImplementation-Version: 4.8.4\n",
                ),
            ]),
        );
        write(
            "embeddium.jar",
            jar(&[(
                "META-INF/neoforge.mods.toml",
                b"[[mods]]\nmodId=\"embeddium\"\nversion=\"1.0.15\"\n",
            )]),
        );
        let users = r#"
[[mods]]
modId="iris"
version="1.8.12"
[[dependencies.iris]]
modId="sodium"
type="required"
versionRange="[0.6,)"
[[dependencies.iris]]
modId="kotlinforforge"
type="required"
[[dependencies.iris]]
modId="geckolib"
type="incompatible"
versionRange="(,4.5]"
[[dependencies.iris]]
modId="architectury"
type="required"
versionRange="[9,)"
"#;
        write(
            "iris.jar",
            jar(&[("META-INF/neoforge.mods.toml", users.as_bytes())]),
        );
        let findings = review(folder.path(), "neoforge", "1.21.1");
        assert_eq!(
            findings,
            [Finding::Missing {
                requester: "iris".into(),
                file: "iris.jar".into(),
                dependency: "architectury".into(),
                version: "[9,)".into(),
                off: None,
            }],
            "only the truly missing mod: {findings:#?}"
        );
    }

    #[test]
    fn forge_review_uses_the_metadata_for_the_minecraft_version() {
        let folder = tempfile::tempdir().unwrap();
        let write =
            |name: &str, bytes: Vec<u8>| std::fs::write(folder.path().join(name), bytes).unwrap();
        let enhanced_visuals = br#"
[[mods]]
modId="enhancedvisuals"
[[dependencies.enhancedvisuals]]
modId="creativecore"
mandatory=true
versionRange="[2.0.0,)"
"#;
        write(
            "enhancedvisuals.jar",
            jar(&[
                ("mcmod.info", br#"[{"modid":"enhancedvisuals"}]"#),
                ("META-INF/mods.toml", enhanced_visuals),
            ]),
        );
        write(
            "creativecore.jar",
            jar(&[(
                "mcmod.info",
                br#"{"modList":[{"modid":"creativecore","version":"1.10"}]}"#,
            )]),
        );
        assert!(review(folder.path(), "forge", "1.12.2").is_empty());
        assert_eq!(
            review(folder.path(), "forge", "1.13.2"),
            [Finding::Missing {
                requester: "enhancedvisuals".into(),
                file: "enhancedvisuals.jar".into(),
                dependency: "creativecore".into(),
                version: "[2.0.0,)".into(),
                off: None,
            }]
        );
    }

    #[test]
    fn forge_reports_duplicate_mod_ids() {
        let folder = tempfile::tempdir().unwrap();
        let toml = b"[[mods]]\nmodId=\"jei\"\nversion=\"15\"\n";
        for name in ["jei-15.jar", "jei-16.jar"] {
            std::fs::write(
                folder.path().join(name),
                jar(&[("META-INF/mods.toml", toml)]),
            )
            .unwrap();
        }
        assert_eq!(
            review(folder.path(), "forge", "1.20.1"),
            [Finding::Duplicate {
                id: "jei".into(),
                files: vec!["jei-15.jar".into(), "jei-16.jar".into()],
            }]
        );
        assert!(review(folder.path(), "vanilla", "1.20.1").is_empty());
    }

    /// Sinytra Connector's layout: the JAR only wraps its mod, named by a manifest line
    /// wrapped at 72 bytes, and Fabric ports on Forge require `connectormod`.
    fn connector(inner_toml: &[u8]) -> Vec<u8> {
        let inner = jar(&[("META-INF/mods.toml", inner_toml)]);
        jar(&[
            (
                "META-INF/MANIFEST.MF",
                b"Manifest-Version: 1.0\r\nEmbedded-Dependencies-Mod: META-INF/jarjar/Connector-1.0.0-beta.49+1.20.\r\n 1-mod.jar\r\nImplementation-Version: 1.0.0-beta.49+1.20.1\r\n",
            ),
            ("META-INF/jarjar/Connector-1.0.0-beta.49+1.20.1-mod.jar", &inner),
        ])
    }

    #[test]
    fn forge_reads_a_mod_embedded_through_the_manifest() {
        let folder = tempfile::tempdir().unwrap();
        let continuity = b"[[mods]]\nmodId=\"continuity\"\nversion=\"3.0.0\"\n[[dependencies.continuity]]\nmodId=\"connectormod\"\nmandatory=true\n";
        std::fs::write(
            folder.path().join("continuity.jar"),
            jar(&[("META-INF/mods.toml", continuity)]),
        )
        .unwrap();
        assert!(matches!(
            review(folder.path(), "forge", "1.20.1").as_slice(),
            [Finding::Missing { dependency, .. }] if dependency == "connectormod"
        ));
        std::fs::write(
            folder.path().join("Connector-1.0.0-beta.49+1.20.1.jar"),
            connector(b"[[mods]]\nmodId=\"connectormod\"\nversion=\"${file.jarVersion}\"\n"),
        )
        .unwrap();
        assert_eq!(review(folder.path(), "forge", "1.20.1"), []);
        // The embedded mod's own requirements are checked like any other mod's.
        std::fs::write(
            folder.path().join("Connector-1.0.0-beta.49+1.20.1.jar"),
            connector(b"[[mods]]\nmodId=\"connectormod\"\nversion=\"1\"\n[[dependencies.connectormod]]\nmodId=\"fabric_api\"\nmandatory=true\n"),
        )
        .unwrap();
        assert!(matches!(
            review(folder.path(), "forge", "1.20.1").as_slice(),
            [Finding::Missing { dependency, .. }] if dependency == "fabric_api"
        ));
    }
}

#[cfg(test)]
mod probe {
    /// Read-only review of real instances: `NOXMERA_REVIEW_PROBE=<instances dir>`.
    #[test]
    #[ignore = "Reads real instance folders"]
    fn real_instances_probe() {
        let root = std::path::PathBuf::from(std::env::var_os("NOXMERA_REVIEW_PROBE").unwrap());
        let temporary = tempfile::tempdir().unwrap();
        let incoming = temporary.path().join("noxmera-probe.jar");
        {
            use std::io::Write;
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&incoming).unwrap());
            for (name, text) in [
                (
                    "fabric.mod.json",
                    r#"{"schemaVersion":1,"id":"noxmera_probe","version":"1"}"#,
                ),
                (
                    "META-INF/neoforge.mods.toml",
                    "[[mods]]\nmodId=\"noxmera_probe\"\nversion=\"1\"\n",
                ),
            ] {
                writer
                    .start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(text.as_bytes()).unwrap();
            }
            writer.finish().unwrap();
        }
        for entry in std::fs::read_dir(root).unwrap().flatten() {
            let config =
                std::fs::read_to_string(entry.path().join("instance.json")).unwrap_or_default();
            let config = serde_json::from_str::<serde_json::Value>(&config).unwrap_or_default();
            let loader = config["loader"].as_str().unwrap_or_default();
            let minecraft = config["version"].as_str().unwrap_or_default();
            let started = std::time::Instant::now();
            let findings = super::review(&entry.path().join("mods"), loader, minecraft);
            println!(
                "== {} [{loader}] ({} ms): {} finding(s)",
                entry.file_name().to_string_lossy(),
                started.elapsed().as_millis(),
                findings.len()
            );
            for finding in findings {
                println!("   {finding:?}");
            }
            // The check before each install, adding a new mod that every active
            // mod must be compared with (an installed one would stop at its ID).
            for (label, flavor) in [
                ("IDs only", None),
                (
                    "IDs + incompatibilities",
                    super::Flavor::from_loader(loader, minecraft),
                ),
            ] {
                let started = std::time::Instant::now();
                let result = super::super::check_incoming(
                    &entry.path().join("mods"),
                    std::slice::from_ref(&incoming),
                    true,
                    flavor,
                );
                println!(
                    "   install check, {label} ({} ms): {result:?}",
                    started.elapsed().as_millis()
                );
            }
        }
    }
}
