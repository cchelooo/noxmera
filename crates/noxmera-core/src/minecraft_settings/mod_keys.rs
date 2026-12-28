//! Keybindings of mods without their own Sync adapter (Create, JourneyMap, Simple Voice
//! Chat…). The idea of carrying every mod binding comes from Modrinth App's synced
//! options; this is Noxmera's own implementation. Each binding keeps the exact
//! `options.txt` value, with Forge/NeoForge modifier or context segments. A line is
//! replaced only where Minecraft already lists it (the mod is installed), so options.txt
//! never collects bindings of absent mods, and each binding is applied once: a later
//! change inside the game is kept.
use super::*;

pub const MAX_KEYS: usize = 512;
#[cfg(feature = "mods")]
pub const PENDING: &str = ".noxmera-mod-keys.json";
/// Bindings that belong to a mod with its own Sync adapter (Xaero's maps, JEI).
const OWNED: &[&str] = &["key_gui.xaero", "key_key.jei."];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModKey {
    pub value: String,
    /// Names from the mod's own language files, when the source instance had them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub english: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spanish: Option<String>,
    /// The mod that registers it, when the source instance showed which one.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "mod")]
    pub mod_id: Option<String>,
}
/// A mod that owns bindings: its own name and, while importing, its icon (PNG). The icon is
/// kept as a file next to the profile, never inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModInfo {
    pub name: String,
    #[serde(skip)]
    pub icon: Option<Vec<u8>>,
}
pub fn valid_mod_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
        && !id.starts_with('.')
}
impl ModKey {
    pub fn label(&self, name: &str, english: bool) -> String {
        let id = name.strip_prefix("key_").unwrap_or(name);
        if english {
            self.english.as_ref().or(self.spanish.as_ref())
        } else {
            self.spanish.as_ref().or(self.english.as_ref())
        }
        .cloned()
        .unwrap_or_else(|| readable(id))
    }
    /// The key segment of the value (`key.keyboard.r`), without loader segments.
    pub fn key(&self) -> &str {
        self.value
            .split(':')
            .find(|part| valid_key(part))
            .unwrap_or("key.keyboard.unknown")
    }
    /// Same loader segments (modifier, context), another key.
    pub fn with_key(&self, key: &str) -> String {
        self.value
            .split(':')
            .map(|part| if valid_key(part) { key } else { part })
            .collect::<Vec<_>>()
            .join(":")
    }
}

/// A name for a binding no language file names: its last part, in words
/// (`key.dynamic_fps.toggle_disabled` → "Toggle disabled", `keybind.name.CHAT_PEEK` →
/// "Chat peek", `key.mod.openMenu` → "Open menu").
pub fn readable(id: &str) -> String {
    let last = id.rsplit(['.', ':']).next().unwrap_or(id);
    let mut words = String::new();
    let mut previous: Option<char> = None;
    for c in last.chars() {
        if matches!(c, '_' | '-') {
            words.push(' ');
        } else {
            // camelCase starts a new word; ALL_CAPS words stay together.
            if c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase()) {
                words.push(' ');
            }
            words.extend(c.to_lowercase());
        }
        previous = Some(c);
    }
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) if !words.is_empty() => first.to_uppercase().chain(chars).collect(),
        _ => id.to_owned(),
    }
}

