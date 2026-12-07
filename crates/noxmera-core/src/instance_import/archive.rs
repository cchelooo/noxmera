//! Prism/MultiMC instance ZIP interchange. Never executes launcher configuration.
use super::{DetectedInstance, ImportPhase, ImportProgress, Source, copy, is_link, read_instance};
use crate::{Instance, InstanceStore};
use serde_json::json;
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::AtomicBool,
    time::Instant,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions as FileOptions};

const MAX_ENTRIES: usize = 200_005;
const MAX_CENTRAL: u64 = 64 * 1024 * 1024;
const MAX_BYTES: u64 = 512 * 1024 * 1024 * 1024;
const PLAY_TIME_FILE: &str = "noxmera-playtime.json";

struct Profile {
    zip: ZipArchive<File>,
    candidate: DetectedInstance,
    game: String,
    play_time: Option<crate::playtime::PlayTime>,
}

/// Checks the ZIP and reads just bounded profile metadata, without extracting game data.
pub fn inspect_zip(path: &Path) -> Result<DetectedInstance, String> {
    Ok(open_profile(path)?.candidate)
}

pub(super) fn legacy_inventory(path: &Path) -> Result<super::origin::Inventory, String> {
    let mut profile = open_profile(path)?;
    let prefix = format!("{}mods/", profile.game);
    let mut mods = std::collections::BTreeMap::new();
    for index in 0..profile.zip.len() {
        let entry = profile.zip.by_index(index).map_err(|e| e.to_string())?;
        let full = entry.name().map_err(|e| e.to_string())?;
        if let Some(name) = full.strip_prefix(&prefix) {
            if name.starts_with(".index/") {
                continue;
            }
            if entry.is_dir() && name.is_empty() {
                continue;
            }
            if name.contains('/') || mods.len() >= 4096 {
                return Err("Perfil de mods no comparable".into());
            }
            if super::origin::is_mod(name) {
                mods.insert(name.to_owned(), entry.size());
            }
        }
    }
    let options_name = format!("{}options.txt", profile.game);
    let options = if profile.zip.index_for_name(&options_name).is_some() {
        let mut bytes = Vec::new();
        profile
            .zip
            .by_name(&options_name)
            .map_err(|e| e.to_string())?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 1024 * 1024 {
            return Err("options.txt demasiado grande".into());
        }
        Some(bytes)
    } else {
        None
    };
    Ok((mods, options))
}

