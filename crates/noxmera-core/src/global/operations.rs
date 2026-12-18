use super::*;
#[cfg(test)]
#[path = "download_probe.rs"]
mod download_probe;
#[cfg(test)]
#[path = "publication_probe.rs"]
mod publication_probe;
#[path = "transport_upload.rs"]
mod transport;
use crate::{
    Instance, InstanceStore, game::GameLauncher, mod_catalog::DownloadControl, network,
    storage::safe_relative,
};
use futures::{StreamExt, TryStreamExt, stream};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::{collections::HashSet, fs, io::SeekFrom, path::Path, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub type Progress = Arc<dyn Fn(ProgressUpdate) + Send + Sync>;
struct TransferProgress {
    done: std::sync::Mutex<u64>,
    total: u64,
    report: Progress,
}
impl TransferProgress {
    fn new(total: u64, report: Progress) -> Self {
        Self {
            done: std::sync::Mutex::new(0),
            total,
            report,
        }
    }
    fn report(&self, amount: u64, message: String) {
        let mut done = self.done.lock().unwrap_or_else(|error| error.into_inner());
        *done = done.saturating_add(amount).min(self.total);
        (self.report)(ProgressUpdate {
            message,
            bytes: (self.total > 0).then_some((*done, self.total)),
        });
    }
}
pub async fn refresh(store: &InstanceStore, name: &str) -> Result<Option<Details>, String> {
    let Some(bound) = read_local_binding(store, name).await? else {
        return Ok(None);
    };
    let client = Client::connect(store).await?;
    refresh_bound(store, &client, bound).await
}
/// Reuse the connected account when reconciling library/editor bindings.
/// Only an explicit retirement response unlinks; offline/denied/missing endpoints keep it.
pub async fn refresh_with_client(
    store: &InstanceStore,
    name: &str,
    client: &Client,
) -> Result<Option<Details>, String> {
    let Some(bound) = read_local_binding(store, name).await? else {
        return Ok(None);
    };
    refresh_bound(store, client, bound).await
}
async fn read_local_binding(store: &InstanceStore, name: &str) -> Result<Option<Binding>, String> {
    let read = store.clone();
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || binding(&read, &name))
        .await
        .map_err(|_| "Could not read Global instance")?
}
async fn refresh_bound(
    store: &InstanceStore,
    client: &Client,
    bound: Binding,
) -> Result<Option<Details>, String> {
    check_origin(client, &bound)?;
    let Some(details) = client.details_if_published(&bound.instance_id).await? else {
        unlink_retired(store, bound).await?;
        return Ok(None);
    };
    check_owner(&bound, &details)?;
    let _ = client.report(&bound.instance_id, bound.revision).await;
    Ok(Some(details))
}
async fn unlink_retired(store: &InstanceStore, bound: Binding) -> Result<(), String> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || local::unlink_publication(&store, &bound))
        .await
        .map_err(|_| "Could not unlink retired Global instance")??;
    Ok(())
}
fn check_origin(client: &Client, bound: &Binding) -> Result<(), String> {
    if client.endpoint() != bound.endpoint {
        return Err("This instance follows another Global service".into());
    }
    Ok(())
}
fn check_owner(bound: &Binding, details: &Details) -> Result<(), String> {
    if bound.owner.uuid != details.access.owner.uuid
        || bound.instance_id != details.manifest.instance_id
        || details.manifest.revision < bound.revision
    {
        return Err("Global owner or revision changed unexpectedly".into());
    }
    Ok(())
}
pub async fn publish(
    store: InstanceStore,
    name: String,
    game: GameLauncher,
    control: DownloadControl,
    progress: Progress,
) -> Result<Details, String> {
    publish_reviewed(store, name, game, control, progress, None).await
}
pub async fn publish_reviewed(
    store: InstanceStore,
    name: String,
    game: GameLauncher,
    control: DownloadControl,
    progress: Progress,
    reviewed: Option<Snapshot>,
) -> Result<Details, String> {
    publish_selected(store, name, game, control, progress, reviewed, None).await
}
pub async fn publish_selected(
    store: InstanceStore,
    name: String,
    game: GameLauncher,
    control: DownloadControl,
    progress: Progress,
    reviewed: Option<Snapshot>,
    selection: Option<PublishReview>,
) -> Result<Details, String> {
    log::info!("Global: publishing reviewed instance");
    let mut guard = control.abort_on_drop();
    let _reservation = game.reserve_modification(&name)?;
    progress("Checking local mods…".into());
    let read = store.clone();
    let n = name.clone();
    let cancel = control.clone();
    let mut source = tokio::task::spawn_blocking(move || {
        let source = snapshot(&read, &n, &cancel)?;
        crate::mods::validate_global_folder(&source.root.join("mods"))?;
        Ok::<_, String>(source)
    })
    .await
    .map_err(|_| "Could not inspect Global mods")??;
    if reviewed
        .as_ref()
        .is_some_and(|expected| !expected.matches(&source))
    {
        return Err("The local instance changed; refresh before publishing Global".into());
    }
    let client = Client::connect(&store).await?;
    let checked_source = source.clone();
    let default_excluded = if selection.is_none() {
        let read = store.clone();
        let n = name.clone();
        tokio::task::spawn_blocking(move || super::selection::read_publish_exclusions(&read, &n))
            .await
            .map_err(|_| "Could not read publication selection")??
    } else {
        Default::default()
    };
    control.check()?;
    let extensions = !client.capabilities().await?.legacy;
    let mut available = HashSet::new();
    if let Some(bound) = &source.binding {
        check_origin(&client, bound)?;
        let current = client.details(&bound.instance_id).await?;
        check_owner(bound, &current)?;
        if selection
            .as_ref()
            .is_some_and(|review| review.baseline.as_ref() != Some(&current.manifest))
        {
            return Err("Global changed; refresh the change list before publishing".into());
        }
        current
            .access
            .can_publish(&bound.instance_id, &client.identity.uuid)?;
        if current.manifest.minecraft != source.manifest.minecraft
            || current.manifest.loader != source.manifest.loader
        {
            return Err("Create a new Global instance when Minecraft or its loader changes".into());
        }
        available.extend(
            current
                .manifest
                .mods
                .iter()
                .chain(&current.manifest.content.resource_packs)
                .chain(&current.manifest.content.pack_files)
                .flat_map(|file| file.chunks.iter().map(|chunk| chunk.sha256.clone())),
        );
        let artwork = client.artwork(&bound.instance_id).await?;
        let review = selection.clone().unwrap_or_else(|| PublishReview {
            baseline: Some(current.manifest.clone()),
            excluded: default_excluded.clone(),
            default_server: current.manifest.content.default_server.clone(),
        });
        review.apply(&mut source.manifest);
        let loader_changed = current.manifest.loader_version != source.manifest.loader_version;
        // A copy that is behind still has the previous loader: publishing it would
        // undo the pack's change without anyone asking for it.
        if loader_changed && bound.revision < current.manifest.revision {
            return Err(
                "Update this instance before publishing another loader version, or uncheck it"
                    .into(),
            );
        }
        if !loader_changed
            && current.manifest.mods == source.manifest.mods
            && current.manifest.content == source.manifest.content
            && current.manifest.name == source.manifest.name
            && (!extensions
                || artwork.as_ref().and_then(|icon| icon.reference.as_ref())
                    == source.artwork.reference.as_ref())
        {
            return Err("There are no changes to publish".into());
        }
        source.manifest.revision = current
            .manifest
            .revision
            .checked_add(1)
            .ok_or("Global revision overflow")?;
    } else {
        if selection.is_none() {
            PublishReview {
                baseline: None,
                excluded: default_excluded,
                default_server: None,
            }
            .apply(&mut source.manifest);
        }
        if let Some(review) = &selection {
            if review.baseline.is_some() {
                return Err("Global changed; refresh the change list before publishing".into());
            }
            review.apply(&mut source.manifest);
        }
        if !source.manifest.content.is_empty() && !client.content_supported().await? {
            return Err(
                "Shared servers and resource packs require the Global service update".into(),
            );
        }
        if !source.manifest.content.pack_files.is_empty() && !client.pack_supported().await? {
            return Err("Sharing modpack configuration requires the Global service update".into());
        }
        let access = client.create(&source.manifest).await?;
        source.manifest.instance_id = access.instance_id;
        source.manifest.revision = 1;
    }
    if selection
        .as_ref()
        .is_some_and(|review| review.default_server.is_some())
        && source.manifest.content.default_server.is_none()
    {
        return Err("Include the default server in the publication".into());
    }
    source.manifest.validate()?;
    let modern_transfer = client
        .transfer_supported(&source.manifest.instance_id)
        .await?;
    if modern_transfer {
        let chunks: Vec<_> = source
            .manifest
            .mods
            .iter()
            .chain(&source.manifest.content.resource_packs)
            .chain(&source.manifest.content.pack_files)
            .flat_map(|file| file.chunks.iter().cloned())
            .collect();
        available.extend(
            client
                .present_chunks(&source.manifest.instance_id, &chunks)
                .await?,
        );
    }
    if !source.manifest.content.pack_files.is_empty() && !client.pack_supported().await? {
        return Err("Sharing modpack configuration requires the Global service update".into());
    }
    let icon_bytes = if extensions {
        source
            .artwork
            .png
            .as_ref()
            .map_or(0, |png| png.len() as u64)
    } else {
        0
    };
    let transfer = Arc::new(TransferProgress::new(
        source
            .manifest
            .mods
            .iter()
            .chain(&source.manifest.content.resource_packs)
            .chain(&source.manifest.content.pack_files)
            .map(|file| file.size)
            .sum::<u64>()
            + icon_bytes,
        progress.clone(),
    ));
    transfer.report(0, "Uploading Global content…".into());
    if extensions && let Some(png) = &source.artwork.png {
        let hash = hex::encode(Sha256::digest(png));
        control.check()?;
        client
            .upload_retry(
                &source.manifest.instance_id,
                &hash,
                png.clone(),
                &control,
                &|seconds| {
                    transfer.report(0, format!("Global busy; retrying in {seconds} seconds"))
                },
            )
            .await?;
        transfer.report(png.len() as u64, "Instance icon uploaded".into());
    }
    let root = source.root.clone();
    let id = source.manifest.instance_id.clone();
    let files = source
        .manifest
        .mods
        .iter()
        .cloned()
        .map(|f| (FileGroup::Mods, f))
        .chain(
            source
                .manifest
                .content
                .resource_packs
                .iter()
                .cloned()
                .map(|f| (FileGroup::Resources, f)),
        )
        .chain(
            source
                .manifest
                .content
                .pack_files
                .iter()
                .cloned()
                .map(|f| (FileGroup::Pack, f)),
        )
        .collect::<Vec<_>>();
    if modern_transfer {
        transport::upload_files(&client, &root, &id, &files, available, &control, &transfer)
            .await?;
    } else {
        stream::iter(files)
            .map(|(group, file)| {
                let root = &root;
                let client = &client;
                let control = &control;
                let transfer = &transfer;
                let id = &id;
                let available = &available;
                async move {
                    if file
                        .chunks
                        .iter()
                        .all(|chunk| available.contains(&chunk.sha256))
                    {
                        transfer.report(file.size, format!("Reusing {}", file.name));
                        return Ok(());
                    }
                    let path = match group {
                        FileGroup::Pack => safe_relative(root, &file.name)?,
                        FileGroup::Mods => {
                            safe_relative(&safe_relative(root, "mods")?, &file.name)?
                        }
                        FileGroup::Resources => {
                            safe_relative(&safe_relative(root, "resourcepacks")?, &file.name)?
                        }
                    };
                    let mut input = tokio::fs::File::open(path)
                        .await
                        .map_err(|e| e.to_string())?;
                    for (index, chunk) in file.chunks.iter().enumerate() {
                        if available.contains(&chunk.sha256) {
                            input
                                .seek(SeekFrom::Current(chunk.size as i64))
                                .await
                                .map_err(|e| e.to_string())?;
                            transfer.report(chunk.size, format!("Reusing {}", file.name));
                            continue;
                        }
                        control.check()?;
                        transfer.report(
                            0,
                            format!(
                                "Uploading {} | {} / {}",
                                file.name,
                                index + 1,
                                file.chunks.len()
                            ),
                        );
                        let mut bytes = vec![0; chunk.size as usize];
                        input
                            .read_exact(&mut bytes)
                            .await
                            .map_err(|_| "Local mod changed during upload")?;
                        if hex::encode(Sha256::digest(&bytes)) != chunk.sha256 {
                            return Err("Local mod changed during upload".into());
                        }
                        client
                            .upload_retry(id, &chunk.sha256, bytes, control, &|seconds| {
                                transfer.report(
                                    0,
                                    format!("Global busy; retrying in {seconds} seconds"),
                                )
                            })
                            .await?;
                        transfer.report(
                            chunk.size,
                            format!(
                                "Uploaded {} | {} / {}",
                                file.name,
                                index + 1,
                                file.chunks.len()
                            ),
                        );
                    }
                    if input.read_u8().await.is_ok() {
                        return Err("Local mod changed during upload".into());
                    }
                    Ok::<_, String>(())
                }
            })
            .buffer_unordered(2)
            .try_collect::<Vec<_>>()
            .await?;
    }
    let read = store.clone();
    let n = name.clone();
    let expected = checked_source.clone();
    let cancel = control.clone();
    tokio::task::spawn_blocking(move || local::check_snapshot(&read, &n, &expected, &cancel))
        .await
        .map_err(|_| "Could not recheck Global mods")??;
    if let Some(selection) = &selection {
        let root = source.root.clone();
        let excluded = selection.excluded.clone();
        tokio::task::spawn_blocking(move || super::selection::save_exclusions(&root, &excluded))
            .await
            .map_err(|_| "Could not save Global publication selection")??;
    }
    control.begin_commit()?;
    progress("Publishing Global revision…".into());
    let details = client.publish(&source.manifest).await?;
    if extensions {
        client
            .set_artwork(
                &details.manifest.instance_id,
                source.artwork.reference.as_deref(),
                details.manifest.revision,
            )
            .await?;
    }
    let bound = Binding::from_details(client.endpoint(), &details);
    let published_loader = details.manifest.loader_version.clone();
    let target = store.clone();
    let expected = checked_source;
    tokio::task::spawn_blocking(move || {
        let _lock = target.lock_mutations().map_err(|e| e.to_string())?;
        local::check_snapshot(&target, &name, &expected, &DownloadControl::default())?;
        local::save_binding(&source.root, &bound)?;
        local::record_loader(
            &source.root,
            &bound.instance_id,
            published_loader.as_deref(),
        );
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "Global revision published; could not link the local instance")??;
    let _ = client
        .report(&details.manifest.instance_id, details.manifest.revision)
        .await;
    guard.finish();
    Ok(details)
}

async fn assemble(
    client: &Client,
    store: &InstanceStore,
    id: &str,
    file: &ModFile,
    target: &Path,
    control: &DownloadControl,
    progress: &TransferProgress,
) -> Result<(), String> {
    control.check()?;
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }
    let mut output = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .await
        .map_err(|e| e.to_string())?;
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut size = 0u64;
    for (index, chunk) in file.chunks.iter().enumerate() {
        control.check()?;
        progress.report(
            0,
            format!(
                "Downloading {} | {} / {}",
                file.name,
                index + 1,
                file.chunks.len()
            ),
        );
        let cache = chunk_cache(store, chunk)?;
        let bytes = match read_chunk(&cache, chunk).await {
            Ok(bytes) => bytes,
            Err(_) => {
                // Batches already counted their chunks; only a fallback fetch reports here.
                let location = client.chunk_location(id, chunk).await?;
                // Never attach a Minecraft or Global bearer to GitHub's download.
                let http = download_http();
                tokio::select! {biased;_=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
                result=transport::download(client.chunk_request(http,&location),&location,&cache)=>result?,}
                let bytes = read_chunk(&cache, chunk).await?;
                progress.report(
                    chunk.size,
                    format!(
                        "Downloaded {} | {} / {}",
                        file.name,
                        index + 1,
                        file.chunks.len()
                    ),
                );
                bytes
            }
        };
        sha1.update(&bytes);
        sha256.update(&bytes);
        size += bytes.len() as u64;
        output.write_all(&bytes).await.map_err(|e| e.to_string())?;
    }
    control.check()?;
    if size != file.size
        || hex::encode(sha1.finalize()) != file.sha1
        || hex::encode(sha256.finalize()) != file.sha256
    {
        return Err(format!("Global mod integrity check failed: {}", file.name));
    }
    output.flush().await.map_err(|e| e.to_string())?;
    output.sync_all().await.map_err(|e| e.to_string())?;
    Ok(())
}
fn chunk_cache(store: &InstanceStore, chunk: &Chunk) -> Result<std::path::PathBuf, String> {
    safe_relative(
        store.paths().root(),
        &format!(
            "cache/global/chunks/{}/{}",
            &chunk.sha256[..2],
            chunk.sha256
        ),
    )
}
/// Verified bytes (hashed by the caller) land atomically in the chunk cache.
async fn write_chunk(store: &InstanceStore, chunk: &Chunk, bytes: Vec<u8>) -> Result<(), String> {
    let path = chunk_cache(store, chunk)?;
    crate::cache::prune_later(store.paths());
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let parent = path.parent().ok_or("Invalid Global cache path")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        staged.write_all(&bytes).map_err(|e| e.to_string())?;
        staged.persist(&path).map_err(|e| e.error.to_string())?;
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "Could not cache Global content".to_owned())?
}
/// Cold downloads in few streamed requests: every chunk missing from the cache
/// (deduplicated across files) arrives through `chunk-batch` frames, up to
/// eight at once, before `assemble` builds files from the cache. Anything a
/// batch could not stream is left for `assemble`'s per-chunk fallback.
/// Progress counts each chunk occurrence once: cached ones immediately,
/// downloaded ones as they land.
async fn prefetch(
    client: &Client,
    store: &InstanceStore,
    id: &str,
    files: &[ModFile],
    control: &DownloadControl,
    progress: &TransferProgress,
) -> Result<(), String> {
    use futures::FutureExt;
    let mut chunks: std::collections::BTreeMap<String, (Chunk, u64)> = Default::default();
    for chunk in files.iter().flat_map(|file| &file.chunks) {
        chunks
            .entry(chunk.sha256.clone())
            .or_insert_with(|| (chunk.clone(), 0))
            .1 += 1;
    }
    let mut missing = Vec::new();
    for (chunk, count) in chunks.into_values() {
        let cached = tokio::fs::metadata(chunk_cache(store, &chunk)?)
            .await
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == chunk.size);
        if cached {
            // `assemble` still verifies the cached bytes before use.
            progress.report(chunk.size * count, "Using cached Global content".into());
        } else {
            missing.push((chunk, count));
        }
    }
    let mut batches: Vec<Vec<(Chunk, u64)>> = Vec::new();
    let mut bytes = 0u64;
    for item in missing {
        let full = batches.last().is_none_or(|batch| {
            batch.len() >= client::DOWNLOAD_PARTS || bytes + item.0.size > client::DOWNLOAD_BYTES
        });
        if full {
            batches.push(Vec::new());
            bytes = 0;
        }
        bytes += item.0.size;
        batches.last_mut().unwrap().push(item);
    }
    stream::iter(batches)
        .map(|batch| {
            let counts: std::collections::HashMap<String, u64> = batch
                .iter()
                .map(|(chunk, count)| (chunk.sha256.clone(), *count))
                .collect();
            let chunks: Vec<Chunk> = batch.into_iter().map(|(chunk, _)| chunk).collect();
            async move {
                client
                    .download_batch(id, &chunks, control, |chunk, bytes| {
                        let count = counts.get(&chunk.sha256).copied().unwrap_or(1);
                        async move {
                            write_chunk(store, &chunk, bytes).await?;
                            progress
                                .report(chunk.size * count, "Downloading Global content…".into());
                            Ok(())
                        }
                        .boxed()
                    })
                    .await
                    .map(|_| ())
            }
            .boxed()
        })
        .buffer_unordered(client::DOWNLOAD_SLOTS)
        .try_collect::<Vec<_>>()
        .await?;
    Ok(())
}
/// Small published files the index cannot compare yet: their local copy was
/// rewritten by the game (`noise`) but the published bytes were never seen here (a
/// publication or copy from before the comparison existed). Downloads them
/// (cached) and learns their normalized hash. Returns how many were learned;
/// take a new snapshot when it is not zero.
pub async fn learn_noise(
    client: &Client,
    store: &InstanceStore,
    source: &Snapshot,
) -> Result<usize, String> {
    const MAX_FILES: usize = 256;
    let Some(bound) = &source.binding else {
        return Ok(0);
    };
    let root = source.root.clone();
    let equivalents =
        tokio::task::spawn_blocking(move || local::HashIndex::load(&root).equivalents)
            .await
            .map_err(|_| "Could not read the Global hash index")?;
    let local: std::collections::HashMap<&str, &ModFile> = source
        .manifest
        .content
        .pack_files
        .iter()
        .map(|file| (file.name.as_str(), file))
        .collect();
    let wanted: Vec<ModFile> = bound
        .content
        .pack_files
        .iter()
        .filter(|old| {
            old.size <= super::noise::MAX_TEXT
                && !equivalents.contains_key(&old.sha256)
                && local.get(old.name.as_str()).is_some_and(|current| {
                    *current != *old
                        && equivalents
                            .get(&current.sha256)
                            .is_some_and(|normalized| *normalized != old.sha256)
                })
        })
        .take(MAX_FILES)
        .cloned()
        .collect();
    if wanted.is_empty() {
        return Ok(0);
    }
    let control = DownloadControl::default();
    let progress =
        TransferProgress::new(wanted.iter().map(|file| file.size).sum(), Arc::new(|_| {}));
    prefetch(
        client,
        store,
        &bound.instance_id,
        &wanted,
        &control,
        &progress,
    )
    .await?;
    // `assemble` verifies each file and fetches what the batch did not stream.
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut learned = Vec::new();
    for (index, file) in wanted.iter().enumerate() {
        let target = scratch.path().join(index.to_string());
        assemble(
            client,
            store,
            &bound.instance_id,
            file,
            &target,
            &control,
            &progress,
        )
        .await?;
        let bytes = tokio::fs::read(&target).await.map_err(|e| e.to_string())?;
        if hex::encode(Sha256::digest(&bytes)) != file.sha256 {
            continue;
        }
        // Without date comments its own hash is the comparable one; storing it
        // avoids downloading it again on every refresh.
        let normalized =
            super::noise::normalized(&file.name, &bytes).unwrap_or_else(|| file.sha256.clone());
        learned.push((file.sha256.clone(), normalized));
    }
    let count = learned.len();
    let root = source.root.clone();
    tokio::task::spawn_blocking(move || local::learn_index(&root, &learned))
        .await
        .map_err(|_| "Could not save the Global hash index")?;
    log::info!("Global: compared {count} published config files without their date comments");
    Ok(count)
}
/// `learn_noise`, then a fresh snapshot when something was learned. Failures
/// keep the snapshot (the comparison is an improvement, never a requirement).
pub async fn settle_noise(
    client: &Client,
    store: &InstanceStore,
    name: &str,
    source: Snapshot,
) -> Result<Snapshot, String> {
    match learn_noise(client, store, &source).await {
        Ok(0) => Ok(source),
        Ok(_) => {
            let (read, n) = (store.clone(), name.to_owned());
            tokio::task::spawn_blocking(move || snapshot(&read, &n, &DownloadControl::default()))
                .await
                .map_err(|_| "Could not inspect Global instance")?
        }
        Err(error) => {
            log::warn!("Global: could not compare re-dated config files: {error}");
            Ok(source)
        }
    }
}
async fn read_chunk(path: &Path, expected: &Chunk) -> Result<Vec<u8>, String> {
    let metadata = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| "Missing cached chunk")?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() != expected.size
        || expected.size > CHUNK_BYTES
    {
        return Err("Invalid cached chunk".into());
    }
    let input = tokio::fs::File::open(path)
        .await
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    input
        .take(CHUNK_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != expected.size || hex::encode(Sha256::digest(&bytes)) != expected.sha256
    {
        return Err("Global chunk integrity check failed".into());
    }
    crate::cache::touch(path);
    Ok(bytes)
}
fn download_http() -> &'static reqwest::Client {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    HTTP.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("NoxmeraGlobal/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(180))
            .pool_max_idle_per_host(8)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let allowed = attempt.url().scheme() == "https"
                    && matches!(
                        attempt.url().host_str(),
                        Some(
                            "github.com"
                                | "release-assets.githubusercontent.com"
                                | "objects.githubusercontent.com"
                        )
                    );
                if attempt.previous().len() > 5 || !allowed {
                    attempt.error("Invalid Global download redirect")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .expect("Global HTTP client")
    })
}