/// A binding name Minecraft Sync carries as a mod key: not vanilla, not owned by an adapter.
pub fn is_mod_key(name: &str) -> bool {
    valid_binding_key(name)
        && !known(name)
        && name != "key_key.swapHands"
        && !OWNED.iter().any(|prefix| name.starts_with(prefix))
}
/// `key.keyboard.r`, plus loader segments such as `:CONTROL` (Forge) or `CTRL:`.
pub fn valid_value(value: &str) -> bool {
    if value.len() > 128 || value.chars().any(char::is_control) {
        return false;
    }
    let parts: Vec<_> = value.split(':').collect();
    parts.len() <= 4
        && parts.iter().filter(|part| valid_key(part)).count() == 1
        && parts.iter().all(|part| {
            valid_key(part)
                || (!part.is_empty()
                    && part.len() <= 32
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
        })
}
pub(crate) fn valid_label(label: &str) -> bool {
    !label.is_empty() && label.len() <= 128 && !label.chars().any(char::is_control)
}
pub(crate) fn validate(keys: &BTreeMap<String, ModKey>) -> Result<(), String> {
    if keys.len() > MAX_KEYS {
        return Err("Too many mod keybindings in the Extras profile".into());
    }
    for (name, key) in keys {
        if !is_mod_key(name)
            || !valid_value(&key.value)
            || key.mod_id.as_deref().is_some_and(|id| !valid_mod_id(id))
            || ![&key.english, &key.spanish]
                .iter()
                .all(|label| label.as_deref().is_none_or(valid_label))
        {
            return Err(format!("Invalid mod keybinding: {name}"));
        }
    }
    Ok(())
}
/// Mod bindings of an options.txt, last duplicate wins as in Minecraft. Numeric keys of
/// 1.12 and older become names, like the vanilla ones.
pub(crate) fn capture(text: &str) -> BTreeMap<String, ModKey> {
    let mut keys = BTreeMap::new();
    for line in text.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !is_mod_key(name) {
            continue;
        }
        let value = value
            .trim()
            .split(':')
            .map(|part| {
                part.parse::<i32>()
                    .ok()
                    .and_then(modern_key)
                    .unwrap_or_else(|| part.to_owned())
            })
            .collect::<Vec<_>>()
            .join(":");
        if valid_value(&value) && (keys.contains_key(name) || keys.len() < MAX_KEYS) {
            keys.insert(
                name.to_owned(),
                ModKey {
                    value,
                    ..Default::default()
                },
            );
        }
    }
    keys
}
/// The value as `minecraft` stores it: numeric key codes on 1.12 and older.
#[cfg_attr(not(feature = "mods"), allow(dead_code))]
fn encode(value: &str, minecraft: &str) -> Option<String> {
    if !legacy_version(minecraft) {
        return Some(value.to_owned());
    }
    value
        .split(':')
        .map(|part| {
            if valid_key(part) {
                legacy_key(part).map(|code| code.to_string())
            } else {
                Some(part.to_owned())
            }
        })
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join(":"))
}

#[cfg(feature = "mods")]
pub(crate) use apply::{apply_pending, describe, stage, withdraw};
#[cfg(feature = "mods")]
mod apply {
    use super::*;
    use crate::{
        mod_settings::{Journal, atomic, compatibility, read},
        storage::safe_relative,
    };
    use sha2::Digest;
    use std::collections::BTreeSet;