fn open_profile(path: &Path) -> Result<Profile, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if is_link(&meta) || !meta.is_file() {
        return Err("El ZIP debe ser un archivo regular".into());
    }
    let path = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let mut zip = bounded_archive(&path)?;
    let mut names = HashSet::new();
    let mut folded = HashSet::new();
    let mut bytes = 0u64;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let full = entry.name().map_err(|e| e.to_string())?.into_owned();
        let name = full.trim_end_matches('/');
        validate_path(name)?;
        if !names.insert(full.clone()) || !folded.insert(name.to_lowercase()) {
            return Err(format!("Entrada ZIP duplicada: {name}"));
        }
        let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
        if !matches!(kind, 0 | 0o100000 | 0o040000) {
            return Err(format!(
                "El ZIP contiene un enlace o archivo especial: {name}"
            ));
        }
        bytes = bytes
            .checked_add(entry.size())
            .filter(|b| *b <= MAX_BYTES)
            .ok_or("El ZIP supera 512 GiB descomprimidos")?;
    }
    let roots: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let prefix = name.strip_suffix("instance.cfg")?;
            if !prefix.is_empty() && !prefix.ends_with('/') {
                return None;
            }
            names
                .contains(&format!("{prefix}mmc-pack.json"))
                .then(|| prefix.to_owned())
        })
        .collect();
    if roots.len() != 1 {
        return Err("El ZIP debe contener una sola instancia Prism/MultiMC con instance.cfg y mmc-pack.json".into());
    }
    let prefix = &roots[0];
    for name in &names {
        if ["patches/", "jarmods/"]
            .iter()
            .any(|p| name.starts_with(&format!("{prefix}{p}")))
            && !name.ends_with('/')
        {
            return Err("El ZIP contiene patches/jarmods personalizados no compatibles".into());
        }
    }
    let temporary = tempfile::tempdir().map_err(|e| e.to_string())?;
    for (name, limit) in [("instance.cfg", 128 * 1024), ("mmc-pack.json", 1024 * 1024)] {
        let mut data = Vec::new();
        zip.by_name(&format!("{prefix}{name}"))
            .map_err(|e| e.to_string())?
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > limit {
            return Err(format!("{name} demasiado grande"));
        }
        fs::write(temporary.path().join(name), data).map_err(|e| e.to_string())?;
    }
    // Noxmera metadata lives beside the Prism profile, outside the game directory.
    // Older exports and third-party profiles legitimately have no play-time file.
    let time_name = format!("{prefix}{PLAY_TIME_FILE}");
    let play_time = if names.contains(&time_name) {
        let mut data = Vec::new();
        zip.by_name(&time_name)
            .map_err(|e| e.to_string())?
            .take(4097)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() > 4096 {
            return Err("Archivo de tiempo jugado demasiado grande".into());
        }
        Some(serde_json::from_slice(&data).map_err(|_| "Archivo de tiempo jugado inválido")?)
    } else {
        None
    };
    let mut candidate = read_instance(Source::Prism, temporary.path())?;
    let config = super::read_ini(&temporary.path().join("instance.cfg"))?;
    let key = config
        .get("iconKey")
        .filter(|key| crate::storage::validate_portable_name(key).is_ok());
    let keys: Vec<&str> = key
        .map(|key| vec![key.as_str(), "icon"])
        .unwrap_or_else(|| vec!["icon"]);
    candidate.icon = keys
        .iter()
        .find_map(|key| {
            super::icons::EXTENSIONS.iter().find_map(|ext| {
                let entry = format!("{prefix}{key}.{ext}");
                names.contains(&entry).then(|| super::SourceIcon::Archive {
                    path: path.clone(),
                    entry,
                })
            })
        })
        .or_else(|| key.and_then(|key| super::icons::builtin(key)));
    candidate.directory = path.clone();
    candidate.game_dir = path.clone();
    candidate.archive = Some(path);
    let minecraft = format!("{prefix}minecraft/");
    let game = if names.iter().any(|n| n.starts_with(&minecraft)) {
        minecraft
    } else {
        format!("{prefix}.minecraft/")
    };
    Ok(Profile {
        zip,
        candidate,
        game,
        play_time,
    })
}

pub(crate) fn validate_path(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains('\\') || name.split('/').count() > 68 {
        return Err(format!("Ruta ZIP no permitida: {name}"));
    }
    for part in name.split('/') {
        crate::storage::validate_portable_name(part)?;
    }
    Ok(())
}