/// Icons travel separately so existing v1 clients can still read every manifest.
/// The response never controls a filesystem path or an authenticated download URL.
pub async fn download_artwork(
    client: &Client,
    store: &InstanceStore,
    id: &str,
    control: &DownloadControl,
) -> Result<Option<LocalArtwork>, String> {
    let Some(artwork) = client.artwork(id).await? else {
        return Ok(None);
    };
    catalog_artwork(
        client,
        store,
        id,
        &CatalogArtwork {
            reference: artwork.reference,
            sha256: artwork.sha256,
            size: artwork.size,
        },
        control,
    )
    .await
    .map(Some)
}

/// Resolves an icon already listed by the catalog: the verified local cache
/// first, otherwise one authorized chunk download. No per-row metadata request.
pub async fn catalog_artwork(
    client: &Client,
    store: &InstanceStore,
    id: &str,
    artwork: &CatalogArtwork,
    control: &DownloadControl,
) -> Result<LocalArtwork, String> {
    artwork.validate()?;
    let png = if let Some(hash) = &artwork.sha256 {
        let chunk = Chunk {
            sha256: hash.clone(),
            size: artwork.size.ok_or("Missing icon size")?,
        };
        let path = safe_relative(
            store.paths().root(),
            &format!("cache/global/icons/{hash}.png"),
        )?;
        let bytes = match read_chunk(&path, &chunk).await {
            Ok(bytes) => bytes,
            Err(_) => {
                let url = client.chunk_url(id, &chunk).await?;
                tokio::select! {biased; _=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
                result=network::download_bounded(download_http(),&url,&path,None,Some(chunk.size),256*1024)=>result?,}
                read_chunk(&path, &chunk).await?
            }
        };
        let checked = bytes.clone();
        tokio::task::spawn_blocking(move || {
            let mut reader = image::ImageReader::with_format(
                std::io::Cursor::new(&checked),
                image::ImageFormat::Png,
            );
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(128);
            limits.max_image_height = Some(128);
            limits.max_alloc = Some(256 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|_| "Invalid Global PNG icon")?;
            if image.width() != 128 || image.height() != 128 {
                return Err("Invalid Global icon dimensions");
            }
            Ok(())
        })
        .await
        .map_err(|_| "Could not decode Global icon")?
        .map_err(str::to_owned)?;
        Some(bytes)
    } else {
        None
    };
    Ok(LocalArtwork {
        reference: artwork.reference.clone(),
        png,
    })
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileGroup {
    Mods,
    Resources,
    Pack,
}
impl FileGroup {
    fn files<'a>(self, mods: &'a [ModFile], content: &'a SharedContent) -> &'a [ModFile] {
        match self {
            Self::Mods => mods,
            Self::Resources => &content.resource_packs,
            Self::Pack => &content.pack_files,
        }
    }
    /// Root-relative folder of the group's manifest names.
    fn prefix(self) -> &'static str {
        match self {
            Self::Mods => "mods/",
            Self::Resources => "resourcepacks/",
            Self::Pack => "",
        }
    }
}
/// Downloads the group's new or changed files into `staging` (laid out like
/// the instance) and returns the changes to apply. A new copy (`existing`
/// None) stages every file; an update stages only what differs and never
/// copies the local files that stay.
#[allow(clippy::too_many_arguments)]
async fn stage(
    client: &Client,
    store: &InstanceStore,
    details: &Details,
    staging: &Path,
    control: &DownloadControl,
    progress: &Progress,
    existing: Option<&Snapshot>,
    group: FileGroup,
) -> Result<Vec<local::Change>, String> {
    details.validate()?;
    let prefix = group.prefix();
    let files = group.files(&details.manifest.mods, &details.manifest.content);
    let prior_files = existing
        .and_then(|s| s.binding.as_ref())
        .map(|b| group.files(&b.mods, &b.content))
        .unwrap_or_default();
    let local_files = existing
        .map(|s| group.files(&s.manifest.mods, &s.manifest.content))
        .unwrap_or_default();
    let local_by_name = local_files
        .iter()
        .map(|file| (file.name.to_lowercase(), file))
        .collect::<std::collections::HashMap<_, _>>();
    // Root-relative paths to remove; lowercase keys because Windows names are.
    let mut removed = std::collections::BTreeMap::<String, String>::new();
    let mut needed = vec![];
    let file_kind = match group {
        FileGroup::Mods => "mod",
        FileGroup::Resources => "resource pack",
        FileGroup::Pack => "modpack file",
    };
    if existing.is_some() {
        for old in prior_files {
            let replacement = files.iter().find(|file| file.name == old.name);
            if group == FileGroup::Pack && replacement == Some(old) {
                continue;
            }
            if let Some(current) = local_files.iter().find(|file| file.name == old.name)
                && replacement != Some(current)
                && current != old
            {
                return Err(format!(
                    "Local {file_kind} changed; preserve or remove it before updating: {}",
                    old.name
                ));
            }
            // Only a file the snapshot listed with the old revision's bytes:
            // never an unlisted personal file sharing the path on Windows.
            if let Some(current) = local_by_name.get(&old.name.to_lowercase())
                && *current == old
                && !files.iter().any(|f| f == old)
            {
                let relative = format!("{prefix}{}", current.name);
                removed.insert(relative.to_lowercase(), relative);
            }
        }
    }
    for file in files {
        if group == FileGroup::Pack && prior_files.iter().any(|old| old == file) {
            continue;
        }
        let current = local_by_name.get(&file.name.to_lowercase()).copied();
        let known = prior_files.iter().any(|old| Some(old) == current);
        if current == Some(file) {
            // Already identical locally: keep it even if the previous
            // revision listed it under this name with other bytes.
            removed.remove(&format!("{prefix}{}", file.name).to_lowercase());
            continue;
        }
        // Something the snapshot did not list (e.g. `UPPER.JAR`, a Windows
        // alias of `upper.jar`) must not be replaced by the commit.
        let unlisted = existing.is_some_and(|source| {
            current.is_none()
                && safe_relative(&source.root, &format!("{prefix}{}", file.name))
                    .is_ok_and(|path| path.exists())
        });
        if current.is_some() && !known || unlisted {
            return Err(format!(
                "A local {file_kind} conflicts with Global: {}",
                file.name
            ));
        }
        if let (Some(source), Some(current)) = (existing, current) {
            let relative = format!("{prefix}{}", current.name);
            if safe_relative(&source.root, &relative)?.exists() {
                removed.insert(relative.to_lowercase(), relative);
            }
        }
        needed.push(file.clone());
    }
    let transfer =
        TransferProgress::new(needed.iter().map(|file| file.size).sum(), progress.clone());
    transfer.report(0, "Downloading Global mods…".into());
    let transfer = &transfer;
    prefetch(
        client,
        store,
        &details.manifest.instance_id,
        &needed,
        control,
        transfer,
    )
    .await?;
    stream::iter(needed.clone())
        .map(|file| async move {
            let path = safe_relative(staging, &format!("{prefix}{}", file.name))?;
            assemble(
                client,
                store,
                &details.manifest.instance_id,
                &file,
                &path,
                control,
                transfer,
            )
            .await
        })
        // Mostly local now: files are built from the verified chunk cache.
        .buffer_unordered(8)
        .try_collect::<Vec<_>>()
        .await?;
    let mut changes: Vec<_> = removed.into_values().map(local::Change::remove).collect();
    changes.extend(
        needed
            .iter()
            .map(|file| local::Change::put(format!("{prefix}{}", file.name))),
    );
    let staging = staging.to_owned();
    let local_mods = existing.map(|s| s.root.join("mods"));
    let removed_mods: std::collections::HashSet<String> = changes
        .iter()
        .filter(|change| !change.put)
        .filter_map(|change| change.path.strip_prefix("mods/"))
        .map(str::to_lowercase)
        .collect();
    let cancel = control.clone();
    tokio::task::spawn_blocking(move || {
        cancel.check()?;
        match group {
            FileGroup::Resources => {
                for file in &needed {
                    let path = safe_relative(&staging, &format!("{prefix}{}", file.name))?;
                    if path.extension().is_some_and(|v| v == "zip") {
                        crate::mods::validate_archive(&path)?;
                    }
                }
                Ok(())
            }
            FileGroup::Mods => crate::mods::validate_global_update(
                local_mods.as_deref(),
                &staging.join("mods"),
                &removed_mods,
            ),
            FileGroup::Pack => super::pack::scan(&staging, &cancel).map(|_| ()),
        }
    })
    .await
    .map_err(|_| "Could not validate Global mods")??;
    Ok(changes)
}
/// Shared content of a new copy or an update: modpack files, resource packs
/// (with the pack order merged into `options.txt` of an existing copy) and
/// servers. A new copy merges the pack order after personal Sync instead.
async fn stage_content(
    client: &Client,
    store: &InstanceStore,
    details: &Details,
    staging: &Path,
    control: &DownloadControl,
    progress: &Progress,
    existing: Option<&Snapshot>,
) -> Result<Vec<local::Change>, String> {
    let empty = SharedContent::default();
    let old = existing
        .and_then(|s| s.binding.as_ref())
        .map(|b| &b.content)
        .unwrap_or(&empty);
    let next = &details.manifest.content;
    let mut changes = vec![];
    if !old.pack_files.is_empty() || !next.pack_files.is_empty() {
        changes.extend(
            stage(
                client,
                store,
                details,
                staging,
                control,
                progress,
                existing,
                FileGroup::Pack,
            )
            .await?,
        );
    }
    if !old.resource_packs.is_empty() || !next.resource_packs.is_empty() {
        changes.extend(
            stage(
                client,
                store,
                details,
                staging,
                control,
                progress,
                existing,
                FileGroup::Resources,
            )
            .await?,
        );
        // A new copy has no options.txt yet: `install` merges the pack order after
        // personal Sync. A file with only `resourcePacks:` here would lack
        // `version:`, and Sync would defer everything until Minecraft migrated it.
        if let Some(source) = existing {
            let original = crate::instance_files::read(
                &safe_relative(&source.root, "options.txt")?,
                2 * 1024 * 1024,
            )?;
            let options = super::content::merge_options(original.as_deref(), old, next)?;
            if original.as_deref() != Some(options.as_slice()) {
                tokio::fs::write(safe_relative(staging, "options.txt")?, options)
                    .await
                    .map_err(|e| e.to_string())?;
                changes.push(local::Change::put("options.txt".into()));
            }
        }
    }
    if !old.servers.is_empty() || !next.servers.is_empty() {
        let document = if let Some(source) = existing {
            crate::servers::ServerStore::new(store.clone(), source.manifest.name.clone()).load()?
        } else {
            crate::servers::ServerDocument::empty()
        };
        let bytes =
            document.merge_global(&old.servers, &next.servers, next.default_server.as_deref())?;
        let original = existing
            .map(|s| {
                crate::instance_files::read(
                    &safe_relative(&s.root, "servers.dat")?,
                    4 * 1024 * 1024,
                )
            })
            .transpose()?
            .flatten();
        if original.as_deref() != Some(bytes.as_slice()) {
            tokio::fs::write(safe_relative(staging, "servers.dat")?, bytes)
                .await
                .map_err(|e| e.to_string())?;
            if existing.is_some() {
                changes.push(local::Change::put("servers.dat".into()));
            }
        }
    }
    Ok(changes)
}
pub async fn install(
    store: InstanceStore,
    id: String,
    control: DownloadControl,
    progress: Progress,
) -> Result<Instance, String> {
    log::info!("Global: downloading linked instance");
    let mut guard = control.abort_on_drop();
    let client = Client::connect(&store).await?;
    let details = client.details(&id).await?;
    let artwork = download_artwork(&client, &store, &id, &control).await?;
    progress("Preparing Global instance…".into());
    let root = store.paths().instances();
    let parent = root.parent().ok_or("Invalid instances directory")?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|e| e.to_string())?;
    let staging = tempfile::Builder::new()
        .prefix(".noxmera-global-new-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let target = staging.path().join("data");
    tokio::fs::create_dir_all(target.join("mods"))
        .await
        .map_err(|e| e.to_string())?;
    stage(
        &client,
        &store,
        &details,
        &target,
        &control,
        &progress,
        None,
        FileGroup::Mods,
    )
    .await?;
    stage_content(
        &client, &store, &details, &target, &control, &progress, None,
    )
    .await?;
    let current = client.details(&id).await?;
    if current.manifest != details.manifest {
        return Err("Global instance changed during download; try again".into());
    }
    let bound = Binding::from_details(client.endpoint(), &details);
    let content = details.manifest.content.clone();
    let manifest = details.manifest.clone();
    let mut instance = Instance::new(
        details.manifest.name.clone(),
        details.manifest.minecraft.clone(),
    );
    instance.loader = details.manifest.loader.clone();
    instance.loader_version = details.manifest.loader_version.clone();
    control.begin_commit()?;
    progress("Installing Global mods…".into());
    let saved = tokio::task::spawn_blocking(move || {
        if let Some(artwork) = artwork {
            instance.icon = if let Some(png) = artwork.png {
                Some(
                    crate::icons::IconStore::new(store.clone())
                        .import_png(&instance.name, &png)?
                        .id,
                )
            } else {
                artwork.reference
            };
        }
        local::save_binding(&target, &bound)?;
        local::record_loader(
            &target,
            &bound.instance_id,
            manifest.loader_version.as_deref(),
        );
        // Verified downloads enter the hash index before Sync may rewrite a
        // config, so the first update does not read the whole pack again.
        let files = manifest_files(&manifest);
        let placed: Vec<_> = files
            .iter()
            .map(|(path, file)| (path.clone(), file))
            .collect();
        local::record_index(&target, &placed, &[]);
        progress("Applying your personal Sync settings…".into());
        crate::mod_catalog::modpack::stage_sync(&store, &target, &instance.version)?;
        super::content::stage_new_options(&target, &content)?;
        let saved = store
            .publish_import(&target, &instance)
            .map_err(|e| e.to_string())?;
        drop(staging);
        Ok::<_, String>(saved)
    })
    .await
    .map_err(|_| "Could not install Global instance")??;
    let _ = client.report(&id, details.manifest.revision).await;
    guard.finish();
    log::info!("Global: installation completed with personal Sync");
    Ok(saved)
}
/// Explicit repair for an already downloaded copy. Remote permissions are irrelevant:
/// the player owns these local settings, even after being blocked by the pack owner.
pub fn reapply_personal_sync(
    store: &InstanceStore,
    name: &str,
    game: &GameLauncher,
) -> Result<(), String> {
    let enabled = [
        crate::minecraft_settings::SettingsStore::new(store.paths().clone())
            .load()?
            .is_some_and(|p| p.enabled),
        crate::sodium_settings::SettingsStore::new(store.paths().clone())
            .load()?
            .is_some_and(|p| p.enabled),
        crate::xaero_settings::SettingsStore::new(store.paths().clone())
            .load()?
            .is_some_and(|p| p.enabled),
        crate::sodium_extra_settings::SettingsStore::new(store.paths().clone())
            .load()?
            .is_some_and(|p| p.enabled),
        crate::litematica_settings::SettingsStore::new(store.paths().clone())
            .load()?
            .is_some_and(|p| p.enabled),
    ];
    let mut recipe_enabled = false;
    for component in crate::recipe_settings::Component::ALL {
        recipe_enabled |=
            crate::recipe_settings::SettingsStore::new(store.paths().clone(), component)
                .load()?
                .is_some_and(|p| p.enabled);
    }
    if !recipe_enabled && !enabled.into_iter().any(|enabled| enabled) {
        return Err("Save your personal Sync settings and enable inheritance first".into());
    }
    let report = crate::personal_sync::apply(store, name, game)?;
    if !report.errors.is_empty() {
        return Err(report.errors.join("\n"));
    }
    Ok(())
}
pub async fn update(
    store: InstanceStore,
    name: String,
    game: GameLauncher,
    control: DownloadControl,
    progress: Progress,
) -> Result<bool, String> {
    log::info!("Global: checking instance updates");
    let mut guard = control.abort_on_drop();
    let read = store.clone();
    let n = name.clone();
    let first = tokio::task::spawn_blocking(move || {
        local::recover_instance(&read, &n)?;
        binding(&read, &n)?.ok_or_else(|| "This instance is not following Global".to_owned())
    })
    .await
    .map_err(|_| "Could not read Global binding")??;
    let client = Client::connect(&store).await?;
    check_origin(&client, &first)?;
    let Some(details) = client.details_if_published(&first.instance_id).await? else {
        unlink_retired(&store, first).await?;
        guard.finish();
        return Ok(false);
    };
    check_owner(&first, &details)?;
    if details.manifest.revision == first.revision {
        // Copies installed by 1.3.0 or older learn the pack's loader here.
        let read = store.clone();
        let n = name.clone();
        let (id, version) = (
            first.instance_id.clone(),
            details.manifest.loader_version.clone(),
        );
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(root) = read.directory(&n) {
                local::record_loader(&root, &id, version.as_deref());
            }
        })
        .await;
        guard.finish();
        let _ = client.report(&first.instance_id, first.revision).await;
        return Ok(false);
    }
    let _reservation = game.reserve_modification(&name)?;
    let started = std::time::Instant::now();
    let read = store.clone();
    let n = name.clone();
    let cancel = control.clone();
    let source = tokio::task::spawn_blocking(move || snapshot(&read, &n, &cancel))
        .await
        .map_err(|_| "Could not inspect Global instance")??;
    // A config the game only re-dated must not block the update as a local edit.
    let source = settle_noise(&client, &store, &name, source).await?;
    let bound = source
        .binding
        .as_ref()
        .ok_or("This instance is not following Global")?;
    if bound != &first {
        return Err("Global binding changed; refresh before updating".into());
    }
    if details.manifest.minecraft != source.manifest.minecraft
        || details.manifest.loader != source.manifest.loader
    {
        return Err("Minecraft or loader differs from this Global instance".into());
    }
    let loader_version = local::next_loader(
        &source.root,
        &first.instance_id,
        source.manifest.loader_version.as_deref(),
        details.manifest.loader_version.as_deref(),
    );
    let snapshot_ms = started.elapsed().as_millis();
    let staging = tempfile::Builder::new()
        .prefix(".noxmera-global-stage-")
        .tempdir_in(&source.root)
        .map_err(|e| e.to_string())?;
    let mut changes = stage(
        &client,
        &store,
        &details,
        staging.path(),
        &control,
        &progress,
        Some(&source),
        FileGroup::Mods,
    )
    .await?;
    changes.extend(
        stage_content(
            &client,
            &store,
            &details,
            staging.path(),
            &control,
            &progress,
            Some(&source),
        )
        .await?,
    );
    let staged_ms = started.elapsed().as_millis();
    let current = client.details(&bound.instance_id).await?;
    if current.manifest != details.manifest {
        return Err("Global instance changed during download; try again".into());
    }
    // A pack update can add or remove mods a world depends on: back worlds up
    // first (unchanged worlds are skipped). Without a backup, do not update.
    if !changes.is_empty() || loader_version.is_some() {
        progress("Backing up worlds…".into());
        let root = source.root.clone();
        tokio::task::spawn_blocking(move || {
            crate::world_backups::backup_worlds(&root, crate::world_backups::Reason::Global)
        })
        .await
        .map_err(|_| "Could not back up worlds")?
        .map_err(|error| format!("Could not back up worlds before updating: {error}"))?;
    }
    control.begin_commit()?;
    progress("Installing Global mods…".into());
    let next = Binding::from_details(client.endpoint(), &details);
    let id = bound.instance_id.clone();
    let cancel = control.clone();
    let known = manifest_files(&details.manifest);
    let published_loader = details.manifest.loader_version.clone();
    let loader_log = loader_version.clone().unwrap_or_else(|| "unchanged".into());
    let (puts, removals) = changes.iter().partition::<Vec<_>, _>(|change| change.put);
    let (puts, removals) = (puts.len(), removals.len());
    tokio::task::spawn_blocking(move || {
        let root = source.root.clone();
        let placed: Vec<_> = changes
            .iter()
            .filter(|change| change.put)
            .filter_map(|change| {
                known
                    .get(&change.path)
                    .map(|file| (change.path.clone(), file))
            })
            .collect();
        let removed: Vec<_> = changes
            .iter()
            .filter(|change| !change.put)
            .map(|change| change.path.clone())
            .collect();
        let id = next.instance_id.clone();
        local::commit(
            &store,
            &name,
            &source,
            staging,
            changes,
            local::Outcome {
                binding: next,
                loader_version,
            },
            &cancel,
        )?;
        local::record_loader(&root, &id, published_loader.as_deref());
        local::record_index(&root, &placed, &removed);
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "Could not commit Global update")??;
    log::info!(
        "Global: update applied in {} ms; snapshot_ms={snapshot_ms}, staged_ms={staged_ms}, put={puts}, removed={removals}, loader={loader_log}",
        started.elapsed().as_millis()
    );
    let _ = client.report(&id, details.manifest.revision).await;
    guard.finish();
    Ok(true)
}
/// Root-relative path of every shared file in `manifest`.
fn manifest_files(manifest: &Manifest) -> std::collections::HashMap<String, ModFile> {
    let mut files = std::collections::HashMap::new();
    for group in [FileGroup::Mods, FileGroup::Resources, FileGroup::Pack] {
        for file in group.files(&manifest.mods, &manifest.content) {
            files.insert(format!("{}{}", group.prefix(), file.name), file.clone());
        }
    }
    files
}
pub async fn unpublish(store: InstanceStore, name: String) -> Result<(), String> {
    let read = store.clone();
    let n = name.clone();
    let bound = tokio::task::spawn_blocking(move || binding(&read, &n))
        .await
        .map_err(|_| "Could not read Global binding")??
        .ok_or("This instance is not global")?;
    let client = Client::connect(&store).await?;
    check_origin(&client, &bound)?;
    client.unpublish(&bound.instance_id).await?;
    unlink_retired(&store, bound).await
}
