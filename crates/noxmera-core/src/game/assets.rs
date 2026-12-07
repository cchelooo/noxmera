//! Content-addressed assets shared by all instances and Minecraft versions.
//! Receipts avoid re-reading unchanged objects; a changed file is hashed again.
use super::{install, models::VersionDetails, progress::Stage};
use crate::{LauncherPaths, network, storage::safe_relative};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::UNIX_EPOCH,
};

const JSON_LIMIT: usize = 16 * 1024 * 1024;
const MAX_RECEIPTS: usize = 100_000;
const MAX_OBJECT_BYTES: u64 = 64 * 1024 * 1024;
const OBJECT_CDN: &str = "https://resources.download.minecraft.net";
// Serialize preparations so simultaneous launches share transfers and receipts.
static PREPARATION: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

#[derive(Deserialize)]
struct Index {
    objects: HashMap<String, Asset>,
    #[serde(default, rename = "virtual")]
    virtual_: bool,
    #[serde(default)]
    map_to_resources: bool,
}
#[derive(Deserialize)]
struct Asset {
    hash: String,
    size: Option<u64>,
}
struct Object {
    hash: String,
    size: Option<u64>,
    path: PathBuf,
    targets: Vec<PathBuf>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: (u64, u32),
    created: Option<(u64, u32)>,
}
impl Stamp {
    fn of(metadata: &Metadata) -> Option<Self> {
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > MAX_OBJECT_BYTES
        {
            return None;
        }
        let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let created = metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        Some(Self {
            size: metadata.len(),
            modified: (modified.as_secs(), modified.subsec_nanos()),
            created: created.map(|time| (time.as_secs(), time.subsec_nanos())),
        })
    }
}
#[derive(Default, Deserialize, Serialize)]
struct Receipts {
    version: u8,
    objects: HashMap<String, Stamp>,
}

pub(super) async fn prepare(
    paths: &LauncherPaths,
    details: &VersionDetails,
    game_dir: &Path,
    progress: &Stage,
) -> Result<String, String> {
    prepare_from(paths, details, game_dir, progress, OBJECT_CDN).await
}