// Bound classic and ZIP64 central directories before zip allocates entry metadata.
pub(crate) fn bounded_archive(path: &Path) -> Result<ZipArchive<File>, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let tail_size = size.min(65_557);
    file.seek(SeekFrom::End(-(tail_size as i64)))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0; tail_size as usize];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let end = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or("ZIP inválido")?;
    if end + 22 > tail.len()
        || end + 22 + u16::from_le_bytes(tail[end + 20..end + 22].try_into().unwrap()) as usize
            != tail.len()
    {
        return Err("Final ZIP inválido".into());
    }
    if tail[end + 4..end + 8] != [0, 0, 0, 0] {
        return Err("ZIP dividido en volúmenes no compatible".into());
    }
    let mut entries = u16::from_le_bytes(tail[end + 10..end + 12].try_into().unwrap()) as u64;
    let mut central = u32::from_le_bytes(tail[end + 12..end + 16].try_into().unwrap()) as u64;
    let end_offset = size - tail_size + end as u64;
    let mut locator = [0; 20];
    if let Some(offset) = end_offset.checked_sub(20) {
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        file.read_exact(&mut locator).map_err(|e| e.to_string())?;
    }
    if &locator[..4] == b"PK\x06\x07" || entries == u16::MAX as u64 || central == u32::MAX as u64 {
        let locator_offset = end_offset.checked_sub(20).ok_or("ZIP64 inválido")?;
        file.seek(SeekFrom::Start(locator_offset))
            .map_err(|e| e.to_string())?;
        if &locator[..4] != b"PK\x06\x07"
            || locator[4..8] != [0; 4]
            || locator[16..20] != [1, 0, 0, 0]
        {
            return Err("Índice ZIP64 no compatible".into());
        }
        let offset = u64::from_le_bytes(locator[8..16].try_into().unwrap());
        if offset
            .checked_add(56)
            .is_none_or(|end| end > locator_offset)
        {
            return Err("ZIP64 truncado".into());
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        let mut record = [0; 56];
        file.read_exact(&mut record).map_err(|e| e.to_string())?;
        if &record[..4] != b"PK\x06\x06" || record[16..24] != [0; 8] {
            return Err("ZIP64 inválido".into());
        }
        entries = u64::from_le_bytes(record[32..40].try_into().unwrap());
        central = u64::from_le_bytes(record[40..48].try_into().unwrap());
    }
    if entries > MAX_ENTRIES as u64 || central > MAX_CENTRAL {
        return Err("El índice ZIP supera los límites de importación".into());
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let zip = ZipArchive::new(file).map_err(|e| e.to_string())?;
    // The reader keeps one entry per name, so a repeated name would hide the other copy
    // from every check that walks the entries.
    if zip.has_duplicate_names() {
        return Err("Entrada ZIP duplicada".into());
    }
    if zip.len() > MAX_ENTRIES || zip.len() as u64 != entries {
        return Err("Demasiadas entradas ZIP".into());
    }
    Ok(zip)
}

fn game_relative<'a>(name: &'a str, game: &str) -> Option<&'a str> {
    let relative = name.strip_prefix(game)?.trim_end_matches('/');
    let first = relative.split('/').next()?;
    if relative.is_empty()
        || copy::excluded_root(&first.to_ascii_lowercase())
        || relative
            .rsplit('/')
            .next()?
            .eq_ignore_ascii_case("session.lock")
    {
        None
    } else {
        Some(relative)
    }
}

