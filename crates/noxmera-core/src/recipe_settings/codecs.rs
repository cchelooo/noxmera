//! Reads and writes the files of JEI, REI and EMI, keeping whatever the launcher does not know.
use super::text::Document;
use super::*;
use serde::de::{MapAccess, SeqAccess, Visitor};
use std::fmt;
const JEI: &str = "config/jei/client/jei-client.ini";
const JEI_DEFAULT: &str = "config/jei/client/default/jei-client.ini";
const REI: &str = "config/roughlyenoughitems/config.json5";
const EMI: &str = "config/emi.css";
fn invalid() -> String {
    "Invalid recipe-viewer configuration; original kept".into()
}
fn utf8(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| invalid())
}

// Reject duplicate objects and deep inputs instead of silently choosing a setting.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct JsonVisitor;
        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a unique JSON value")
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Unique, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| Unique(Value::Number(n)))
                    .ok_or_else(|| E::custom("Non-finite value"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = vec![];
                while let Some(v) = a.next_element::<Unique>()? {
                    out.push(v.0);
                }
                Ok(Unique(out.into()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((key, value)) = a.next_entry::<String, Unique>()? {
                    if out.insert(key, value.0).is_some() {
                        return Err(serde::de::Error::custom("Duplicate setting"));
                    }
                }
                Ok(Unique(Value::Object(out)))
            }
        }
        d.deserialize_any(JsonVisitor)
    }
}
fn json(bytes: &[u8]) -> Result<Value, String> {
    let text = utf8(bytes)?;
    super::text::bounded_json(text)?;
    let Unique(value) = json5::from_str(text).map_err(|_| invalid())?;
    if !value.is_object() {
        return Err(invalid());
    }
    Ok(value)
}
fn pointer(key: &str) -> String {
    format!("/{}", key.replace('.', "/"))
}
fn put(document: &mut Value, key: &str, value: Value) -> Result<(), String> {
    let parts: Vec<_> = key.split('.').collect();
    let mut node = document;
    for part in &parts[..parts.len() - 1] {
        let map = node.as_object_mut().ok_or_else(invalid)?;
        node = map.entry(*part).or_insert_with(|| serde_json::json!({}));
    }
    node.as_object_mut()
        .ok_or_else(invalid)?
        .insert(parts[parts.len() - 1].into(), value);
    Ok(())
}
fn rei_decode(d: &Definition, v: &Value) -> Option<Value> {
    if d.kind == Kind::Keys {
        let key = v.get("keyCode")?.as_str()?;
        let modifier = v.get("modifier")?.as_u64()?;
        if modifier > 7 {
            return None;
        }
        return Some(serde_json::json!([format!(
            "{}{}{}{key}",
            if modifier & 2 != 0 { "ctrl " } else { "" },
            if modifier & 1 != 0 { "alt " } else { "" },
            if modifier & 4 != 0 { "shift " } else { "" }
        )]));
    }
    if d.key == "basics.cheating" {
        return match v {
            Value::Bool(v) => Some(if *v { "ON" } else { "OFF" }.into()),
            Value::String(s) => Some(s.to_uppercase().into()),
            _ => None,
        };
    }
    Some(v.clone())
}
fn rei_encode(d: &Definition, value: &Value, previous: Option<&Value>) -> Value {
    if d.kind == Kind::Keys {
        let parts: Vec<_> = value[0]
            .as_str()
            .unwrap()
            .split_ascii_whitespace()
            .collect();
        let mut out = previous
            .cloned()
            .filter(Value::is_object)
            .unwrap_or_else(|| serde_json::json!({}));
        out["keyCode"] = parts.last().unwrap().to_string().into();
        out["modifier"] = serde_json::json!(
            (if parts.contains(&"alt") { 1 } else { 0 })
                | (if parts.contains(&"ctrl") { 2 } else { 0 })
                | (if parts.contains(&"shift") { 4 } else { 0 })
        );
        return out;
    }
    if d.key == "basics.cheating" {
        return match value.as_str().unwrap() {
            "ON" => true.into(),
            "OFF" => false.into(),
            other => other.into(),
        };
    }
    value.clone()
}
fn text_decode(d: &Definition, values: &[&str], css: bool) -> Option<Value> {
    if values.is_empty() || (d.kind != Kind::Keys && values.len() != 1) {
        return None;
    }
    let v = values[0];
    match d.kind {
        Kind::Bool | Kind::Integer | Kind::Number => serde_json::from_str(v).ok(),
        Kind::Choice => Some(v.into()),
        Kind::Keys => Some(Value::Array(
            values
                .iter()
                .map(|v| {
                    if css {
                        serde_json::from_str::<Value>(v).ok()
                    } else {
                        Some(Value::String(v.to_string()))
                    }
                })
                .collect::<Option<Vec<_>>>()?,
        )),
        Kind::List => {
            if css {
                Some(if v == "none" {
                    serde_json::json!([])
                } else {
                    v.split(',')
                        .map(|s| Value::String(s.trim().into()))
                        .collect::<Vec<_>>()
                        .into()
                })
            } else {
                serde_json::from_str(v).ok()
            }
        }
        Kind::Integers => Some(
            v.split(',')
                .map(|s| s.trim().parse::<i64>().ok().map(Value::from))
                .collect::<Option<Vec<_>>>()?
                .into(),
        ),
        Kind::Alignment => Some(
            v.split(',')
                .map(|s| Value::String(s.trim().into()))
                .collect::<Vec<_>>()
                .into(),
        ),
        Kind::Panels => {
            if v == "none" {
                return Some(serde_json::json!([]));
            }
            let mut result = vec![];
            for panel in v.split(',') {
                let p: Vec<_> = panel.split_ascii_whitespace().collect();
                if p.is_empty() || p.len() > 2 {
                    return None;
                }
                result.push(serde_json::json!({"page":p[0],"rows":if p.len()==2{p[1].parse::<i64>().ok()?}else{1}}));
            }
            Some(result.into())
        }
    }
}
fn text_encode(d: &Definition, v: &Value, css: bool) -> Vec<String> {
    match d.kind {
        Kind::Keys => v
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                if css {
                    v.to_string()
                } else {
                    v.as_str().unwrap().into()
                }
            })
            .collect(),
        Kind::Choice => vec![v.as_str().unwrap().into()],
        Kind::List if css => {
            let a = v.as_array().unwrap();
            vec![if a.is_empty() {
                "none".into()
            } else {
                a.iter()
                    .map(|v| v.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(", ")
            }]
        }
        Kind::Integers | Kind::Alignment => vec![
            v.as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect::<Vec<_>>()
                .join(", "),
        ],
        Kind::Panels => {
            let a = v.as_array().unwrap();
            vec![if a.is_empty() {
                "none".into()
            } else {
                a.iter()
                    .map(|v| format!("{} {}", v["page"].as_str().unwrap(), v["rows"]))
                    .collect::<Vec<_>>()
                    .join(", ")
            }]
        }
        _ => vec![v.to_string()],
    }
}
pub(super) fn import(component: Component, path: &Path, bytes: &[u8]) -> Result<Profile, String> {
    let mut profile = Profile {
        schema: 1,
        component,
        enabled: true,
        values: BTreeMap::new(),
    };
    match component {
        Component::Rei => {
            let document = json(bytes)?;
            let native = document
                .pointer("/basics/keyBindings/useNativeKeybinds")
                .and_then(Value::as_bool)
                == Some(true);
            for d in definitions().iter().filter(|d| d.component == component) {
                if native && d.kind == Kind::Keys {
                    continue;
                }
                if let Some(v) = document
                    .pointer(&pointer(&d.key))
                    .and_then(|v| rei_decode(d, v))
                    .filter(|v| d.valid(v))
                {
                    profile.values.insert(d.key.clone(), v);
                }
            }
        }
        Component::Emi | Component::Jei => {
            let css = component == Component::Emi;
            let mut document = if css {
                Document::css(utf8(bytes)?.into())?
            } else {
                Document::ini(utf8(bytes)?.into(), '=')?
            };
            let directory = if path.ends_with(JEI_DEFAULT) {
                path.ancestors().nth(5)
            } else if path.ends_with(JEI) {
                path.ancestors().nth(4)
            } else {
                None
            };
            if path.ends_with(JEI_DEFAULT)
                && let Some(directory) = directory
                && let Some(overrides) = read(&safe_relative(directory, JEI)?)?
            {
                let active = Document::ini(utf8(&overrides)?.into(), '=')?;
                // Read effective layer without importing private defaults/history.
                let mut changes = BTreeMap::new();
                for d in definitions()
                    .iter()
                    .filter(|d| d.component == component && d.kind != Kind::Keys)
                {
                    for key in std::iter::once(d.key.as_str()).chain(jei_alias(&d.key)) {
                        let values = active.values(key);
                        if !values.is_empty() {
                            changes.insert(
                                key.to_owned(),
                                values.iter().map(|s| s.to_string()).collect(),
                            );
                        }
                    }
                }
                document = Document::ini(utf8(&document.patch(changes)?)?.into(), '=')?;
            }
            let options = directory
                .map(|dir| read(&safe_relative(dir, "options.txt")?))
                .transpose()?
                .flatten()
                .map(|b| Document::ini(utf8(&b)?.into(), ':'))
                .transpose()?;
            for d in definitions().iter().filter(|d| d.component == component) {
                let values = if let Some(option) = &d.option {
                    options
                        .as_ref()
                        .map(|o| o.values(option))
                        .unwrap_or_default()
                } else {
                    let values = document.values(&d.key);
                    match jei_alias(&d.key) {
                        Some(alias) if values.is_empty() && !css => document.values(alias),
                        _ => values,
                    }
                };
                if let Some(v) = text_decode(d, &values, css).filter(|v| d.valid(v)) {
                    profile.values.insert(d.key.clone(), v);
                }
            }
        }
    }
    if profile.values.is_empty() {
        return Err("No supported recipe-viewer settings found".into());
    }
    profile.validate()?;
    Ok(profile)
}
#[cfg(test)]
pub(super) fn apply(
    profile: &Profile,
    directory: &Path,
    trusted: bool,
    keys_trusted: bool,
) -> Result<compatibility::Selection, String> {
    apply_with(
        profile,
        directory,
        trusted,
        keys_trusted,
        Variant::default(),
    )
}
/// An older audited build of the same format. `absent` settings do not exist there: they are
/// neither created nor taken from the template, and stay pending. `renamed` maps a Noxmera
/// key to the name that build uses in its file.
#[derive(Clone, Copy, Default)]
pub(super) struct Variant {
    pub absent: &'static [&'static str],
    pub renamed: &'static [(&'static str, &'static str)],
}
/// Settings JEI renamed with Minecraft's `ResourceLocation` → `Identifier` (1.21.11): the name
/// JEI 19.x and earlier use. Imports accept both.
pub(super) const JEI_RESOURCE_LOCATION: &[(&str, &str)] = &[(
    "search.identifierSearchMode",
    "search.resourceLocationSearchMode",
)];
fn jei_alias(key: &str) -> Option<&'static str> {
    JEI_RESOURCE_LOCATION
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, a)| *a)
}
pub(super) fn apply_with(
    profile: &Profile,
    directory: &Path,
    trusted: bool,
    keys_trusted: bool,
    variant: Variant,
) -> Result<compatibility::Selection, String> {
    let absent = variant.absent;
    let mut selection = compatibility::Selection::waiting(profile.values.keys());
    let mut writes = Vec::<(std::path::PathBuf, Option<Vec<u8>>, Vec<u8>)>::new();
    if profile.component == Component::Rei {
        let path = safe_relative(directory, REI)?;
        let previous = read(&path)?;
        if previous.is_none() && !trusted {
            return Ok(selection);
        }
        let mut document = if let Some(bytes) = &previous {
            json(bytes)?
        } else {
            let mut template: Value = serde_json::from_str(include_str!("template-rei.json"))
                .expect("audited REI defaults");
            for key in absent {
                let path = pointer(key);
                let (parent, name) = path.rsplit_once('/').expect("pointer");
                if let Some(map) = template.pointer_mut(parent).and_then(Value::as_object_mut) {
                    map.remove(name);
                }
            }
            template
        };
        let native = document
            .pointer("/basics/keyBindings/useNativeKeybinds")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut keys_waiting = 0;
        for d in definitions()
            .iter()
            .filter(|d| d.component == profile.component)
        {
            let Some(value) = profile.values.get(&d.key) else {
                continue;
            };
            if absent.contains(&d.key.as_str()) {
                continue;
            }
            let old = document.pointer(&pointer(&d.key));
            // A binding REI already wrote as {keyCode, modifier<=7} proves the format, so a
            // new Cloth build keeps working. Only creating a missing binding needs the audit.
            let proven = previous.is_some() && old.is_some();
            if d.kind == Kind::Keys && (native || !(keys_trusted || proven)) {
                keys_waiting += 1;
                continue;
            }
            if !trusted && old.is_none() {
                continue;
            }
            if old.is_some_and(|v| !rei_decode(d, v).is_some_and(|v| d.valid(&v))) {
                continue;
            }
            let encoded = rei_encode(d, value, old);
            put(&mut document, &d.key, encoded)?;
            selection.accept(&d.key);
        }
        if keys_waiting > 0 {
            // Values stay private; the reason lets a support log explain unchanged keys.
            log::info!(
                "Sync REI: {keys_waiting} key bindings wait (Cloth audited={keys_trusted}, config present={}, native mode={native})",
                previous.is_some()
            );
        }
        if !selection.applied.is_empty() {
            writes.push((
                path,
                previous,
                serde_json::to_vec_pretty(&document).map_err(|_| invalid())?,
            ));
        }
    } else {
        let css = profile.component == Component::Emi;
        let path = safe_relative(directory, if css { EMI } else { JEI })?;
        let previous = read(&path)?;
        let document = if css {
            Document::css(utf8(previous.as_deref().unwrap_or_default())?.into())?
        } else {
            Document::ini(utf8(previous.as_deref().unwrap_or_default())?.into(), '=')?
        };
        // A missing active JEI layer inherits its default file for type validation.
        let fallback = if !css {
            read(&safe_relative(directory, JEI_DEFAULT)?)?
                .map(|b| Document::ini(utf8(&b)?.into(), '='))
                .transpose()?
        } else {
            None
        };
        let option_path = safe_relative(directory, "options.txt")?;
        let option_previous = if css { None } else { read(&option_path)? };
        let mut options = option_previous
            .as_ref()
            .map(|b| Document::ini(utf8(b)?.into(), ':'))
            .transpose()?;
        let mut changes = BTreeMap::new();
        let mut key_changes = BTreeMap::new();
        for d in definitions()
            .iter()
            .filter(|d| d.component == profile.component)
        {
            let Some(value) = profile.values.get(&d.key) else {
                continue;
            };
            if let Some(key) = &d.option {
                let Some(options) = options.as_ref() else {
                    continue;
                };
                let old = options.values(key);
                if (!trusted && old.is_empty())
                    || (!old.is_empty()
                        && !text_decode(d, &old, false).is_some_and(|v| d.valid(&v)))
                {
                    continue;
                }
                key_changes.insert(key.clone(), text_encode(d, value, false));
                selection.accept(&d.key);
                continue;
            }
            if absent.contains(&d.key.as_str()) {
                continue;
            }
            let key = variant
                .renamed
                .iter()
                .find(|(k, _)| *k == d.key)
                .map_or(d.key.as_str(), |(_, name)| name);
            let active = document.values(key);
            let old = if active.is_empty() {
                fallback.as_ref().map(|f| f.values(key)).unwrap_or_default()
            } else {
                active
            };
            if (previous.is_none() && !trusted)
                || (!trusted && old.is_empty())
                || (!old.is_empty() && !text_decode(d, &old, css).is_some_and(|v| d.valid(&v)))
            {
                continue;
            }
            changes.insert(key.to_owned(), text_encode(d, value, css));
            selection.accept(&d.key);
        }
        if css {
            // A partial retry must not collide with a sidebar edited since the
            // other half was consumed. EMI itself drops overlapping pages.
            for side in ["left", "right", "top", "bottom"] {
                let keys = [
                    format!("ui.{side}-sidebar-pages"),
                    format!("ui.{side}-sidebar-subpanels"),
                ];
                if !keys.iter().any(|k| changes.contains_key(k)) {
                    continue;
                }
                let values = keys
                    .iter()
                    .map(|key| {
                        let d = definitions()
                            .iter()
                            .find(|d| d.component == Component::Emi && d.key == *key)
                            .unwrap();
                        if changes.contains_key(key) {
                            profile.values.get(key).cloned()
                        } else {
                            let current = document.values(key);
                            if current.is_empty() && trusted {
                                Some(d.default.clone())
                            } else {
                                text_decode(d, &current, true).filter(|v| d.valid(v))
                            }
                        }
                    })
                    .collect::<Vec<_>>();
                let compatible = match (&values[0], &values[1]) {
                    (Some(pages), Some(panels)) => !panels.as_array().unwrap().iter().any(|p| {
                        pages
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|page| Some(page) == p.get("page"))
                    }),
                    _ => false,
                };
                if !compatible {
                    for key in keys {
                        if changes.remove(&key).is_some() {
                            selection.applied.remove(&key);
                            selection.deferred.insert(key);
                        }
                    }
                }
            }
        }
        if !changes.is_empty() {
            writes.push((path, previous, document.patch(changes)?));
        }
        if !key_changes.is_empty() {
            writes.push((
                option_path,
                option_previous,
                options.take().unwrap().patch(key_changes)?,
            ));
        }
    }
    // Parse/validate all files before writing any. Then preserve the bounded CAS
    // behavior shared with the other Sync adapters; no game runs under a reservation.
    if writes
        .iter()
        .any(|(_, _, bytes)| bytes.len() > crate::mod_settings::LIMIT as usize)
    {
        return Err("Recipe-viewer configuration exceeds 256 KiB; original kept".into());
    }
    for (path, previous, _) in &writes {
        if read(path)?.as_deref() != previous.as_deref() {
            return Err("Mod settings changed during synchronization".into());
        }
    }
    for (path, previous, bytes) in writes {
        if previous.as_deref() != Some(bytes.as_slice()) {
            atomic(&path, &bytes, previous.as_deref())?;
        }
    }
    Ok(selection)
}
