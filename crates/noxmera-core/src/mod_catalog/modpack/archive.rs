//! Reads a `.mrpack` or CurseForge ZIP. Its paths come from outside, so each one is checked
//! before anything is extracted.
use super::*;
use crate::instance_import::archive::{bounded_archive, validate_path};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
use zip::ZipArchive;

pub(super) const MAX_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub(super) struct Pack {
    pub manifest: Manifest,
    pub files: Vec<PackFile>,
    zip: ZipArchive<File>,
    // Drop the ZIP handle before removing its directory (important on Windows).
    _source: Option<tempfile::TempDir>,
    overrides: Vec<(usize, String, u64)>,
    pub override_bytes: u64,
}
impl Pack {
    pub fn retain_archive(&mut self, source: tempfile::TempDir) {
        self._source = Some(source);
    }
    pub fn override_count(&self) -> usize {
        self.overrides.len()
    }
}

fn destination(path: &str) -> Result<(), String> {
    validate_path(path)?;
    let first = path.split('/').next().unwrap().to_ascii_lowercase();
    if first == "instance.json"
        || first.starts_with(".noxmera")
        || first.starts_with("noxmera-")
        || path
            .split('/')
            .any(|p| p.eq_ignore_ascii_case("session.lock"))
    {
        return Err(format!(
            "El modpack intenta reemplazar un archivo del launcher: {path}"
        ));
    }
    Ok(())
}

// Minecraft recreates world locks. Exported tutorial worlds (including YOSBR
// defaults) may contain them; validate their paths, then omit the stale files.
fn session_lock(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("session.lock"))
}

pub(super) fn record(targets: &mut BTreeMap<String, String>, path: &str) -> Result<(), String> {
    destination(path)?;
    let key = path.to_lowercase();
    if targets.get(&key).is_some_and(|old| old != path) {
        return Err(format!("Rutas incompatibles en Windows: {path}"));
    }
    let mut parent = key.as_str();
    while let Some((next, _)) = parent.rsplit_once('/') {
        if targets.contains_key(next) {
            return Err(format!("Archivo usado como carpeta: {path}"));
        }
        parent = next;
    }
    let prefix = format!("{key}/");
    if targets
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(key, _)| key.starts_with(&prefix))
    {
        return Err(format!("Carpeta usada como archivo: {path}"));
    }
    targets.insert(key, path.into());
    Ok(())
}

pub(super) fn prepare(
    store: &InstanceStore,
    path: &Path,
    optional: bool,
    control: &DownloadControl,
) -> Result<(Pack, tempfile::TempDir, Instance), String> {
    let mut zip = open(path, control)?;
    let manifest: Manifest = read_manifest(&mut zip, "modrinth.index.json")?;
    prepare_contents(
        store,
        zip,
        manifest,
        optional,
        &["overrides/", "client-overrides/"],
        control,
    )
}

pub(super) fn open(path: &Path, control: &DownloadControl) -> Result<ZipArchive<File>, String> {
    control.check()?;
    let mut zip = bounded_archive(path)?;
    if zip.len() > 50_000 {
        return Err("El modpack contiene demasiadas entradas".into());
    }
    let mut names = HashSet::new();
    let mut expanded = 0u64;
    for index in 0..zip.len() {
        control.check()?;
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        let name = name.trim_end_matches('/');
        validate_path(name)?;
        if !names.insert(name.to_lowercase())
            || !matches!(
                entry.unix_mode().unwrap_or(0) & 0o170000,
                0 | 0o100000 | 0o040000
            )
        {
            return Err(format!(
                "Entrada duplicada, enlace o archivo especial: {name}"
            ));
        }
        expanded = expanded
            .checked_add(entry.size())
            .filter(|n| *n <= MAX_BYTES)
            .ok_or("El modpack supera 16 GiB descomprimidos")?;
    }
    Ok(zip)
}

pub(super) fn read_manifest<T: serde::de::DeserializeOwned>(
    zip: &mut ZipArchive<File>,
    name: &str,
) -> Result<T, String> {
    let mut bytes = vec![];
    zip.by_name(name)
        .map_err(|_| format!("Falta {name}"))?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("Manifiesto de modpack demasiado grande".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("Manifiesto de modpack inválido: {e}"))
}

