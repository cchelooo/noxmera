//! "Compartir enlace": any signed-in player shares one instance at a time, for
//! two hours, without Global publishing rights. Files Modrinth publishes are only
//! referenced (a `.mrpack` index); CurseForge ones go to the "Missing CurseForge
//! files" list; only configuration and files no catalog has are uploaded, at most
//! 500 MB. Never worlds, accounts, `options.txt`, screenshots or logs. The
//! receiver builds a `.mrpack` and installs it as an independent instance.
use super::operations::Progress;
use super::*;
use crate::{
    InstanceStore,
    mod_catalog::{
        CatalogApi, CurseForgeFile, DownloadControl, DownloadPhase, DownloadProgress,
        DownloadProgressCallback, ModrinthFile,
    },
    storage::safe_relative,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const CHUNK: u64 = 4 * 1024 * 1024;
/// Transfers in flight: each round trip to the service dominates (hundreds of
/// small configuration files), so a few at once; at most ~24 MiB buffered.
const PARALLEL: usize = 6;
/// Uploaded bytes per share (the service enforces the same bound).
pub const SHARE_BYTES: u64 = 500 * 1024 * 1024;
const MAX_FILES: usize = 16384;
const CHECKER: &str = "config/missing_mods_checker.json";
const RECORD: &str = "shared-instance.json";
/// Folders whose top-level files may be catalog downloads.
const CONTENT: [&str; 3] = ["mods", "resourcepacks", "shaderpacks"];
/// Configuration folders shared recursively.
const ROOTS: [&str; 11] = [
    "config",
    "defaultconfigs",
    "kubejs",
    "scripts",
    "datapacks",
    "global_packs",
    "openloader",
    "paxi",
    "resources",
    "patchouli_books",
    "fancymenu_data",
];

/// A pasted or opened share link: its token and, for https links, the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareLink {
    pub token: String,
    host: Option<String>,
}
impl ShareLink {
    /// Accepts `https://<service>/s/<token>`, `noxmera://share/<token>` or the token.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_end_matches('/');
        let token = |value: &str| {
            let value = value.to_ascii_lowercase();
            validate_hex(&value, 32).ok().map(|()| value)
        };
        if let Some(rest) = text.strip_prefix("noxmera://share/") {
            return token(rest).map(|token| Self { token, host: None });
        }
        // Plain http only for a loopback service in debug builds (test fixture).
        let loopback = |url: &reqwest::Url| {
            cfg!(debug_assertions)
                && url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        };
        if let Ok(url) = reqwest::Url::parse(text)
            && (url.scheme() == "https" || loopback(&url))
            && url.query().is_none()
            && let Some(host) = url.host_str()
            && let Some(rest) = url.path().strip_prefix("/s/")
        {
            return token(rest.trim_end_matches('/')).map(|token| Self {
                token,
                host: Some(host.to_ascii_lowercase()),
            });
        }
        token(text).map(|token| Self { token, host: None })
    }
    /// The token is always redeemed against the configured service.
    fn check(&self, client: &Client) -> Result<(), String> {
        let service = reqwest::Url::parse(client.endpoint())
            .ok()
            .and_then(|url| url.host_str().map(str::to_ascii_lowercase));
        match &self.host {
            Some(host) if Some(host) != service.as_ref() => {
                Err("This link belongs to another Noxmera service".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedMod {
    path: String,
    size: u64,
    sha1: String,
    sha512: String,
    url: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedChunk {
    sha256: String,
    size: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedFile {
    path: String,
    size: u64,
    sha256: String,
    chunks: Vec<SharedChunk>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShareManifest {
    schema: u32,
    name: String,
    minecraft: String,
    loader: Option<String>,
    loader_version: Option<String>,
    mods: Vec<SharedMod>,
    files: Vec<SharedFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<SharedIcon>,
}
/// The instance icon: a built-in is only named; a custom PNG (at most 256 KiB)
/// is uploaded as one chunk whose SHA-256 is already its `custom:` id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedIcon {
    reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
}
const ICON_BYTES: u64 = 256 * 1024;

/// The player's current share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareStatus {
    pub token: String,
    pub name: String,
    /// Unix seconds when the link stops opening.
    pub expires: u64,
    /// False while an upload is unfinished (stop it to share again).
    pub ready: bool,
    pub link: String,
}
/// What a link would install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharePreview {
    pub name: String,
    pub owner: String,
    pub minecraft: String,
    pub loader: Option<String>,
    pub mods: usize,
    pub files: usize,
    pub expires: u64,
}

fn private(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    lower.starts_with('.')
        || lower.starts_with("noxmera-")
        || [
            "accounts.json",
            "credentials.json",
            "tokens.json",
            "session.lock",
        ]
        .contains(&lower.as_str())
}
/// Paths a share may carry, on both ends.
fn allowed(path: &str, catalog: bool) -> bool {
    if path == "servers.dat" {
        return !catalog;
    }
    let parts: Vec<_> = path.split('/').collect();
    let root_ok = if catalog {
        parts.len() == 2 && CONTENT.contains(&parts[0])
    } else {
        parts.len() >= 2
            && parts.len() <= 17
            && (CONTENT.contains(&parts[0]) && parts.len() == 2 || ROOTS.contains(&parts[0]))
    };
    root_ok
        && path.len() <= 512
        && parts
            .iter()
            .all(|part| crate::storage::validate_portable_name(part).is_ok() && !private(part))
}

/// A local file and its hashes.
struct Candidate {
    path: String,
    absolute: PathBuf,
    size: u64,
    sha1: String,
    sha256: String,
    chunks: Vec<SharedChunk>,
}
fn hash(
    path: &Path,
    control: &DownloadControl,
) -> Result<(u64, String, String, Vec<SharedChunk>), String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let (mut sha1, mut whole) = (Sha1::new(), Sha256::new());
    let mut chunks = vec![];
    let mut size = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    let (mut part, mut part_size) = (Sha256::new(), 0u64);
    loop {
        control.check()?;
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        let mut data = &buffer[..n];
        sha1.update(data);
        whole.update(data);
        size += n as u64;
        while !data.is_empty() {
            let take = ((CHUNK - part_size) as usize).min(data.len());
            part.update(&data[..take]);
            part_size += take as u64;
            data = &data[take..];
            if part_size == CHUNK {
                chunks.push(SharedChunk {
                    sha256: hex::encode(std::mem::take(&mut part).finalize()),
                    size: part_size,
                });
                part_size = 0;
            }
        }
    }
    if part_size > 0 {
        chunks.push(SharedChunk {
            sha256: hex::encode(part.finalize()),
            size: part_size,
        });
    }
    Ok((
        size,
        hex::encode(sha1.finalize()),
        hex::encode(whole.finalize()),
        chunks,
    ))
}
fn scan(root: &Path, control: &DownloadControl) -> Result<Vec<Candidate>, String> {
    let mut found: Vec<(String, PathBuf)> = vec![];
    for folder in CONTENT {
        let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            let kind = if folder == "mods" {
                lower.ends_with(".jar") || lower.ends_with(".jar.disabled")
            } else {
                lower.ends_with(".zip")
            };
            let path = format!("{folder}/{name}");
            if kind && entry.file_type().is_ok_and(|t| t.is_file()) && allowed(&path, false) {
                found.push((path, entry.path()));
            }
        }
    }
    fn walk(
        root: &Path,
        relative: String,
        depth: usize,
        found: &mut Vec<(String, PathBuf)>,
    ) -> Result<(), String> {
        let Ok(entries) = std::fs::read_dir(root.join(&relative)) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = format!("{relative}/{name}");
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth < 16 && !private(&name) {
                walk(root, path, depth + 1, found)?;
            } else if kind.is_file() && allowed(&path, false) {
                found.push((path, entry.path()));
                if found.len() > MAX_FILES {
                    return Err("This instance has too many configuration files to share".into());
                }
            }
        }
        Ok(())
    }
    for folder in ROOTS {
        walk(root, folder.into(), 1, &mut found)?;
    }
    if root.join("servers.dat").is_file() {
        found.push(("servers.dat".into(), root.join("servers.dat")));
    }
    found.sort();
    found
        .into_iter()
        .map(|(path, absolute)| {
            let (size, sha1, sha256, chunks) = hash(&absolute, control)?;
            Ok(Candidate {
                path,
                absolute,
                size,
                sha1,
                sha256,
                chunks,
            })
        })
        .collect()
}

/// Catalog matches by lowercase SHA-1.
#[derive(Default)]
struct Identified {
    modrinth: HashMap<String, ModrinthFile>,
    curseforge: HashMap<String, CurseForgeFile>,
}
enum Source {
    Disk(PathBuf),
    Memory(Vec<u8>),
}
struct Plan {
    manifest: ShareManifest,
    uploads: Vec<(SharedFile, Source)>,
    /// The custom icon PNG named by `manifest.icon`.
    icon: Option<Vec<u8>>,
}
fn memory(path: &str, bytes: Vec<u8>) -> (SharedFile, Source) {
    let chunks = bytes
        .chunks(CHUNK as usize)
        .map(|part| SharedChunk {
            sha256: hex::encode(Sha256::digest(part)),
            size: part.len() as u64,
        })
        .collect();
    (
        SharedFile {
            path: path.into(),
            size: bytes.len() as u64,
            sha256: hex::encode(Sha256::digest(&bytes)),
            chunks,
        },
        Source::Memory(bytes),
    )
}
fn plan(
    instance: &crate::Instance,
    candidates: Vec<Candidate>,
    identified: &Identified,
) -> Result<Plan, String> {
    let mut mods = vec![];
    let mut uploads = vec![];
    let mut checker: Vec<serde_json::Value> = vec![];
    for candidate in candidates {
        let catalog = candidate.path.split('/').count() == 2
            && CONTENT
                .iter()
                .any(|folder| candidate.path.starts_with(&format!("{folder}/")));
        if catalog && let Some(file) = identified.modrinth.get(&candidate.sha1) {
            mods.push(SharedMod {
                path: candidate.path,
                size: candidate.size,
                sha1: candidate.sha1,
                sha512: file.sha512.clone(),
                url: file.url.clone(),
            });
            continue;
        }
        if candidate.path.starts_with("mods/")
            && candidate.path.to_ascii_lowercase().ends_with(".jar")
            && let Some(file) = identified.curseforge.get(&candidate.sha1)
        {
            let name = &candidate.path["mods/".len()..];
            checker.push(serde_json::json!({
                "displayName": file.file_name, "pattern": name, "url": file.page, "destination": "mods",
            }));
            continue;
        }
        if candidate.path == CHECKER {
            // The pack's own list (Better MC…) is merged with the new entries.
            if let Ok(bytes) = std::fs::read(&candidate.absolute)
                && let Ok(serde_json::Value::Array(entries)) = serde_json::from_slice(&bytes)
            {
                checker.splice(0..0, entries);
            }
            continue;
        }
        uploads.push((
            SharedFile {
                path: candidate.path,
                size: candidate.size,
                sha256: candidate.sha256,
                chunks: candidate.chunks,
            },
            Source::Disk(candidate.absolute),
        ));
    }
    if !checker.is_empty() {
        let mut seen = std::collections::HashSet::new();
        checker.retain(|entry| {
            entry["pattern"]
                .as_str()
                .is_some_and(|pattern| seen.insert(pattern.to_owned()))
        });
        let bytes = serde_json::to_vec_pretty(&checker).map_err(|e| e.to_string())?;
        uploads.push(memory(CHECKER, bytes));
    }
    let bytes: u64 = uploads.iter().map(|(file, _)| file.size).sum();
    if bytes > SHARE_BYTES {
        return Err(format!(
            "This instance has {} MB of files that are not on Modrinth or CurseForge; the limit is 500 MB",
            bytes.div_ceil(1024 * 1024)
        ));
    }
    let loader = instance
        .loader
        .clone()
        .filter(|loader| !loader.eq_ignore_ascii_case("vanilla"));
    let manifest = ShareManifest {
        schema: 1,
        name: instance.name.clone(),
        minecraft: instance.version.clone(),
        loader_version: loader.as_ref().and(instance.loader_version.clone()),
        loader,
        mods,
        files: uploads.iter().map(|(file, _)| file.clone()).collect(),
        icon: None,
    };
    Ok(Plan {
        manifest,
        uploads,
        icon: None,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mine {
    token: String,
    name: String,
    expires: u64,
    ready: bool,
}
#[derive(Serialize, Deserialize)]
struct Record {
    token: String,
    instance: String,
}
fn record_path(store: &InstanceStore) -> PathBuf {
    store.paths().root().join(RECORD)
}
fn status(client: &Client, mine: Mine) -> Result<ShareStatus, String> {
    validate_hex(&mine.token, 32)?;
    Ok(ShareStatus {
        link: format!("{}s/{}", client.endpoint(), mine.token),
        token: mine.token,
        name: mine.name,
        expires: mine.expires,
        ready: mine.ready,
    })
}

/// The local instance behind the player's share, as recorded when it was made.
pub fn shared_instance(store: &InstanceStore) -> Option<String> {
    let bytes = std::fs::read(record_path(store)).ok()?;
    serde_json::from_slice::<Record>(&bytes)
        .ok()
        .map(|record| record.instance)
}
/// Keeps the local record pointing at a shared instance that was renamed.
pub fn rename_shared_instance(store: &InstanceStore, old: &str, new: &str) {
    if shared_instance(store).as_deref() != Some(old) {
        return;
    }
    if let Ok(bytes) = std::fs::read(record_path(store))
        && let Ok(mut record) = serde_json::from_slice::<Record>(&bytes)
        && let Ok(bytes) = {
            record.instance = new.into();
            serde_json::to_vec(&record)
        }
    {
        let _ = std::fs::write(record_path(store), bytes);
    }
}
/// The player's active share, if any.
pub async fn my_share(store: InstanceStore) -> Result<Option<ShareStatus>, String> {
    let client = Client::connect(&store).await?;
    let mine: Option<Mine> = client.share_api(Method::GET, "shares/mine", None).await?;
    match mine {
        Some(mine) => status(&client, mine).map(Some),
        None => {
            let _ = std::fs::remove_file(record_path(&store));
            Ok(None)
        }
    }
}
/// Stops sharing: the service deletes the share and its files right away.
pub async fn stop_sharing(store: InstanceStore) -> Result<(), String> {
    let client = Client::connect(&store).await?;
    let _: serde_json::Value = client
        .share_api(Method::DELETE, "shares/mine", None)
        .await?;
    let _ = std::fs::remove_file(record_path(&store));
    Ok(())
}

/// Shares `name`: identifies catalog files, uploads the rest and returns the link.
pub async fn share_instance(
    store: InstanceStore,
    name: String,
    control: DownloadControl,
    progress: Progress,
) -> Result<ShareStatus, String> {
    let client = Client::connect(&store).await?;
    progress("Reading the instance…".into());
    let read = store.clone();
    let scan_name = name.clone();
    let cancel = control.clone();
    let (instance, root, candidates) = tokio::task::spawn_blocking(move || {
        let document = read.load(&scan_name).map_err(|e| e.to_string())?;
        let root = read.directory(&scan_name).map_err(|e| e.to_string())?;
        let candidates = scan(&root, &cancel)?;
        Ok::<_, String>((document.instance, root, candidates))
    })
    .await
    .map_err(|_| "Could not read the instance")??;
    progress("Finding mods on Modrinth and CurseForge…".into());
    let catalog = CatalogApi::new(store.paths());
    let content: Vec<String> = candidates
        .iter()
        .filter(|c| c.path.split('/').count() == 2 && !c.path.starts_with("config/"))
        .map(|c| c.sha1.clone())
        .collect();
    let mut identified = Identified {
        modrinth: catalog.modrinth_files(&content).await?,
        ..Default::default()
    };
    let unknown: Vec<(PathBuf, String, u64)> = candidates
        .iter()
        .filter(|c| {
            c.path.starts_with("mods/")
                && c.path.to_ascii_lowercase().ends_with(".jar")
                && !identified.modrinth.contains_key(&c.sha1)
        })
        .map(|c| (c.absolute.clone(), c.sha1.clone(), c.size))
        .collect();
    if !unknown.is_empty() {
        let cancel = control.clone();
        let fingerprints = tokio::task::spawn_blocking(move || {
            let flag = std::sync::atomic::AtomicBool::new(false);
            unknown
                .into_iter()
                .map(|(path, sha1, size)| {
                    cancel.check()?;
                    crate::mods::fingerprints::curseforge_fingerprint(&path, &flag)
                        .map(|fingerprint| (fingerprint, sha1, size))
                })
                .collect::<Result<Vec<_>, String>>()
        })
        .await
        .map_err(|_| "Could not identify the mods")??;
        identified.curseforge = catalog.curseforge_files(&fingerprints).await?;
    }
    control.check()?;
    let mut plan = plan(&instance, candidates, &identified)?;
    (plan.manifest.icon, plan.icon) = shared_icon(&store, instance.icon.as_deref());
    drop(root);
    share_planned(&store, &client, &name, plan, &control, &progress).await
}

/// The icon to share, if it is still valid: a missing or edited custom PNG is
/// simply left out, the instance shares without it.
fn shared_icon(
    store: &InstanceStore,
    reference: Option<&str>,
) -> (Option<SharedIcon>, Option<Vec<u8>>) {
    let Some(reference) = reference.filter(|id| crate::icons::valid_reference(id)) else {
        return (None, None);
    };
    let Some(id) = crate::icons::custom_id(reference) else {
        let icon = SharedIcon {
            reference: reference.into(),
            size: None,
        };
        return (Some(icon), None);
    };
    let png = crate::icons::IconStore::new(store.clone())
        .image_path(reference)
        .and_then(|path| crate::instance_files::read(&path, ICON_BYTES))
        .ok()
        .flatten()
        .filter(|bytes| !bytes.is_empty() && hex::encode(Sha256::digest(bytes)) == id);
    match png {
        Some(png) => (
            Some(SharedIcon {
                reference: reference.into(),
                size: Some(png.len() as u64),
            }),
            Some(png),
        ),
        None => {
            log::warn!("Share: the instance icon is missing or changed; sharing without it");
            (None, None)
        }
    }
}

async fn share_planned(
    store: &InstanceStore,
    client: &Client,
    name: &str,
    plan: Plan,
    control: &DownloadControl,
    progress: &Progress,
) -> Result<ShareStatus, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Created {
        token: String,
        expires: u64,
        ready: bool,
    }
    let created: Created = client
        .share_api(
            Method::POST,
            "shares",
            Some(serde_json::to_value(&plan.manifest).map_err(|e| e.to_string())?),
        )
        .await?;
    validate_hex(&created.token, 32)?;
    let record = serde_json::to_vec(&Record {
        token: created.token.clone(),
        instance: name.into(),
    })
    .map_err(|e| e.to_string())?;
    let _ = std::fs::write(record_path(store), record);
    use futures::{StreamExt, TryStreamExt};
    let mut total: u64 = plan.uploads.iter().map(|(file, _)| file.size).sum();
    // Identical chunks (repeated files) are uploaded once.
    // Owned jobs: the transfers run as independent futures.
    enum Data {
        Disk(PathBuf),
        Memory(std::sync::Arc<Vec<u8>>),
    }
    let mut seen = std::collections::HashSet::new();
    let mut jobs = vec![];
    for (file, source) in &plan.uploads {
        let data = std::sync::Arc::new(match source {
            Source::Disk(path) => Data::Disk(path.clone()),
            Source::Memory(bytes) => Data::Memory(std::sync::Arc::new(bytes.clone())),
        });
        let mut offset = 0u64;
        for chunk in &file.chunks {
            if seen.insert(chunk.sha256.clone()) {
                jobs.push((file.path.clone(), data.clone(), offset, chunk.clone()));
            }
            offset += chunk.size;
        }
    }
    if let Some(png) = &plan.icon {
        let chunk = SharedChunk {
            sha256: hex::encode(Sha256::digest(png)),
            size: png.len() as u64,
        };
        if seen.insert(chunk.sha256.clone()) {
            total += chunk.size;
            let data = Data::Memory(std::sync::Arc::new(png.clone()));
            jobs.push(("icon".into(), std::sync::Arc::new(data), 0, chunk));
        }
    }
    let done = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let token = created.token.clone();
    futures::stream::iter(jobs)
        .map(|(path, data, offset, chunk)| {
            let (done, token, client) = (done.clone(), token.clone(), client.clone());
            let (control, progress) = (control.clone(), progress.clone());
            async move {
                control.check()?;
                let bytes = match &*data {
                    Data::Disk(path) => {
                        let mut reader = std::fs::File::open(path).map_err(|e| e.to_string())?;
                        std::io::Seek::seek(&mut reader, std::io::SeekFrom::Start(offset))
                            .map_err(|e| e.to_string())?;
                        let mut bytes = vec![0u8; chunk.size as usize];
                        reader.read_exact(&mut bytes).map_err(|e| e.to_string())?;
                        bytes
                    }
                    Data::Memory(bytes) => {
                        bytes[offset as usize..(offset + chunk.size) as usize].to_vec()
                    }
                };
                if hex::encode(Sha256::digest(&bytes)) != chunk.sha256 {
                    return Err(format!("{path} changed while sharing; try again"));
                }
                client.put_share_chunk(&token, &chunk.sha256, bytes).await?;
                let sent =
                    done.fetch_add(chunk.size, std::sync::atomic::Ordering::Relaxed) + chunk.size;
                progress(ProgressUpdate {
                    message: format!("Uploading {path}"),
                    bytes: Some((sent, total)),
                });
                Ok::<_, String>(())
            }
        })
        .buffer_unordered(PARALLEL)
        .try_collect::<Vec<()>>()
        .await?;
    if !created.ready {
        let _: serde_json::Value = client
            .share_api(
                Method::POST,
                &format!("shares/{}/complete", created.token),
                Some(serde_json::json!({})),
            )
            .await?;
    }
    status(
        client,
        Mine {
            token: created.token,
            name: plan.manifest.name,
            expires: created.expires,
            ready: true,
        },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    name: String,
    owner: String,
    expires: u64,
    manifest: ShareManifest,
}
async fn read(client: &Client, link: &ShareLink) -> Result<Shared, String> {
    link.check(client)?;
    let shared: Shared = client
        .share_api(Method::GET, &format!("shares/{}", link.token), None)
        .await?;
    validate(&shared.manifest)?;
    Ok(shared)
}
/// The receiving end trusts nothing in the manifest it did not check.
fn validate(manifest: &ShareManifest) -> Result<(), String> {
    crate::storage::validate_portable_name(&manifest.name)?;
    if manifest.schema != 1
        || manifest.mods.len() > 2048
        || manifest.files.len() > MAX_FILES
        || manifest
            .loader
            .as_deref()
            .is_some_and(|loader| !["fabric", "quilt", "forge", "neoforge"].contains(&loader))
    {
        return Err("Invalid shared instance".into());
    }
    let mut total = 0u64;
    for file in &manifest.mods {
        let url = reqwest::Url::parse(&file.url).map_err(|_| "Invalid shared download")?;
        if !allowed(&file.path, true)
            || url.scheme() != "https"
            || url.host_str() != Some("cdn.modrinth.com")
            || validate_hex(&file.sha1, 40).is_err()
            || validate_hex(&file.sha512, 128).is_err()
        {
            return Err(format!("Invalid shared file: {}", file.path));
        }
    }
    for file in &manifest.files {
        let sum: u64 = file.chunks.iter().map(|chunk| chunk.size).sum();
        if !allowed(&file.path, false)
            || validate_hex(&file.sha256, 64).is_err()
            || sum != file.size
            || file.chunks.iter().any(|chunk| {
                chunk.size == 0 || chunk.size > CHUNK || validate_hex(&chunk.sha256, 64).is_err()
            })
        {
            return Err(format!("Invalid shared file: {}", file.path));
        }
        total += file.size;
    }
    if total > SHARE_BYTES {
        return Err("Invalid shared instance".into());
    }
    if let Some(icon) = &manifest.icon {
        let custom = crate::icons::custom_id(&icon.reference).is_some();
        if !crate::icons::valid_reference(&icon.reference)
            || custom
                != icon
                    .size
                    .is_some_and(|size| (1..=ICON_BYTES).contains(&size))
            || !custom && icon.size.is_some()
        {
            return Err("Invalid shared icon".into());
        }
    }
    Ok(())
}

/// What a link would install, without downloading anything.
pub async fn preview_share(store: InstanceStore, link: ShareLink) -> Result<SharePreview, String> {
    let client = Client::connect(&store).await?;
    let shared = read(&client, &link).await?;
    Ok(SharePreview {
        name: shared.name,
        owner: shared.owner,
        minecraft: shared.manifest.minecraft,
        loader: shared.manifest.loader,
        mods: shared.manifest.mods.len(),
        files: shared.manifest.files.len(),
        expires: shared.expires,
    })
}

/// Downloads the shared files into a `.mrpack` and installs it.
pub async fn install_share(
    store: InstanceStore,
    link: ShareLink,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<crate::Instance, String> {
    let client = Client::connect(&store).await?;
    let shared = read(&client, &link).await?;
    let manifest = shared.manifest;
    let temporary = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = temporary.path().join("shared.mrpack");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).map_err(|e| e.to_string())?);
    let options = zip::write::SimpleFileOptions::default().large_file(true);
    fn loader_key(loader: &str) -> &str {
        match loader {
            "fabric" => "fabric-loader",
            "quilt" => "quilt-loader",
            other => other,
        }
    }
    let mut dependencies = serde_json::Map::new();
    dependencies.insert("minecraft".into(), manifest.minecraft.clone().into());
    if let (Some(loader), Some(version)) = (&manifest.loader, &manifest.loader_version) {
        dependencies.insert(loader_key(loader).into(), version.clone().into());
    }
    let index = serde_json::json!({
        "formatVersion": 1, "game": "minecraft", "versionId": "shared", "name": manifest.name,
        "files": manifest.mods.iter().map(|file| serde_json::json!({
            "path": file.path, "fileSize": file.size,
            "hashes": {"sha1": file.sha1, "sha512": file.sha512}, "downloads": [file.url],
        })).collect::<Vec<_>>(),
        "dependencies": dependencies,
    });
    zip.start_file("modrinth.index.json", options)
        .map_err(|e| e.to_string())?;
    zip.write_all(&serde_json::to_vec(&index).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let total: u64 = manifest.files.iter().map(|file| file.size).sum();
    let mut value = DownloadProgress {
        phase: DownloadPhase::Downloading,
        file: String::new(),
        file_index: 0,
        file_count: manifest.files.len(),
        downloaded_bytes: 0,
        reused_bytes: 0,
        total_bytes: total,
    };
    use futures::StreamExt;
    // Downloads run a few at once but arrive in order: the archive is sequential.
    let wanted: Vec<SharedChunk> = manifest
        .files
        .iter()
        .flat_map(|file| file.chunks.iter().cloned())
        .collect();
    let mut arriving = futures::stream::iter(wanted)
        .map(|chunk| {
            let (client, token) = (client.clone(), link.token.clone());
            async move {
                client
                    .share_chunk(&token, &chunk.sha256, chunk.size as usize)
                    .await
            }
        })
        .buffered(PARALLEL);
    for (index, file) in manifest.files.iter().enumerate() {
        // Both checks: paths come from someone else's machine.
        safe_relative(temporary.path(), &file.path)?;
        zip.start_file(format!("overrides/{}", file.path), options)
            .map_err(|e| e.to_string())?;
        let mut whole = Sha256::new();
        value.file = file.path.clone();
        value.file_index = index + 1;
        for chunk in &file.chunks {
            control.check()?;
            let bytes = arriving
                .next()
                .await
                .ok_or("The shared download ended early")??;
            whole.update(&bytes);
            zip.write_all(&bytes).map_err(|e| e.to_string())?;
            value.downloaded_bytes += chunk.size;
            progress(value.clone());
        }
        if hex::encode(whole.finalize()) != file.sha256 {
            return Err(format!(
                "A shared file does not match its hash: {}",
                file.path
            ));
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    enum Icon {
        Named(String),
        Custom(Vec<u8>),
    }
    // The icon is a nicety: if it cannot be read, the copy installs without it.
    let icon = match &manifest.icon {
        Some(icon) => match (crate::icons::custom_id(&icon.reference), icon.size) {
            (Some(id), Some(size)) => client
                .share_chunk(&link.token, id, size as usize)
                .await
                .map(Icon::Custom)
                .inspect_err(|error| log::warn!("Share: could not download the icon: {error}"))
                .ok(),
            _ => Some(Icon::Named(icon.reference.clone())),
        },
        None => None,
    };
    let mut installed = crate::mod_catalog::modpack::install_shared(
        store.clone(),
        manifest.name.clone(),
        path,
        control,
        progress,
    )
    .await?;
    drop(temporary);
    if let Some(icon) = icon {
        let name = installed.name.clone();
        let applied = tokio::task::spawn_blocking(move || {
            let reference = match icon {
                Icon::Named(reference) => reference,
                Icon::Custom(png) => {
                    crate::icons::IconStore::new(store.clone())
                        .import_png(&name, &png)?
                        .id
                }
            };
            store
                .set_icon(&name, Some(&reference))
                .map(|()| reference)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|_| "Could not save the icon".to_owned())
        .and_then(|result| result);
        match applied {
            Ok(reference) => installed.icon = Some(reference),
            Err(error) => log::warn!("Share: could not apply the icon: {error}"),
        }
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn links_name_only_a_token_and_keep_the_https_host_for_checking() {
        for text in [
            format!("noxmera://share/{TOKEN}"),
            format!("noxmera://share/{TOKEN}/"),
            format!("  {}  ", TOKEN.to_uppercase()),
        ] {
            assert_eq!(ShareLink::parse(&text).unwrap().token, TOKEN, "{text}");
        }
        assert_eq!(
            ShareLink::parse(&format!("https://Global.Example.test/s/{TOKEN}"))
                .unwrap()
                .host
                .as_deref(),
            Some("global.example.test")
        );
        for bad in [
            format!("http://global.example.test/s/{TOKEN}"),
            format!("https://global.example.test/i/{TOKEN}"),
            format!("https://global.example.test/s/{TOKEN}?x=1"),
            format!("noxmera://invite/{TOKEN}"),
            "noxmera://share/../../etc".into(),
        ] {
            assert_eq!(ShareLink::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn plan_references_catalog_files_lists_curseforge_ones_and_uploads_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, bytes: &[u8]| {
            let target = root.path().join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, bytes).unwrap();
        };
        write("mods/sodium.jar", b"modrinth jar");
        write("mods/jei.jar", b"curseforge jar");
        write("mods/custom.jar", b"private jar");
        write("resourcepacks/pack.zip", b"zip");
        write("config/sodium.json", b"{}");
        write("config/missing_mods_checker.json", br#"[{"displayName":"Old","pattern":"old.jar","url":"https://www.curseforge.com/minecraft/mc-mods/old/download/1","destination":"mods"}]"#);
        write("config/.hidden", b"x");
        write("servers.dat", b"nbt");
        write("options.txt", b"personal");
        write("saves/world/level.dat", b"world");
        write("screenshots/a.png", b"png");
        write("logs/latest.log", b"log");
        let control = DownloadControl::default();
        let candidates = scan(root.path(), &control).unwrap();
        let paths: Vec<_> = candidates.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "config/missing_mods_checker.json",
                "config/sodium.json",
                "mods/custom.jar",
                "mods/jei.jar",
                "mods/sodium.jar",
                "resourcepacks/pack.zip",
                "servers.dat",
            ]
        );
        let sha1 = |path: &str| {
            candidates
                .iter()
                .find(|c| c.path == path)
                .unwrap()
                .sha1
                .clone()
        };
        let mut identified = Identified::default();
        identified.modrinth.insert(
            sha1("mods/sodium.jar"),
            ModrinthFile {
                url: "https://cdn.modrinth.com/data/x/sodium.jar".into(),
                sha512: "e".repeat(128),
            },
        );
        identified.curseforge.insert(
            sha1("mods/jei.jar"),
            CurseForgeFile {
                file_id: 42,
                file_name: "jei-1.0.jar".into(),
                page: "https://www.curseforge.com/minecraft/mc-mods/jei/download/42".into(),
            },
        );
        let mut instance = crate::Instance::new("Pack".into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        instance.loader_version = Some("0.16.10".into());
        let plan = plan(&instance, candidates, &identified).unwrap();
        assert_eq!(plan.manifest.mods.len(), 1);
        assert_eq!(plan.manifest.mods[0].path, "mods/sodium.jar");
        let uploaded: Vec<_> = plan
            .manifest
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect();
        assert_eq!(
            uploaded,
            [
                "config/sodium.json",
                "mods/custom.jar",
                "resourcepacks/pack.zip",
                "servers.dat",
                "config/missing_mods_checker.json",
            ]
        );
        let Source::Memory(checker) = &plan.uploads.last().unwrap().1 else {
            panic!()
        };
        let entries: Vec<serde_json::Value> = serde_json::from_slice(checker).unwrap();
        let patterns: Vec<_> = entries
            .iter()
            .map(|e| e["pattern"].as_str().unwrap())
            .collect();
        assert_eq!(patterns, ["old.jar", "jei.jar"]);
        validate(&plan.manifest).unwrap();
    }

    #[test]
    fn a_share_over_500_mb_of_uploads_is_refused_before_anything_is_sent() {
        let instance = crate::Instance::new("Pack".into(), "1.21.1".into());
        let candidates = vec![Candidate {
            path: "mods/huge.jar".into(),
            absolute: PathBuf::from("huge.jar"),
            size: SHARE_BYTES + 1,
            sha1: "a".repeat(40),
            sha256: "b".repeat(64),
            chunks: vec![],
        }];
        let error = plan(&instance, candidates, &Identified::default())
            .err()
            .unwrap();
        assert!(error.contains("500 MB"), "{error}");
    }

    #[test]
    fn a_received_icon_is_a_known_name_or_a_small_custom_png() {
        let manifest = |reference: &str, size: Option<u64>| ShareManifest {
            schema: 1,
            name: "Pack".into(),
            minecraft: "1.21.1".into(),
            loader: None,
            loader_version: None,
            mods: vec![],
            files: vec![],
            icon: Some(SharedIcon {
                reference: reference.into(),
                size,
            }),
        };
        let custom = format!("custom:{}", "a".repeat(64));
        assert!(validate(&manifest("builtin:fabric", None)).is_ok());
        assert!(validate(&manifest(&custom, Some(1024))).is_ok());
        for (reference, size) in [
            ("builtin:fabric", Some(10)),
            ("builtin:unknown", None),
            (custom.as_str(), None),
            (custom.as_str(), Some(0)),
            (custom.as_str(), Some(ICON_BYTES + 1)),
            ("../icon.png", None),
        ] {
            assert!(validate(&manifest(reference, size)).is_err(), "{reference}");
        }
    }

    // Production client and operations against the Worker module (R2 fixture).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "Requires isolated Node Worker fixture"]
    async fn worker_share_installs_a_copy_once_per_player_until_stopped() {
        let (_server, fixture) = crate::global::tests::server_storage(true);
        let (_owner_root, owner, client) = crate::global::tests::store(&fixture, 0).await;
        let (_friend_root, friend, _) = crate::global::tests::store(&fixture, 1).await;
        owner
            .create(&crate::Instance::new("Pack".into(), "1.21.1".into()))
            .unwrap();
        let root = owner.directory("Pack").unwrap();
        for (path, bytes) in [
            ("config/sodium.json", &b"{\"quality\":\"high\"}"[..]),
            ("mods/custom.jar", b"private jar"),
            ("servers.dat", b"nbt"),
            ("options.txt", b"personal"),
        ] {
            let target = root.join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, bytes).unwrap();
        }
        // A custom icon travels with the share.
        let mut png = vec![];
        image::RgbaImage::from_pixel(128, 128, image::Rgba([200, 40, 40, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let icon = crate::icons::IconStore::new(owner.clone())
            .import_png("Pack", &png)
            .unwrap()
            .id;
        owner.set_icon("Pack", Some(&icon)).unwrap();
        let control = DownloadControl::default();
        let progress: Progress = std::sync::Arc::new(|_| {});
        let share = |store: InstanceStore| {
            let (control, progress, client) = (control.clone(), progress.clone(), client.clone());
            async move {
                let instance = store.load("Pack").unwrap().instance;
                let candidates = scan(&store.directory("Pack").unwrap(), &control).unwrap();
                let mut plan = plan(&instance, candidates, &Identified::default()).unwrap();
                (plan.manifest.icon, plan.icon) = shared_icon(&store, instance.icon.as_deref());
                share_planned(&store, &client, "Pack", plan, &control, &progress).await
            }
        };
        let shared = share(owner.clone()).await.unwrap();
        assert!(shared.ready && shared.link.contains("/s/"), "{shared:?}");
        assert_eq!(shared_instance(&owner).as_deref(), Some("Pack"));
        assert_eq!(
            my_share(owner.clone()).await.unwrap().map(|s| s.token),
            Some(shared.token.clone())
        );
        let again = share(owner.clone()).await.unwrap_err();
        assert!(again.contains("already sharing"), "{again}");

        let link = ShareLink::parse(&shared.link).unwrap();
        let preview = preview_share(friend.clone(), link.clone()).await.unwrap();
        assert_eq!(
            (preview.name.as_str(), preview.owner.as_str()),
            ("Pack", "Owner")
        );
        assert_eq!((preview.mods, preview.files), (0, 3));
        let installed = install_share(
            friend.clone(),
            link.clone(),
            DownloadControl::default(),
            std::sync::Arc::new(|_| {}),
        )
        .await
        .unwrap();
        let copy = friend.directory(&installed.name).unwrap();
        assert_eq!(
            std::fs::read(copy.join("config/sodium.json")).unwrap(),
            b"{\"quality\":\"high\"}"
        );
        assert_eq!(
            std::fs::read(copy.join("mods/custom.jar")).unwrap(),
            b"private jar"
        );
        assert_eq!(std::fs::read(copy.join("servers.dat")).unwrap(), b"nbt");
        assert!(
            !std::fs::read_to_string(copy.join("options.txt"))
                .unwrap_or_default()
                .contains("personal"),
            "The author's options never travel"
        );
        assert!(
            installed.modpack_id.is_none(),
            "A share is not a Modrinth pack"
        );
        assert_eq!(installed.icon.as_deref(), Some(icon.as_str()));
        assert_eq!(
            friend.load(&installed.name).unwrap().instance.icon,
            Some(icon.clone())
        );
        let image = crate::icons::IconStore::new(friend.clone())
            .image_path(&icon)
            .unwrap();
        assert_eq!(
            std::fs::read(image).unwrap(),
            png,
            "The receiver has the same PNG"
        );

        stop_sharing(owner.clone()).await.unwrap();
        assert_eq!(my_share(owner.clone()).await.unwrap(), None);
        assert_eq!(shared_instance(&owner), None);
        let expired = preview_share(friend.clone(), link).await.unwrap_err();
        assert!(expired.contains("expired"), "{expired}");
        // Another share fits once the first one stopped.
        assert!(share(owner.clone()).await.unwrap().ready);
    }

    /// Real service and account, by request only: `NOXMERA_SHARE_PROBE_DATA`
    /// (data folder) and `NOXMERA_SHARE_PROBE_INSTANCE`. Shares the instance,
    /// installs a copy in the same folder, then deletes the copy and stops sharing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "Uses the real data folder, account and service"]
    async fn live_share_probe() {
        let root = PathBuf::from(std::env::var_os("NOXMERA_SHARE_PROBE_DATA").unwrap());
        let name = std::env::var("NOXMERA_SHARE_PROBE_INSTANCE").unwrap();
        let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
        let store =
            InstanceStore::new(crate::LauncherPaths::new(&root).with_folders(settings.folders));
        assert_eq!(
            my_share(store.clone()).await.unwrap(),
            None,
            "Already sharing"
        );
        let started = std::time::Instant::now();
        let progress: Progress = std::sync::Arc::new(|_| {});
        let shared = share_instance(
            store.clone(),
            name.clone(),
            DownloadControl::default(),
            progress,
        )
        .await
        .unwrap();
        println!(
            "shared in {:?}: expires {} ready {}",
            started.elapsed(),
            shared.expires,
            shared.ready
        );
        let link = ShareLink::parse(&shared.link).unwrap();
        let preview = preview_share(store.clone(), link.clone()).await.unwrap();
        println!("preview: {preview:?}");
        let started = std::time::Instant::now();
        let copy = install_share(
            store.clone(),
            link.clone(),
            DownloadControl::default(),
            std::sync::Arc::new(|_| {}),
        )
        .await;
        let result = match &copy {
            Ok(copy) => {
                let count = |instance: &str, folder: &str| {
                    std::fs::read_dir(store.directory(instance).unwrap().join(folder))
                        .map(|entries| entries.count())
                        .unwrap_or(0)
                };
                println!(
                    "installed «{}» in {:?}: mods {}→{}, config entries {}→{}",
                    copy.name,
                    started.elapsed(),
                    count(&name, "mods"),
                    count(&copy.name, "mods"),
                    count(&name, "config"),
                    count(&copy.name, "config"),
                );
                store.delete(&copy.name).map_err(|e| e.to_string())
            }
            Err(error) => Err(error.clone()),
        };
        stop_sharing(store.clone()).await.unwrap();
        assert_eq!(my_share(store.clone()).await.unwrap(), None);
        println!("copy deleted and sharing stopped");
        result.unwrap();
    }
}