    #[derive(Default, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Pending {
        keys: BTreeMap<String, Entry>,
        /// SHA-256 of options.txt as Noxmera left it after writing `tried` lines. While the
        /// file is unchanged the game has not saved it yet, so a line still there proves
        /// nothing about the mod being installed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        written: Option<String>,
    }
    #[derive(Clone, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Entry {
        value: String,
        /// Written before a first launch, when the game had not listed it yet. If the game
        /// then dropped it (the mod is missing), it waits for the mod's own line.
        #[serde(default)]
        tried: bool,
    }
    fn load(path: &Path) -> Result<(Option<Vec<u8>>, Pending), String> {
        let bytes = read(path)?;
        let pending = match &bytes {
            Some(bytes) => {
                let pending: Pending =
                    serde_json::from_slice(bytes).map_err(|_| "Invalid pending mod keybindings")?;
                if pending.keys.len() > MAX_KEYS
                    || pending
                        .keys
                        .iter()
                        .any(|(name, entry)| !is_mod_key(name) || !valid_value(&entry.value))
                {
                    return Err("Invalid pending mod keybindings".into());
                }
                pending
            }
            None => Pending::default(),
        };
        Ok((bytes, pending))
    }

    /// Records the profile's mod bindings for this instance; applied before each launch.
    pub(crate) fn stage(directory: &Path, keys: &BTreeMap<String, ModKey>) -> Result<(), String> {
        if keys.is_empty() {
            return Ok(());
        }
        let path = safe_relative(directory, PENDING)?;
        let (previous, mut pending) = load(&path)?;
        for (name, key) in keys {
            pending.keys.insert(
                name.clone(),
                Entry {
                    value: key.value.clone(),
                    tried: false,
                },
            );
        }
        let bytes = serde_json::to_vec_pretty(&pending).map_err(|e| e.to_string())?;
        atomic(&path, &bytes, previous.as_deref())
    }

    /// Removes `names` from this instance's pending bindings. Returns how many were there.
    pub(crate) fn withdraw(directory: &Path, names: &BTreeSet<String>) -> Result<usize, String> {
        let path = safe_relative(directory, PENDING)?;
        let (Some(bytes), mut pending) = load(&path)? else {
            return Ok(0);
        };
        let before = pending.keys.len();
        pending.keys.retain(|name, _| !names.contains(name));
        let removed = before - pending.keys.len();
        if removed > 0 {
            compatibility::pending(
                &path,
                Some(&bytes),
                (!pending.keys.is_empty()).then_some(&pending),
            )?;
        }
        Ok(removed)
    }

    /// Returns (applied, waiting). A binding whose line exists is applied and consumed.
    /// Before the instance's first launch (no game log yet) a missing line is written
    /// once: Minecraft reads it when the mod registers that binding, and drops it on save
    /// otherwise. Bindings of mods that are not installed wait, without touching the file.
    pub(crate) fn apply_pending(
        directory: &Path,
        minecraft: &str,
    ) -> Result<(usize, usize), String> {
        let marker = safe_relative(directory, PENDING)?;
        let (Some(bytes), pending) = load(&marker)? else {
            return Ok((0, 0));
        };
        let options_path = safe_relative(directory, "options.txt")?;
        let Some(previous) = read(&options_path)? else {
            return Ok((0, pending.keys.len()));
        };
        let text = std::str::from_utf8(&previous).map_err(|_| "options.txt is not UTF-8")?;
        let present: BTreeSet<&str> = text
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(name, _)| name.trim())
            .collect();
        let played = safe_relative(directory, "logs/latest.log")?.exists();
        let digest = |bytes: &[u8]| format!("{:x}", sha2::Sha256::digest(bytes));
        let unsaved = pending.written.as_deref() == Some(digest(&previous).as_str());
        let (mut replace, mut append) = (BTreeMap::new(), Vec::new());
        let mut remaining = Pending::default();
        let mut applied = 0;
        for (name, entry) in pending.keys {
            let Some(value) = encode(&entry.value, minecraft) else {
                remaining.keys.insert(name, entry);
                continue;
            };
            if entry.tried && unsaved {
                remaining.keys.insert(name, entry);
                continue;
            }
            if present.contains(name.as_str()) {
                // A line written before the first launch that the game kept: already read.
                if !entry.tried {
                    replace.insert(name, value);
                }
                applied += 1;
            } else if entry.tried {
                remaining.keys.insert(
                    name,
                    Entry {
                        tried: false,
                        ..entry
                    },
                );
            } else if !played {
                append.push(format!("{name}:{value}"));
                remaining.keys.insert(
                    name,
                    Entry {
                        tried: true,
                        ..entry
                    },
                );
            } else {
                remaining.keys.insert(name, entry);
            }
        }
        let journal = Journal::start();
        let mut written = None;
        if !replace.is_empty() || !append.is_empty() {
            let mut output = String::with_capacity(text.len() + 64 * append.len());
            for line in text.lines() {
                match line.split_once(':') {
                    Some((name, _)) if replace.contains_key(name.trim()) => {
                        output.push_str(name.trim());
                        output.push(':');
                        output.push_str(&replace[name.trim()]);
                    }
                    _ => output.push_str(line),
                }
                output.push('\n');
            }
            for line in &append {
                output.push_str(line);
                output.push('\n');
            }
            if output.len() as u64 > LIMIT {
                return Err("options.txt exceeds 256 KiB after synchronization".into());
            }
            atomic(&options_path, output.as_bytes(), Some(&previous))?;
            written = Some(digest(output.as_bytes()));
        }
        if remaining.keys.values().any(|e| e.tried) {
            remaining.written = written.or_else(|| Some(digest(&previous)));
        }
        let waiting = remaining.keys.values().filter(|e| !e.tried).count();
        journal.consume(|| {
            compatibility::pending(
                &marker,
                Some(&bytes),
                (!remaining.keys.is_empty()).then_some(&remaining),
            )
        })?;
        if applied > 0 || !append.is_empty() {
            log::info!(
                "Sync Minecraft: {applied} mod keybindings applied, {} written before the first launch, {waiting} waiting for their mod",
                append.len()
            );
        }
        Ok((applied, waiting))
    }

    /// Best effort, read from the source instance's JARs so the editor can show it without
    /// that instance: the names each mod gives its bindings (`assets/<mod>/lang`), which mod
    /// each binding belongs to, and that mod's name and icon. A binding no language file
    /// names is matched by the mod id in its key (`key.dynamic_fps.toggle`).
    pub(crate) fn describe(
        directory: &Path,
        keys: &mut BTreeMap<String, ModKey>,
    ) -> BTreeMap<String, ModInfo> {
        let mut mods = BTreeMap::new();
        if keys.is_empty() {
            return mods;
        }
        let Ok(folder) = safe_relative(directory, "mods") else {
            return mods;
        };
        let Ok(items) = fs::read_dir(folder) else {
            return mods;
        };
        let wanted: BTreeSet<&str> = keys.keys().map(|name| &name["key_".len()..]).collect();
        // en_us, es_es, then the other Spanish variants as a fallback; with the owning mod.
        let mut found: [BTreeMap<String, (String, String)>; 3] = Default::default();
        let mut infos: BTreeMap<String, ModInfo> = BTreeMap::new();
        for item in items.flatten().take(4096) {
            let path = item.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
            {
                continue;
            }
            let Ok(mut archive) = crate::mods::archive(&path) else {
                continue;
            };
            let Some((id, info)) = jar_mod(&mut archive) else {
                continue;
            };
            read_langs(&mut archive, &wanted, &id, &mut found);
            // Multi-loader mods (Dynamic FPS) keep their assets in a nested common JAR.
            let nested: Vec<String> = archive
                .file_names()
                .flatten()
                .filter(|n| {
                    (n.starts_with("META-INF/jars/") || n.starts_with("META-INF/jarjar/"))
                        && n.ends_with(".jar")
                })
                .take(32)
                .map(|n| n.into_owned())
                .collect();
            let mut budget = 64 * 1024 * 1024_u64;
            for name in nested {
                let Ok(mut entry) = archive.by_name(&name) else {
                    continue;
                };
                if entry.size() > budget {
                    break;
                }
                let mut bytes = Vec::new();
                if entry.by_ref().take(budget).read_to_end(&mut bytes).is_err() {
                    continue;
                }
                budget -= bytes.len() as u64;
                if let Ok(mut inner) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) {
                    read_langs(&mut inner, &wanted, &id, &mut found);
                }
            }
            infos.entry(id).or_insert(info);
        }
        for (name, key) in keys.iter_mut() {
            let id = &name["key_".len()..];
            key.english = found[0].get(id).map(|(label, _)| label.clone());
            key.spanish = found[1]
                .get(id)
                .or_else(|| found[2].get(id))
                .map(|(label, _)| label.clone());
            let owner = found
                .iter()
                .find_map(|f| f.get(id).map(|(_, owner)| owner.clone()))
                .or_else(|| {
                    id.split(['.', ':'])
                        .find(|part| infos.contains_key(*part))
                        .map(str::to_owned)
                });
            if let Some(owner) = &owner
                && let Some(info) = infos.get(owner)
            {
                mods.insert(owner.clone(), info.clone());
            }
            key.mod_id = owner;
        }
        mods
    }

    /// Keybinding names from one archive's `assets/*/lang` files: en_us, es_es, then other
    /// Spanish variants, each with the mod that owns the archive.
    fn read_langs<R: Read + std::io::Seek>(
        archive: &mut zip::ZipArchive<R>,
        wanted: &BTreeSet<&str>,
        id: &str,
        found: &mut [BTreeMap<String, (String, String)>; 3],
    ) {
        const SIZE: u64 = 2 * 1024 * 1024;
        let files: Vec<(String, usize)> = archive
            .file_names()
            .flatten()
            .filter_map(|name| {
                let lower = name.to_ascii_lowercase();
                let file = lower.rsplit('/').next()?;
                if !lower.starts_with("assets/") || !lower.contains("/lang/") {
                    return None;
                }
                let slot = match file {
                    "en_us.json" | "en_us.lang" => 0,
                    "es_es.json" | "es_es.lang" => 1,
                    "es_mx.json" | "es_mx.lang" | "es_ar.json" | "es_cl.json" => 2,
                    _ => return None,
                };
                Some((name.into_owned(), slot))
            })
            .collect();
        for (name, slot) in files {
            let Ok(mut entry) = archive.by_name(&name) else {
                continue;
            };
            if entry.size() > SIZE {
                continue;
            }
            let mut text = String::new();
            if entry
                .by_ref()
                .take(SIZE + 1)
                .read_to_string(&mut text)
                .is_err()
            {
                continue;
            }
            let mut take = |key: &str, label: &str| {
                if wanted.contains(key) && valid_label(label) {
                    found[slot]
                        .entry(key.to_owned())
                        .or_insert_with(|| (label.to_owned(), id.to_owned()));
                }
            };
            if name.to_ascii_lowercase().ends_with(".json") {
                if let Ok(serde_json::Value::Object(map)) =
                    serde_json::from_str::<serde_json::Value>(&text)
                {
                    for (key, label) in &map {
                        if let Some(label) = label.as_str() {
                            take(key, label);
                        }
                    }
                }
            } else {
                for line in text.lines() {
                    if let Some((key, label)) = line.split_once('=') {
                        take(key.trim(), label.trim());
                    }
                }
            }
        }
    }

    /// Id, name and icon of the (first) mod a JAR declares, from fabric.mod.json or
    /// (neo)forge mods.toml. The icon is kept only as a small PNG.
    fn jar_mod(archive: &mut crate::mods::JarArchive) -> Option<(String, ModInfo)> {
        const META: u64 = 64 * 1024;
        const ICON: u64 = 256 * 1024;
        let mut text = |name: &str| -> Option<String> {
            let mut entry = archive.by_name(name).ok()?;
            if entry.size() > META {
                return None;
            }
            let mut out = String::new();
            entry
                .by_ref()
                .take(META + 1)
                .read_to_string(&mut out)
                .ok()?;
            Some(out)
        };
        let (id, name, icon) = if let Some(json) = text("fabric.mod.json") {
            let meta: serde_json::Value = serde_json::from_str(&json).ok()?;
            let id = meta["id"].as_str()?.to_owned();
            let name = meta["name"].as_str().unwrap_or(&id).to_owned();
            // A path, or sizes to paths: the one closest to 128 px reads well small.
            let icon = match &meta["icon"] {
                serde_json::Value::String(path) => Some(path.clone()),
                serde_json::Value::Object(sizes) => sizes
                    .iter()
                    .filter_map(|(size, path)| Some((size.parse::<u32>().ok()?, path.as_str()?)))
                    .min_by_key(|(size, _)| size.abs_diff(128))
                    .map(|(_, path)| path.to_owned()),
                _ => None,
            };
            (id, name, icon)
        } else {
            let toml =
                text("META-INF/neoforge.mods.toml").or_else(|| text("META-INF/mods.toml"))?;
            let meta: toml::Value = toml::from_str(&toml).ok()?;
            let module = meta.get("mods")?.as_array()?.first()?;
            let id = module.get("modId")?.as_str()?.to_owned();
            let name = module
                .get("displayName")
                .and_then(toml::Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            let icon = module
                .get("logoFile")
                .or_else(|| meta.get("logoFile"))
                .and_then(toml::Value::as_str)
                .map(str::to_owned);
            (id, name, icon)
        };
        if !valid_mod_id(&id) {
            return None;
        }
        let icon = icon.and_then(|path| {
            let mut entry = archive.by_name(path.trim_start_matches('/')).ok()?;
            if entry.size() > ICON {
                return None;
            }
            let mut bytes = Vec::new();
            entry.by_ref().take(ICON + 1).read_to_end(&mut bytes).ok()?;
            bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(bytes)
        });
        let name = if valid_label(&name) { name } else { id.clone() };
        Some((id, ModInfo { name, icon }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captures_mod_bindings_but_not_vanilla_or_adapter_owned_ones() {
        let keys = capture(
            "key_key.forward:key.keyboard.w\nkey_key.create.rotate_menu:key.keyboard.left.alt\nkey_simplemagnets.keys.toggle:key.keyboard.m:IN_GAME\nkey_other.action:CTRL:key.keyboard.r\nkey_gui.xaero_enlarge_map:key.keyboard.n\nkey_key.jei.showRecipe:key.keyboard.r\nkey_bad.value:key.keyboard.r\nnot_a_key:key.keyboard.r\nkey_legacy.mod:50\nkey_bad.value:rm -rf\nkey_mod.twice:key.keyboard.a\nkey_mod.twice:key.keyboard.b\n",
        );
        assert_eq!(
            keys.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "key_bad.value",
                "key_key.create.rotate_menu",
                "key_legacy.mod",
                "key_mod.twice",
                "key_other.action",
                "key_simplemagnets.keys.toggle",
            ]
        );
        // An invalid later duplicate does not replace an earlier valid value.
        assert_eq!(keys["key_bad.value"].value, "key.keyboard.r");
        assert_eq!(keys["key_legacy.mod"].value, "key.keyboard.m");
        assert_eq!(keys["key_mod.twice"].value, "key.keyboard.b");
        assert_eq!(
            keys["key_simplemagnets.keys.toggle"].with_key("key.keyboard.g"),
            "key.keyboard.g:IN_GAME"
        );
        assert_eq!(keys["key_other.action"].key(), "key.keyboard.r");
        assert_eq!(
            keys["key_other.action"].label("key_other.action", true),
            "Action"
        );
        validate(&keys).unwrap();
        for value in [
            "",
            "key.keyboard.r:key.keyboard.t",
            "x:key.keyboard.r",
            "a\nb",
        ] {
            assert!(!valid_value(value), "{value}");
        }
        assert_eq!(
            encode("key.keyboard.m:NONE", "1.12.2").as_deref(),
            Some("50:NONE")
        );
        assert_eq!(
            encode("key.keyboard.m:NONE", "1.21.1").as_deref(),
            Some("key.keyboard.m:NONE")
        );
    }

    #[cfg(feature = "mods")]
    #[test]
    fn existing_lines_apply_once_and_absent_mods_never_fill_options() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let keys = |pairs: &[(&str, &str)]| -> BTreeMap<String, ModKey> {
            pairs
                .iter()
                .map(|(k, v)| {
                    (
                        k.to_string(),
                        ModKey {
                            value: v.to_string(),
                            ..Default::default()
                        },
                    )
                })
                .collect()
        };
        let options = |text: &str| std::fs::write(dir.join("options.txt"), text).unwrap();
        let read = || std::fs::read_to_string(dir.join("options.txt")).unwrap();
        stage(
            dir,
            &keys(&[
                ("key_create.rotate", "key.keyboard.r"),
                ("key_absent.mod", "key.keyboard.k"),
            ]),
        )
        .unwrap();
        // New instance: Noxmera's options.txt has no mod lines yet. Both are written once.
        options("version:3955\nkey_key.forward:key.keyboard.w\n");
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (0, 0));
        assert_eq!(
            read(),
            "version:3955\nkey_key.forward:key.keyboard.w\nkey_absent.mod:key.keyboard.k\nkey_create.rotate:key.keyboard.r\n"
        );
        // A session that never saved options.txt (same bytes) proves nothing: both wait.
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("logs/latest.log"), "").unwrap();
        let unchanged = read();
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (0, 0));
        assert_eq!(read(), unchanged);
        assert!(dir.join(PENDING).exists());
        // The game saved: it kept the installed mod's line (changed in game) and dropped
        // the other. The first is consumed without overwriting; the second waits.
        options("version:3955\nkey_create.rotate:key.keyboard.t\n");
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (1, 1));
        assert_eq!(read(), "version:3955\nkey_create.rotate:key.keyboard.t\n");
        // Later launches without the mod do not touch options.txt.
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (0, 1));
        assert_eq!(read(), "version:3955\nkey_create.rotate:key.keyboard.t\n");
        // Once the mod is installed and the game lists its line, it is applied once.
        options(
            "version:3955\nkey_create.rotate:key.keyboard.t\nkey_absent.mod:key.keyboard.unknown\n",
        );
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (1, 0));
        assert!(read().contains("key_absent.mod:key.keyboard.k\n"));
        assert!(!dir.join(PENDING).exists());
        options("version:3955\nkey_absent.mod:key.keyboard.j\n");
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (0, 0));
        assert_eq!(read(), "version:3955\nkey_absent.mod:key.keyboard.j\n");
        // A played instance (explicit Sync) only replaces existing lines.
        stage(
            dir,
            &keys(&[
                ("key_new.mod", "key.keyboard.n"),
                ("key_absent.mod", "key.keyboard.x"),
            ]),
        )
        .unwrap();
        assert_eq!(apply_pending(dir, "1.21.1").unwrap(), (1, 1));
        assert_eq!(read(), "version:3955\nkey_absent.mod:key.keyboard.x\n");
    }

    #[cfg(feature = "mods")]
    #[test]
    fn labels_come_from_the_mods_language_files() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("mods")).unwrap();
        let mut jar =
            zip::ZipWriter::new(std::fs::File::create(root.path().join("mods/m.jar")).unwrap());
        for (name, text) in [
            (
                "assets/m/lang/en_us.json",
                r#"{"key.m.open":"Open menu","other":"x"}"#,
            ),
            (
                "assets/m/lang/es_mx.json",
                r#"{"key.m.open":"Abrir menú (MX)"}"#,
            ),
            ("assets/m/lang/es_es.json", r#"{"key.m.open":"Abrir menú"}"#),
            (
                "fabric.mod.json",
                r#"{"id":"m","name":"Mod M","icon":{"16":"s.png","128":"assets/m/icon.png"}}"#,
            ),
            ("assets/m/icon.png", "\u{89}PNG\r\n\u{1a}\nfake"),
        ] {
            jar.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            jar.write_all(if name.ends_with(".png") {
                b"\x89PNG\r\n\x1a\nfake"
            } else {
                text.as_bytes()
            })
            .unwrap();
        }
        jar.finish().unwrap();
        // A mod without language files, found by the id in its keys.
        let mut other =
            zip::ZipWriter::new(std::fs::File::create(root.path().join("mods/dfps.jar")).unwrap());
        other
            .start_file(
                "META-INF/mods.toml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        other
            .write_all(b"[[mods]]\nmodId='dynamic_fps'\ndisplayName='Dynamic FPS'\n")
            .unwrap();
        // Its translations live in a nested common JAR, as in Dynamic FPS.
        let mut common = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        common
            .start_file(
                "assets/dynamic_fps/lang/en_us.json",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        common
            .write_all(br#"{"key.dynamic_fps.toggle_disabled":"Disable Dynamic FPS"}"#)
            .unwrap();
        let common = common.finish().unwrap().into_inner();
        other
            .start_file(
                "META-INF/jarjar/dynamic-fps-common.jar",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        other.write_all(&common).unwrap();
        other.finish().unwrap();
        let mut keys = BTreeMap::from([
            (
                "key_key.dynamic_fps.toggle_disabled".to_owned(),
                ModKey {
                    value: "key.keyboard.unknown".into(),
                    ..Default::default()
                },
            ),
            (
                "key_key.dynamic_fps.toggle".to_owned(),
                ModKey {
                    value: "key.keyboard.unknown".into(),
                    ..Default::default()
                },
            ),
            (
                "key_key.m.open".to_owned(),
                ModKey {
                    value: "key.keyboard.o".into(),
                    ..Default::default()
                },
            ),
            (
                "key_key.n.none".to_owned(),
                ModKey {
                    value: "key.keyboard.n".into(),
                    ..Default::default()
                },
            ),
        ]);
        let mods = describe(root.path(), &mut keys);
        assert_eq!(keys["key_key.m.open"].mod_id.as_deref(), Some("m"));
        assert_eq!(
            keys["key_key.dynamic_fps.toggle"].mod_id.as_deref(),
            Some("dynamic_fps")
        );
        assert_eq!(keys["key_key.n.none"].mod_id, None);
        assert_eq!(mods["m"].name, "Mod M");
        assert!(mods["m"].icon.as_ref().unwrap().starts_with(b"\x89PNG"));
        assert_eq!(mods["dynamic_fps"].name, "Dynamic FPS");
        let disabled = &keys["key_key.dynamic_fps.toggle_disabled"];
        assert_eq!(
            disabled.label("key_key.dynamic_fps.toggle_disabled", true),
            "Disable Dynamic FPS"
        );
        assert_eq!(disabled.mod_id.as_deref(), Some("dynamic_fps"));
        assert!(mods["dynamic_fps"].icon.is_none());
        assert_eq!(
            keys["key_key.m.open"].label("key_key.m.open", true),
            "Open menu"
        );
        assert_eq!(
            keys["key_key.m.open"].label("key_key.m.open", false),
            "Abrir menú"
        );
        assert_eq!(
            keys["key_key.n.none"].label("key_key.n.none", false),
            "None"
        );
    }
}
#[cfg(test)]
mod readable_tests {
    use super::readable;
    #[test]
    fn untranslated_names_read_as_words() {
        assert_eq!(
            readable("key.dynamic_fps.toggle_disabled"),
            "Toggle disabled"
        );
        assert_eq!(readable("keybind.name.CHAT_PEEK"), "Chat peek");
        assert_eq!(readable("key.mod.openMenu"), "Open menu");
        assert_eq!(readable("key.create.rotate_menu"), "Rotate menu");
        assert_eq!(readable("key.x._"), "key.x._");
    }
}