pub(super) fn prepare_contents(
    store: &InstanceStore,
    mut zip: ZipArchive<File>,
    mut manifest: Manifest,
    optional: bool,
    prefixes: &[&str],
    control: &DownloadControl,
) -> Result<(Pack, tempfile::TempDir, Instance), String> {
    if manifest.format_version != 1
        || manifest.game != "minecraft"
        || manifest.files.len() > 10_000
        || manifest.version_id.is_empty()
        || manifest.version_id.len() > 256
        || manifest.name.len() > 1024
    {
        return Err("Formato de modpack no compatible".into());
    }
    let instance = instance(&manifest)?;
    let mut targets = BTreeMap::new();
    let mut downloads = HashSet::new();
    let mut total = 0u64;
    for file in &manifest.files {
        if session_lock(&file.path) {
            validate_path(&file.path)?;
            continue;
        }
        record(&mut targets, &file.path)?;
        if !downloads.insert(file.path.to_lowercase())
            || file.downloads.is_empty()
            || file.downloads.len() > 8
            || file.file_size > 512 * 1024 * 1024
            || file.hashes.sha1.len() != 40
            || file.hashes.sha512.len() != 128
            || !file
                .hashes
                .sha1
                .bytes()
                .chain(file.hashes.sha512.bytes())
                .all(|b| b.is_ascii_hexdigit())
            || file.downloads.iter().any(|url| {
                url.len() > 8192
                    || url.chars().any(char::is_whitespace)
                    || reqwest::Url::parse(url)
                        .ok()
                        .is_none_or(|url| !allowed_url(&url))
            })
        {
            return Err(format!("Archivo de modpack inválido: {}", file.path));
        }
        total = total
            .checked_add(file.file_size)
            .filter(|n| *n <= MAX_BYTES)
            .ok_or("El modpack supera 16 GiB")?;
    }
    let files: Vec<_> = std::mem::take(&mut manifest.files)
        .into_iter()
        .filter(|file| !session_lock(&file.path) && file.include(optional))
        .collect();
    let mut overrides = vec![];
    let mut override_bytes = 0;
    for prefix in prefixes {
        for index in 0..zip.len() {
            control.check()?;
            let entry = zip.by_index(index).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|e| e.to_string())?;
            if let Some(path) = name.strip_prefix(*prefix) {
                if session_lock(path) {
                    validate_path(path)?;
                    continue;
                }
                record(&mut targets, path)?;
                override_bytes += entry.size();
                if total
                    .checked_add(override_bytes)
                    .is_none_or(|n| n > MAX_BYTES)
                {
                    return Err("El modpack supera 16 GiB".into());
                }
                overrides.push((index, path.to_owned(), entry.size()));
            }
        }
    }
    let root = store.paths().instances();
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let staging = tempfile::Builder::new()
        .prefix(".noxmera-modpack-")
        .tempdir_in(root.parent().ok_or("Destino inválido")?)
        .map_err(|e| e.to_string())?;
    fs::create_dir(staging.path().join("data")).map_err(|e| e.to_string())?;
    Ok((
        Pack {
            manifest,
            files,
            zip,
            _source: None,
            overrides,
            override_bytes,
        },
        staging,
        instance,
    ))
}

pub(super) fn validate_downloads(pack: &Pack, files: &[DownloadFile]) -> Result<(), String> {
    let mut targets = BTreeMap::new();
    let mut names = HashSet::new();
    let mut total = pack.override_bytes;
    for file in files {
        record(&mut targets, &file.name)?;
        if !names.insert(file.name.to_lowercase()) {
            return Err(format!(
                "Dos archivos del modpack usan el mismo destino: {}",
                file.name
            ));
        }
        total = total
            .checked_add(file.size)
            .filter(|n| *n <= MAX_BYTES)
            .ok_or("El modpack supera 16 GiB")?;
    }
    for (_, path, _) in &pack.overrides {
        record(&mut targets, path)?;
    }
    Ok(())
}

fn instance(manifest: &Manifest) -> Result<Instance, String> {
    let minecraft = manifest
        .dependencies
        .get("minecraft")
        .ok_or("El modpack no especifica Minecraft")?;
    let mut instance = Instance::new(display_name(&manifest.name), minecraft.clone());
    for (key, value) in &manifest.dependencies {
        if value.is_empty()
            || value.len() > 96
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        {
            return Err(format!("Versión de dependencia inválida: {key}"));
        }
        let loader = match key.as_str() {
            "minecraft" => continue,
            "fabric-loader" => "fabric",
            "quilt-loader" => "quilt",
            "forge" => "forge",
            "neoforge" => "neoforge",
            _ => return Err(format!("Dependencia de modpack no compatible: {key}")),
        };
        if instance.loader.is_some() {
            return Err("El modpack requiere más de un loader".into());
        }
        instance.loader = Some(loader.into());
        instance.loader_version = Some(if loader == "forge" {
            value
                .strip_prefix(&format!("{minecraft}-"))
                .unwrap_or(value)
                .into()
        } else {
            value.clone()
        });
    }
    instance.override_mod_loader = Some(true);
    Ok(instance)
}

pub(super) fn display_name(title: &str) -> String {
    let mut name: String = title
        .chars()
        .take(80)
        .map(|ch| {
            if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    name = name.trim().trim_end_matches('.').trim().into();
    if crate::storage::validate_portable_name(&name).is_err() {
        "Modpack".into()
    } else {
        name
    }
}

pub(super) fn extract(
    pack: &mut Pack,
    target: &Path,
    control: &DownloadControl,
    reporter: &mut Reporter,
) -> Result<(), String> {
    let mut buffer = [0; 64 * 1024];
    for (index, relative, expected) in &pack.overrides {
        control.check()?;
        reporter.value.file_index += 1;
        reporter.value.file = relative.clone();
        reporter.emit(true);
        let path = target.join(relative);
        fs::create_dir_all(path.parent().ok_or("Ruta inválida")?).map_err(|e| e.to_string())?;
        let mut input = pack.zip.by_index(*index).map_err(|e| e.to_string())?;
        let mut output = File::create(path).map_err(|e| e.to_string())?;
        let mut size = 0u64;
        loop {
            control.check()?;
            let count = input.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > *expected {
                return Err("Entrada ZIP supera su tamaño".into());
            }
            output
                .write_all(&buffer[..count])
                .map_err(|e| e.to_string())?;
            reporter.value.downloaded_bytes += count as u64;
            reporter.emit(false);
        }
        if size != *expected {
            return Err("Entrada ZIP incompleta".into());
        }
    }
    control.check()
}
