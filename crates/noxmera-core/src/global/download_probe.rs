//! Opt-in production measurement of a follower download: authenticates with the
//! active launcher, downloads one published Global instance into a temporary
//! library (cold cache, no local reuse), verifies every file and deletes it.
//! Never registers membership, installs, or touches local instances.
use super::*;
use crate::LauncherPaths;
use std::time::Instant;

fn emit(value: serde_json::Value) {
    use std::io::Write;
    println!("{value}");
    std::io::stdout().flush().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "production download benchmark; requires explicit flag, instance name and label"]
async fn live_global_download_phases() -> Result<(), String> {
    if std::env::var("NOXMERA_GLOBAL_DOWNLOAD_PROBE").as_deref() != Ok("1") {
        return Err("Set NOXMERA_GLOBAL_DOWNLOAD_PROBE=1 explicitly".into());
    }
    let wanted =
        std::env::var("NOXMERA_GLOBAL_DOWNLOAD_NAME").map_err(|_| "Instance name required")?;
    let label =
        std::env::var("NOXMERA_GLOBAL_DOWNLOAD_LABEL").map_err(|_| "Probe label required")?;
    if label.is_empty()
        || label.len() > 32
        || !label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("Unexpected probe label".into());
    }
    let real = InstanceStore::new(LauncherPaths::discover().map_err(str::to_owned)?);
    let entire = Instant::now();
    let client = Client::connect(&real).await?;
    if client.endpoint().trim_end_matches('/')
        != "https://noxmera-global.noxmera-launcher.workers.dev"
    {
        return Err("Unexpected production endpoint".into());
    }
    let connect_seconds = entire.elapsed().as_secs_f64();
    let started = Instant::now();
    let entry = client
        .catalog()
        .await?
        .into_iter()
        .find(|entry| entry.name == wanted)
        .ok_or("Instance not found in the Global catalog")?;
    let details = client.details(&entry.instance_id).await?;
    let metadata_seconds = started.elapsed().as_secs_f64();
    let manifest = &details.manifest;
    let files: Vec<&ModFile> = manifest
        .mods
        .iter()
        .chain(&manifest.content.resource_packs)
        .chain(&manifest.content.pack_files)
        .collect();
    let bytes: u64 = files.iter().map(|file| file.size).sum();
    let chunks: usize = files.iter().map(|file| file.chunks.len()).sum();

    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    let target = temp.path().join("data");
    tokio::fs::create_dir_all(target.join("mods"))
        .await
        .map_err(|e| e.to_string())?;
    let control = DownloadControl::default();
    let progress: Progress = Arc::new(|_| {});
    let started = Instant::now();
    stage(
        &client,
        &store,
        &details,
        &target.join("mods"),
        &control,
        &progress,
        None,
        FileGroup::Mods,
    )
    .await?;
    let mods_seconds = started.elapsed().as_secs_f64();
    let started = Instant::now();
    stage_content(
        &client, &store, &details, &target, &control, &progress, None,
    )
    .await?;
    let content_seconds = started.elapsed().as_secs_f64();
    let download_seconds = mods_seconds + content_seconds;
    emit(serde_json::json!({
        "phase": "benchmark",
        "label": label,
        "files": files.len(),
        "mods": manifest.mods.len(),
        "pack_files": manifest.content.pack_files.len(),
        "resource_packs": manifest.content.resource_packs.len(),
        "bytes": bytes,
        "chunks": chunks,
        "connect_seconds": connect_seconds,
        "metadata_seconds": metadata_seconds,
        "mods_seconds": mods_seconds,
        "content_seconds": content_seconds,
        "download_seconds": download_seconds,
        "megabytes_per_second": bytes as f64 / 1_048_576.0 / download_seconds.max(0.001),
        "total_seconds": entire.elapsed().as_secs_f64(),
        "debug_client": cfg!(debug_assertions),
    }));
    Ok(())
}
