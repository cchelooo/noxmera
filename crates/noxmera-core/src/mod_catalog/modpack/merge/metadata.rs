//! What a JAR declares about its mods, including the JARs nested inside it.
use super::{err, ranges::Range};
use crate::{mod_catalog::DownloadControl, mods};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::Path,
};

#[derive(Clone, Debug)]
pub struct Dependency {
    pub id: String,
    pub range: Range,
    pub optional: bool,
    pub incompatible: bool,
}
#[derive(Clone, Debug)]
pub struct Mod {
    pub root: bool,
    pub id: String,
    pub version: String,
    pub dependencies: Vec<Dependency>,
    pub provides: Vec<String>,
}

impl Mod {
    /// Approximate bytes its metadata keeps in memory, for the review's budget.
    pub fn weight(&self) -> usize {
        self.id.len()
            + self.version.len()
            + self.provides.iter().map(String::len).sum::<usize>()
            + self
                .dependencies
                .iter()
                .map(|dep| {
                    dep.id.len()
                        + 64
                        + dep
                            .range
                            .alternatives
                            .iter()
                            .map(String::len)
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}

#[derive(Default)]
pub struct Budget {
    count: usize,
    bytes: u64,
}
#[cfg(test)]
pub fn read(path: &Path, loader: &str, control: &DownloadControl) -> Result<Vec<Mod>, String> {
    read_bounded(path, loader, &mut Budget::default(), control)
}
pub fn read_bounded(
    path: &Path,
    loader: &str,
    budget: &mut Budget,
    control: &DownloadControl,
) -> Result<Vec<Mod>, String> {
    nested(
        path,
        loader,
        0,
        &mut budget.count,
        &mut budget.bytes,
        control,
    )
}
fn nested(
    path: &Path,
    loader: &str,
    depth: usize,
    count: &mut usize,
    total: &mut u64,
    control: &DownloadControl,
) -> Result<Vec<Mod>, String> {
    control.check()?;
    *count += 1;
    if depth > 8 || *count > 8192 {
        return Err("Demasiados JAR anidados".into());
    }
    let mut archive = mods::archive(path)?;
    let has = |name: &str| archive.index_for_name(name).is_some();
    let name = if loader == "quilt" && has("quilt.mod.json") {
        "quilt.mod.json"
    } else if matches!(loader, "fabric" | "quilt") && has("fabric.mod.json") {
        "fabric.mod.json"
    } else if loader == "neoforge" && has("META-INF/neoforge.mods.toml") {
        "META-INF/neoforge.mods.toml"
    } else if matches!(loader, "forge" | "neoforge") && has("META-INF/mods.toml") {
        "META-INF/mods.toml"
    } else {
        return Err("No hay metadatos de dependencias compatibles con este modloader".into());
    };
    let raw = mods::read_entry(&mut archive, name, 256 * 1024)?;
    let mut embedded = vec![];
    let mut jarjar: Vec<String> = vec![];
    let mut mods = if name == "fabric.mod.json" {
        let value = mods::fabric_json::parse(&raw)?;
        if value["schemaVersion"].as_u64() != Some(1) {
            return Err("Solo se puede validar fabric.mod.json schema 1".into());
        }
        let mut item = Mod {
            root: depth == 0,
            id: string(&value, "id")?,
            version: string(&value, "version")?,
            dependencies: vec![],
            provides: vec![],
        };
        for (key, optional, incompatible) in [("depends", false, false), ("breaks", false, true)] {
            if let Some(deps) = value.get(key) {
                for (id, range) in deps.as_object().ok_or("Dependencias Fabric inválidas")? {
                    item.dependencies.push(Dependency {
                        id: valid_id(id)?,
                        range: json_range(range)?,
                        optional,
                        incompatible,
                    });
                }
            }
        }
        if let Some(provides) = value["provides"].as_array() {
            for id in provides {
                item.provides
                    .push(valid_id(id.as_str().ok_or("Alias Fabric inválido")?)?);
            }
        }
        if let Some(jars) = value.get("jars") {
            for jar in jars.as_array().ok_or("Lista jars inválida")? {
                embedded.push(string(jar, "file")?);
            }
        }
        vec![item]
    } else if name == "quilt.mod.json" {
        // Quilt's conditional dependency expressions need its own resolver. Do not silently
        // reinterpret them as Fabric or apply a combination we cannot validate.
        return Err("La combinación de metadatos Quilt todavía no está soportada; instala este pack como nueva instancia".into());
    } else {
        let text = std::str::from_utf8(&raw).map_err(|_| "TOML no UTF-8")?;
        let value: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
        let language = value
            .get("modLoader")
            .and_then(toml::Value::as_str)
            .ok_or("Falta modLoader en TOML")?;
        if !matches!(language, "javafml" | "lowcodefml") {
            return Err(format!(
                "No se puede validar el proveedor de lenguaje {language}"
            ));
        }
        let language_range = value
            .get("loaderVersion")
            .and_then(toml::Value::as_str)
            .ok_or("Falta loaderVersion en TOML")?;
        let mut items = vec![];
        let list = value
            .get("mods")
            .and_then(toml::Value::as_array)
            .ok_or("Lista mods.toml inválida")?;
        for item in list {
            let id = valid_id(
                item.get("modId")
                    .and_then(toml::Value::as_str)
                    .ok_or("modId inválido")?,
            )?;
            let mut version = item
                .get("version")
                .and_then(toml::Value::as_str)
                .unwrap_or("1")
                .to_owned();
            if version == "${file.jarVersion}" {
                let manifest = mods::read_entry(&mut archive, "META-INF/MANIFEST.MF", 256 * 1024)?;
                version = mods::manifest_attribute(
                    std::str::from_utf8(&manifest).map_err(|_| "Manifest inválido")?,
                    "Implementation-Version",
                )
                .ok_or("No hay Implementation-Version")?;
            }
            if version.contains("${") {
                return Err("Versión TOML con sustitución no compatible".into());
            }
            // Forge's loaderVersion is the Forge version itself. NeoForge's is the FML
            // version, which is not the installed NeoForge version: mods state that one
            // as a `neoforge` dependency instead.
            let mut dependencies = if loader == "forge" {
                vec![Dependency {
                    id: "forge".into(),
                    range: Range {
                        alternatives: vec![language_range.into()],
                        maven: true,
                    },
                    optional: false,
                    incompatible: false,
                }]
            } else {
                vec![]
            };
            if let Some(deps) = value.get("dependencies").and_then(|v| v.get(&id)) {
                for dep in deps.as_array().ok_or("Dependencias TOML inválidas")? {
                    let side = dep
                        .get("side")
                        .and_then(toml::Value::as_str)
                        .unwrap_or("BOTH");
                    // Server-side, conditional or unknown rules cannot stop the client
                    // from loading; leave them to the game instead of guessing.
                    if !matches!(side, "BOTH" | "CLIENT")
                        || dep.get("features").is_some()
                        || dep.get("unless").is_some()
                    {
                        continue;
                    }
                    let kind = dep
                        .get("type")
                        .and_then(toml::Value::as_str)
                        .map(str::to_ascii_lowercase);
                    let mandatory = dep.get("mandatory").and_then(toml::Value::as_bool);
                    let kind = kind.unwrap_or_else(|| {
                        if mandatory == Some(false) {
                            "optional".into()
                        } else {
                            "required".into()
                        }
                    });
                    if !matches!(kind.as_str(), "required" | "optional" | "incompatible") {
                        continue;
                    }
                    let optional = match mandatory {
                        Some(mandatory) if kind != "incompatible" => !mandatory,
                        _ => kind == "optional",
                    };
                    let range = dep
                        .get("versionRange")
                        .and_then(toml::Value::as_str)
                        .unwrap_or("");
                    dependencies.push(Dependency {
                        id: valid_id(
                            dep.get("modId")
                                .and_then(toml::Value::as_str)
                                .ok_or("modId de dependencia inválido")?,
                        )?,
                        range: Range {
                            alternatives: vec![range.into()],
                            maven: true,
                        },
                        optional,
                        incompatible: kind == "incompatible",
                    });
                }
            }
            items.push(Mod {
                root: depth == 0,
                id,
                version,
                dependencies,
                provides: vec![],
            });
        }
        // JarJar ships libraries and mods inside the JAR. Their mods are read like Fabric's
        // nested JARs; plain libraries have no mod metadata and are skipped.
        if archive
            .index_for_name("META-INF/jarjar/metadata.json")
            .is_some()
        {
            let raw = mods::read_entry(&mut archive, "META-INF/jarjar/metadata.json", 256 * 1024)?;
            let value: Value = serde_json::from_slice(&raw).map_err(|_| "JarJar inválido")?;
            for jar in value["jars"].as_array().into_iter().flatten() {
                if let Some(path) = jar["path"].as_str() {
                    jarjar.push(path.to_owned());
                }
            }
        }
        items
    };
    let nested_jars = embedded
        .into_iter()
        .map(|jar| (jar, true))
        .chain(jarjar.into_iter().map(|jar| (jar, false)));
    for (jar, required) in nested_jars {
        if jar.starts_with('/')
            || jar.contains('\\')
            || jar.split('/').any(|p| p == ".." || p.is_empty())
        {
            return Err("Ruta de JAR anidado inválida".into());
        }
        let mut file = archive
            .by_name(&jar)
            .map_err(|_| format!("Falta el JAR anidado {jar}"))?;
        if file.size() > 512 * 1024 * 1024 {
            return Err("JAR anidado demasiado grande".into());
        }
        let mut temporary = tempfile::NamedTempFile::new().map_err(err)?;
        let mut buffer = [0; 32 * 1024];
        loop {
            control.check()?;
            let n = file.read(&mut buffer).map_err(err)?;
            if n == 0 {
                break;
            }
            *total += n as u64;
            if *total > 2 * 1024 * 1024 * 1024 {
                return Err("Demasiados bytes de JAR anidados".into());
            }
            temporary.write_all(&buffer[..n]).map_err(err)?;
        }
        drop(file);
        match nested(temporary.path(), loader, depth + 1, count, total, control) {
            Ok(found) => mods.extend(found),
            Err(error) if required || control.check().is_err() => return Err(error),
            Err(_) => {}
        }
    }
    if mods.is_empty() {
        return Err("El JAR no declara mods".into());
    }
    Ok(mods)
}
fn string(value: &Value, key: &str) -> Result<String, String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .map(str::to_owned)
        .ok_or_else(|| format!("Campo {key} inválido"))
}
fn valid_id(id: &str) -> Result<String, String> {
    if id.is_empty()
        || id.len() > 256
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err("ID de mod inválido".into());
    }
    Ok(id.into())
}
fn json_range(value: &Value) -> Result<Range, String> {
    let alternatives = if let Some(value) = value.as_str() {
        vec![value.into()]
    } else {
        value
            .as_array()
            .ok_or("Rango Fabric inválido")?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or("Rango Fabric inválido".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    if alternatives.is_empty()
        || alternatives.len() > 256
        || alternatives.iter().any(|r| r.len() > 1024)
    {
        return Err("Rango Fabric demasiado grande o vacío".into());
    }
    Ok(Range {
        alternatives,
        maven: false,
    })
}

pub fn overrides(path: &Path) -> Result<Value, String> {
    let mut bytes = vec![];
    std::fs::File::open(path)
        .map_err(err)?
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > 256 * 1024 {
        return Err("Overrides de Fabric demasiado grandes".into());
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Overrides de dependencias de Fabric inválidos")?;
    let object = value.as_object().ok_or("Overrides Fabric inválidos")?;
    if value["version"] != 1
        || object
            .keys()
            .any(|key| !matches!(key.as_str(), "version" | "overrides"))
    {
        return Err("Formato de overrides Fabric no compatible".into());
    }
    let rules = value["overrides"]
        .as_object()
        .ok_or("Faltan reglas de overrides Fabric")?;
    let mut count = 0;
    for (id, rules) in rules {
        // Override selectors need not be valid mod IDs: Fabric ignores selectors
        // that do not match any metadata ID (packs also use them for comments).
        if id.len() > 256 {
            return Err("Selector de override Fabric demasiado largo".into());
        }
        for (key, deps) in rules
            .as_object()
            .ok_or("Reglas de overrides Fabric inválidas")?
        {
            let kind = key.strip_prefix(['+', '-']).unwrap_or(key);
            if !matches!(
                kind,
                "depends" | "breaks" | "conflicts" | "recommends" | "suggests"
            ) {
                return Err(format!("Override Fabric desconocido: {key}"));
            }
            for (id, range) in deps
                .as_object()
                .ok_or("Lista de overrides Fabric inválida")?
            {
                count += 1;
                if count > 8192 {
                    return Err("Demasiadas reglas de overrides Fabric".into());
                }
                if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
                    return Err("ID de dependencia en overrides Fabric inválido".into());
                }
                json_range(range)?;
            }
        }
    }
    Ok(value)
}

pub fn apply_overrides(mods: &mut [Mod], value: &Value) -> Result<(), String> {
    for item in mods {
        let Some(rules) = value["overrides"].get(&item.id) else {
            continue;
        };
        for (kind, incompatible) in [("depends", false), ("breaks", true)] {
            let replace = rules.get(kind).and_then(Value::as_object);
            if replace.is_some() {
                item.dependencies
                    .retain(|dep| dep.incompatible != incompatible);
            } else if let Some(remove) = rules.get(format!("-{kind}")).and_then(Value::as_object) {
                item.dependencies.retain(|dep| {
                    dep.incompatible != incompatible || !remove.contains_key(&dep.id)
                });
            }
            if let Some(add) =
                replace.or_else(|| rules.get(format!("+{kind}")).and_then(Value::as_object))
            {
                for (id, range) in add {
                    item.dependencies.push(Dependency {
                        id: id.clone(),
                        range: json_range(range)?,
                        optional: false,
                        incompatible,
                    });
                }
            }
        }
    }
    Ok(())
}