async fn prepare_from(
    paths: &LauncherPaths,
    details: &VersionDetails,
    game_dir: &Path,
    progress: &Stage,
    cdn: &str,
) -> Result<String, String> {
    progress.report("Preparando índice de assets…", None);
    let _guard = PREPARATION.get_or_init(Default::default).lock().await;
    let index = details
        .asset_index
        .as_ref()
        .ok_or("Esta versión antigua no publica un índice de assets compatible")?;
    crate::storage::validate_portable_name(&index.id)?;
    let index_path = safe_relative(paths.root(), &format!("assets/indexes/{}.json", index.id))?;
    install::ensure_bounded(
        &index.url,
        index_path.clone(),
        index.sha1.clone(),
        index.size,
        JSON_LIMIT as u64,
    )
    .await?;
    let manifest: Index = install::read_json(&index_path, JSON_LIMIT).await?;
    let receipt_path = safe_relative(paths.root(), "assets/verified-objects.json")?;
    let root = safe_relative(paths.root(), "assets/objects")?;
    let virtual_root = if manifest.virtual_ {
        Some(safe_relative(
            paths.root(),
            &format!("assets/virtual/{}", index.id),
        )?)
    } else {
        None
    };
    let resources = if manifest.map_to_resources {
        Some(safe_relative(game_dir, "resources")?)
    } else {
        None
    };
    let stage = progress.clone();
    // One blocking pass instead of thousands of async tasks and hash jobs.
    let cache_path = receipt_path.clone();
    let (missing, mut receipts, total, reused, mut dirty) =
        tokio::task::spawn_blocking(move || {
            let mut objects: HashMap<String, Object> = HashMap::new();
            let mut prefixes = HashMap::new();
            for (name, asset) in manifest.objects {
                if asset.size.is_some_and(|size| size > MAX_OBJECT_BYTES) {
                    return Err("El asset supera el límite de 64 MiB".to_owned());
                }
                if asset.hash.len() != 40 || !asset.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err("Hash de asset inválido".to_owned());
                }
                let hash = asset.hash.to_ascii_lowercase();
                let prefix = hash[..2].to_owned();
                let folder = if let Some(folder) = prefixes.get(&prefix) {
                    folder
                } else {
                    prefixes
                        .entry(prefix.clone())
                        .or_insert(safe_relative(&root, &prefix)?)
                };
                let object = objects.entry(hash.clone()).or_insert(Object {
                    path: folder.join(&hash),
                    hash,
                    size: asset.size,
                    targets: Vec::new(),
                });
                if object.size.zip(asset.size).is_some_and(|(a, b)| a != b) {
                    return Err("Tamaños contradictorios en el índice de assets".to_owned());
                }
                object.size = object.size.or(asset.size);
                for base in [&virtual_root, &resources].into_iter().flatten() {
                    object.targets.push(safe_relative(base, &name)?);
                }
            }
            let total = objects.len();
            let mut receipts = load_receipts(&cache_path);
            let mut dirty = receipts.version != 1;
            receipts.version = 1;
            if receipts.objects.len().saturating_add(total) > MAX_RECEIPTS {
                dirty = true;
                receipts
                    .objects
                    .retain(|hash, _| objects.contains_key(hash));
            }
            stage.assets(
                if total == 0 {
                    "Assets listos"
                } else {
                    "Comprobando assets locales…"
                },
                total,
                0,
                0,
            );
            let mut missing = Vec::new();
            let mut reused = 0;
            for object in objects.into_values() {
                let metadata = std::fs::symlink_metadata(&object.path).ok();
                if metadata
                    .as_ref()
                    .is_some_and(|m| m.file_type().is_symlink())
                {
                    return Err("El asset no puede ser un enlace simbólico".to_owned());
                }
                let stamp = metadata.as_ref().and_then(Stamp::of);
                let size_matches = metadata
                    .as_ref()
                    .is_some_and(|m| m.is_file() && object.size.is_none_or(|size| size == m.len()));
                let trusted = size_matches
                    && stamp
                        .as_ref()
                        .is_some_and(|stamp| receipts.objects.get(&object.hash) == Some(stamp));
                if trusted || (size_matches && valid(&object.path, &object.hash, object.size)) {
                    if !trusted {
                        dirty = true;
                        // Never memoize metadata obtained after an unrelated change.
                        let after = std::fs::symlink_metadata(&object.path)
                            .ok()
                            .as_ref()
                            .and_then(Stamp::of);
                        if let Some(stamp) = stamp.filter(|before| after.as_ref() == Some(before)) {
                            receipts.version = 1;
                            if receipts.objects.len() < MAX_RECEIPTS
                                || receipts.objects.contains_key(&object.hash)
                            {
                                receipts.objects.insert(object.hash.clone(), stamp);
                            }
                        } else {
                            receipts.objects.remove(&object.hash);
                        }
                    }
                    materialize(&object)?;
                    reused += 1;
                    stage.assets(
                        if reused == total {
                            "Assets listos"
                        } else {
                            "Comprobando assets locales…"
                        },
                        total,
                        reused,
                        0,
                    );
                } else {
                    dirty |= receipts.objects.remove(&object.hash).is_some();
                    missing.push(object);
                }
            }
            Ok::<_, String>((missing, receipts, total, reused, dirty))
        })
        .await
        .map_err(|_| "Verificación de assets interrumpida")??;

    let mut jobs = tokio::task::JoinSet::new();
    let mut downloaded = 0;
    if !missing.is_empty() {
        dirty = true;
        progress.assets("Descargando assets faltantes…", total, reused, 0);
    }
    for object in missing {
        let url = format!(
            "{}/{}/{}",
            cdn.trim_end_matches('/'),
            &object.hash[..2],
            object.hash
        );
        jobs.spawn(async move {
            network::download_bounded(
                network::client(),
                &url,
                &object.path,
                Some(&object.hash),
                object.size,
                MAX_OBJECT_BYTES,
            )
            .await?;
            tokio::task::spawn_blocking(move || {
                materialize(&object)?;
                Ok::<_, String>(object)
            })
            .await
            .map_err(|_| "Copia de assets interrumpida")?
        });
        if jobs.len() >= 4 {
            let object = jobs
                .join_next()
                .await
                .ok_or("Descarga de assets interrumpida")?
                .map_err(|_| "Descarga interrumpida")??;
            record(&mut receipts, &object);
            downloaded += 1;
            progress.assets(
                if reused + downloaded == total {
                    "Assets listos"
                } else {
                    "Descargando assets faltantes…"
                },
                total,
                reused,
                downloaded,
            );
        }
    }
    while let Some(result) = jobs.join_next().await {
        let object = result.map_err(|_| "Descarga interrumpida")??;
        record(&mut receipts, &object);
        downloaded += 1;
        progress.assets(
            if reused + downloaded == total {
                "Assets listos"
            } else {
                "Descargando assets faltantes…"
            },
            total,
            reused,
            downloaded,
        );
    }
    // Receipts are disposable acceleration data. An unwritable cache must not
    // prevent a launch when the actual assets are valid.
    if dirty {
        let _ = tokio::task::spawn_blocking(move || save_receipts(&receipt_path, &receipts)).await;
    }
    Ok(index.id.clone())
}

fn load_receipts(path: &Path) -> Receipts {
    File::open(path)
        .ok()
        .and_then(|file| {
            let mut bytes = Vec::new();
            file.take(JSON_LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > JSON_LIMIT {
                return None;
            }
            let value: Receipts = serde_json::from_slice(&bytes).ok()?;
            (value.version == 1 && value.objects.len() <= MAX_RECEIPTS).then_some(value)
        })
        .unwrap_or_default()
}
fn save_receipts(path: &Path, receipts: &Receipts) -> Result<(), String> {
    let bytes = serde_json::to_vec(receipts).map_err(|e| e.to_string())?;
    if bytes.len() > JSON_LIMIT {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Ruta inválida")?)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn record(receipts: &mut Receipts, object: &Object) {
    receipts.version = 1;
    if let Some(stamp) = std::fs::symlink_metadata(&object.path)
        .ok()
        .as_ref()
        .and_then(Stamp::of)
    {
        if receipts.objects.len() < MAX_RECEIPTS || receipts.objects.contains_key(&object.hash) {
            receipts.objects.insert(object.hash.clone(), stamp);
        }
    } else {
        receipts.objects.remove(&object.hash);
    }
}
fn valid(path: &Path, expected: &str, size: Option<u64>) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if !file.metadata().is_ok_and(|m| {
        m.is_file() && m.len() <= MAX_OBJECT_BYTES && size.is_none_or(|size| m.len() == size)
    }) {
        return false;
    }
    let mut hash = Sha1::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hash.update(&buffer[..count]),
            Err(_) => return false,
        }
    }
    hex::encode(hash.finalize()).eq_ignore_ascii_case(expected)
}
fn materialize(object: &Object) -> Result<(), String> {
    for target in &object.targets {
        if valid(target, &object.hash, object.size) {
            continue;
        }
        let parent = target.parent().ok_or("Ruta de asset inválida")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        std::fs::copy(&object.path, temporary.path()).map_err(|e| e.to_string())?;
        temporary.persist(target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