pub(super) fn import_zip(
    store: &InstanceStore,
    candidate: &DetectedInstance,
    cancel: &AtomicBool,
    progress: impl Fn(ImportProgress),
) -> Result<Instance, String> {
    copy::cancelled(cancel)?;
    let started = Instant::now();
    progress(ImportProgress::default());
    log::info!("Instance import: ZIP inspection started");
    let path = candidate.archive.as_ref().ok_or("Falta el ZIP")?;
    let mut profile = open_profile(path)?;
    if profile.candidate.instance != candidate.instance {
        return Err("El perfil del ZIP cambió. Vuelve a seleccionar el archivo".into());
    }
    let root = copy::resolve_destination(&store.paths().instances())?;
    // A ZIP stored inside the destination library could be overwritten by an import.
    if path.starts_with(&root) {
        return Err("Elige un ZIP fuera de la carpeta de instancias".into());
    }
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let temporary = tempfile::Builder::new()
        .prefix(".noxmera-import-")
        .tempdir_in(root.parent().ok_or("Destino inválido")?)
        .map_err(|e| e.to_string())?;
    let staged = temporary.path().join("data");
    fs::create_dir(&staged).map_err(|e| e.to_string())?;
    let mut state = ImportProgress {
        phase: ImportPhase::Copying,
        ..Default::default()
    };
    for index in 0..profile.zip.len() {
        let entry = profile.zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        if !entry.is_dir() && game_relative(&name, &profile.game).is_some() {
            state.total_bytes += entry.size();
            state.total_files += 1;
        }
    }
    log::info!(
        "Instance import: ZIP inspected in {} ms; files={}, bytes={}",
        started.elapsed().as_millis(),
        state.total_files,
        state.total_bytes
    );
    progress(state.clone());
    let mut reported = Instant::now();
    let mut buffer = [0; 64 * 1024];
    for index in 0..profile.zip.len() {
        copy::cancelled(cancel)?;
        let mut entry = profile.zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        let Some(relative) = game_relative(&name, &profile.game).map(str::to_owned) else {
            continue;
        };
        let destination = staged.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(destination).map_err(|e| e.to_string())?;
            continue;
        }
        fs::create_dir_all(destination.parent().ok_or("Ruta inválida")?)
            .map_err(|e| e.to_string())?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(|e| e.to_string())?;
        state.file = relative;
        let mut written = 0u64;
        loop {
            copy::cancelled(cancel)?;
            let count = entry.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            written += count as u64;
            if written > entry.size() {
                return Err("Tamaño ZIP descomprimido inesperado".into());
            }
            file.write_all(&buffer[..count])
                .map_err(|e| e.to_string())?;
            state.copied_bytes += count as u64;
            if reported.elapsed().as_millis() >= 100 {
                progress(state.clone());
                reported = Instant::now();
            }
        }
        if written != entry.size() {
            return Err("Archivo ZIP truncado".into());
        }
        state.copied_files += 1;
        if reported.elapsed().as_millis() >= 100 || state.copied_files == state.total_files {
            progress(state.clone());
            reported = Instant::now();
        }
    }
    copy::cancelled(cancel)?;
    state.phase = ImportPhase::Publishing;
    progress(state.clone());
    log::info!(
        "Instance import: ZIP data copied in {} ms; files={}, bytes={}",
        started.elapsed().as_millis(),
        state.copied_files,
        state.copied_bytes
    );
    if let Some(time) = profile.play_time {
        fs::write(
            staged.join(PLAY_TIME_FILE),
            serde_json::to_vec(&time).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    copy::cancelled(cancel)?;
    let imported = store
        .publish_import(&staged, &super::origin::stamp(candidate))
        .map_err(|e| e.to_string())?;
    log::info!(
        "Instance import: ZIP finished in {} ms",
        started.elapsed().as_millis()
    );
    Ok(imported)
}

/// `defaults` is the launcher's (minimum, maximum) Java memory, used to complete a
/// partial override: Prism only stores both values or none.
fn prism_metadata(
    instance: &Instance,
    icon_key: &str,
    defaults: (u32, u32),
) -> Result<(Vec<u8>, Vec<u8>), String> {
    super::validate_version(&instance.version)?;
    crate::storage::validate_portable_name(&instance.name)?;
    let mut components =
        vec![json!({"uid":"net.minecraft","version":instance.version,"important":true})];
    // Loader names are case-insensitive elsewhere (compatibility and launch).
    let loader = instance.loader.as_deref().map(str::to_ascii_lowercase);
    if let Some(loader) = loader.as_deref().filter(|l| *l != "vanilla") {
        let version = instance
            .loader_version
            .as_deref()
            .ok_or("Falta la versión del loader")?;
        super::validate_version(version)?;
        let uid = match loader {
            "fabric" => "net.fabricmc.fabric-loader",
            "quilt" => "org.quiltmc.quilt-loader",
            "forge" => "net.minecraftforge",
            "neoforge" => "net.neoforged",
            _ => return Err("Loader no compatible con exportación Prism".into()),
        };
        if matches!(loader, "fabric" | "quilt") {
            components.push(json!({"uid":"net.fabricmc.intermediary","version":instance.version,"dependencyOnly":true}));
        }
        components.push(json!({"uid":uid,"version":version}));
    }
    let mut cfg = format!(
        "[General]\nConfigVersion=1.3\nInstanceType=OneSix\nname=\"{}\"\niconKey={icon_key}\nAutomaticJava=true\n",
        instance.name
    );
    if instance.min_memory.is_some() || instance.max_memory.is_some() {
        // Keep the instance's own value; the inherited end yields if the pair is invalid.
        let mut min = instance.min_memory.unwrap_or(defaults.0);
        let mut max = instance.max_memory.unwrap_or(defaults.1);
        if min > max {
            match (instance.min_memory, instance.max_memory) {
                (Some(_), None) => max = min,
                (None, Some(_)) => min = max,
                _ => {}
            }
        }
        crate::memory::arguments(Some(min), Some(max))?;
        cfg.push_str(&format!(
            "OverrideMemory=true\nMinMemAlloc={min}\nMaxMemAlloc={max}\n"
        ));
    }
    Ok((
        cfg.into_bytes(),
        serde_json::to_vec_pretty(&json!({"formatVersion":1,"components":components}))
            .map_err(|e| e.to_string())?,
    ))
}

/// Atomically writes a Prism-compatible ZIP; an existing target survives failure/Cancel.
pub fn export_zip(
    store: &InstanceStore,
    name: &str,
    target: &Path,
    cancel: &AtomicBool,
    progress: impl Fn(ImportProgress),
) -> Result<(), String> {
    copy::cancelled(cancel)?;
    if fs::symlink_metadata(target).is_ok_and(|m| is_link(&m) || !m.is_file()) {
        return Err("El destino debe ser un archivo regular".into());
    }
    let document = store.load(name).map_err(|e| e.to_string())?;
    let source = fs::canonicalize(store.directory(name).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let target = copy::resolve_destination(target)?;
    if target.starts_with(&source) {
        return Err("Guarda el ZIP fuera de la instancia".into());
    }
    if let Ok(meta) = fs::symlink_metadata(&target)
        && (is_link(&meta) || !meta.is_file())
    {
        return Err("El destino debe ser un archivo regular".into());
    }
    let reference = document.instance.icon.as_deref();
    let custom_icon = if let Some(id) = reference.and_then(crate::icons::custom_id) {
        let root = store.paths().icons();
        super::regular_dir(&root)?;
        let path = crate::storage::safe_relative(&root, &format!("{id}.png"))?;
        Some(super::read_bounded(&path, 256 * 1024)?)
    } else {
        None
    };
    let icon_key = if custom_icon.is_some() {
        "icon"
    } else {
        reference
            .filter(|id| crate::icons::valid_reference(id))
            .and_then(|id| id.strip_prefix("builtin:"))
            .unwrap_or_else(|| {
                document
                    .instance
                    .loader
                    .as_deref()
                    .and_then(|loader| {
                        crate::icons::BUILTINS
                            .iter()
                            .find(|(key, _)| key.eq_ignore_ascii_case(loader))
                            .map(|(key, _)| *key)
                    })
                    .unwrap_or("minecraft")
            })
    };
    let defaults = crate::launcher_settings::LauncherSettings::load(store.paths().root())?;
    let (cfg, pack) = prism_metadata(
        &document.instance,
        icon_key,
        (defaults.java.minimum_memory, defaults.java.maximum_memory),
    )?;
    let time = serde_json::to_vec(&store.play_time(name)?).map_err(|e| e.to_string())?;
    let mut metadata = vec![
        ("instance.cfg", cfg),
        ("mmc-pack.json", pack),
        (PLAY_TIME_FILE, time),
    ];
    if let Some(png) = custom_icon {
        metadata.push(("icon.png", png));
    }
    let mut plan = copy::Plan::default();
    copy::walk(&source, Path::new(""), 0, &mut plan, cancel)?;
    let index_budget: usize = plan
        .files
        .iter()
        .map(|e| e.relative.as_os_str().len() + 140)
        .chain(plan.directories.iter().map(|p| p.as_os_str().len() + 140))
        .sum::<usize>()
        + metadata
            .iter()
            .map(|(name, _)| name.len() + 140)
            .sum::<usize>();
    if index_budget as u64 > MAX_CENTRAL
        || plan.files.len() + plan.directories.len() + metadata.len() + 1 > MAX_ENTRIES
    {
        return Err("Demasiados archivos o rutas para exportar".into());
    }
    if plan.bytes
        + metadata
            .iter()
            .map(|(_, data)| data.len() as u64)
            .sum::<u64>()
        > MAX_BYTES
    {
        return Err("La instancia supera 512 GiB con sus metadatos".into());
    }
    let mut temporary = tempfile::NamedTempFile::new_in(target.parent().ok_or("Destino inválido")?)
        .map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(temporary.as_file_mut());
    let deflate = FileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    for (name, data) in metadata {
        zip.start_file(name, deflate).map_err(|e| e.to_string())?;
        zip.write_all(&data).map_err(|e| e.to_string())?;
    }
    zip.add_directory("minecraft/", FileOptions::default().unix_permissions(0o755))
        .map_err(|e| e.to_string())?;
    for directory in &plan.directories {
        copy::cancelled(cancel)?;
        zip.add_directory(
            format!("minecraft/{}/", zip_path(directory)?),
            FileOptions::default().unix_permissions(0o755),
        )
        .map_err(|e| e.to_string())?;
    }
    let mut state = ImportProgress {
        phase: ImportPhase::Copying,
        total_bytes: plan.bytes,
        total_files: plan.files.len(),
        ..Default::default()
    };
    progress(state.clone());
    let mut reported = Instant::now();
    let mut buffer = [0; 64 * 1024];
    for entry in &plan.files {
        copy::cancelled(cancel)?;
        let path = source.join(&entry.relative);
        copy::verify_file(&path, entry)?;
        let mut input = File::open(&path).map_err(|e| e.to_string())?;
        let relative = zip_path(&entry.relative)?;
        let already_compressed = ["jar", "zip", "png", "jpg", "ogg", "mp3", "mca"]
            .iter()
            .any(|e| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(e))
            });
        let options = if already_compressed {
            deflate.compression_method(zip::CompressionMethod::Stored)
        } else {
            deflate
        };
        zip.start_file(
            format!("minecraft/{relative}"),
            options.large_file(entry.size >= u32::MAX as u64),
        )
        .map_err(|e| e.to_string())?;
        state.file = relative;
        let mut written = 0u64;
        loop {
            copy::cancelled(cancel)?;
            let count = input.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            written += count as u64;
            if written > entry.size {
                return Err("El archivo cambió durante la exportación".into());
            }
            zip.write_all(&buffer[..count]).map_err(|e| e.to_string())?;
            state.copied_bytes += count as u64;
            if reported.elapsed().as_millis() >= 100 {
                progress(state.clone());
                reported = Instant::now();
            }
        }
        if written != entry.size {
            return Err("El archivo cambió durante la exportación".into());
        }
        copy::verify_file(&path, entry)?;
        state.copied_files += 1;
        if reported.elapsed().as_millis() >= 100 || state.copied_files == state.total_files {
            progress(state.clone());
            reported = Instant::now();
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    copy::cancelled(cancel)?;
    if store.load(name).map_err(|e| e.to_string())?.revision() != document.revision() {
        return Err("La configuración cambió durante la exportación".into());
    }
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary.persist(target).map_err(|e| e.to_string())?;
    Ok(())
}
fn zip_path(path: &Path) -> Result<String, String> {
    Ok(path.to_str().ok_or("Nombre no Unicode")?.replace('\\', "/"))
}

#[cfg(test)]
mod tests;
