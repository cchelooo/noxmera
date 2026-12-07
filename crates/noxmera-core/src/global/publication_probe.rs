//! Opt-in production measurement: read only an authorized test instance
//! (cobbleverse_test by default, Craftoria on request), retire only a new probe UUID.
use super::*;
use crate::LauncherPaths;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn emit(value: serde_json::Value) {
    use std::io::Write;
    println!("{value}");
    std::io::stdout().flush().unwrap();
}
fn phase(times: &mut BTreeMap<&'static str, f64>, label: &'static str, start: Instant) {
    let seconds = start.elapsed().as_secs_f64();
    times.insert(label, seconds);
    emit(serde_json::json!({"phase":label,"seconds":seconds}));
}

#[tokio::test]
#[ignore = "production publication benchmark; requires explicit flag, label and owner login"]
async fn live_cobbleverse_publication_phases() -> Result<(), String> {
    if std::env::var("NOXMERA_GLOBAL_PUBLICATION_PROBE").as_deref() != Ok("1") {
        return Err("Set NOXMERA_GLOBAL_PUBLICATION_PROBE=1 explicitly".into());
    }
    let label =
        std::env::var("NOXMERA_GLOBAL_PUBLICATION_LABEL").map_err(|_| "Probe label required")?;
    if ![
        "baseline",
        "local-uploads",
        "parallel-r2",
        "placement",
        "batched-d1",
        "parallel-client",
        "parallel-8",
        "release",
        "large-pack",
    ]
    .contains(&label.as_str())
    {
        return Err("Unexpected probe label".into());
    }
    // Only instances the owner authorized for publication tests; never written.
    let instance = std::env::var("NOXMERA_GLOBAL_PUBLICATION_INSTANCE")
        .unwrap_or_else(|_| "cobbleverse_test".into());
    if !["cobbleverse_test", "Craftoria"].contains(&instance.as_str()) {
        return Err("Unexpected probe instance".into());
    }
    let instance = instance.as_str();
    let store = InstanceStore::new(LauncherPaths::discover().map_err(str::to_owned)?);
    let control = DownloadControl::default();
    let mut times = BTreeMap::new();
    let entire = Instant::now();
    let started = Instant::now();
    let reviewed = super::super::snapshot(&store, instance, &control)?;
    phase(&mut times, "review_snapshot", started);
    let started = Instant::now();
    let source = super::super::snapshot(&store, instance, &control)?;
    if !source.matches(&reviewed) {
        return Err("Test copy changed before measurement".into());
    }
    phase(&mut times, "publish_snapshot", started);
    let started = Instant::now();
    let client = Client::connect(&store).await?;
    if client.endpoint().trim_end_matches('/')
        != "https://noxmera-global.noxmera-launcher.workers.dev"
        || client.status().await?.publisher_uuid != client.identity.uuid
    {
        return Err("Unexpected production endpoint or account".into());
    }
    phase(&mut times, "connect", started);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let mut manifest = source.manifest.clone();
    manifest.instance_id = "0".repeat(32);
    manifest.revision = 1;
    manifest.name = format!("Noxmera publication probe {label} {stamp:x}");
    let started = Instant::now();
    let id = client.create(&manifest).await?.instance_id;
    if source
        .binding
        .as_ref()
        .is_some_and(|bound| bound.instance_id == id)
    {
        return Err("Refusing to use the source publication UUID".into());
    }
    manifest.instance_id = id.clone();
    phase(&mut times, "create", started);
    emit(serde_json::json!({"phase":"created","label":label,"probe_id":id}));
    let result=tokio::time::timeout(Duration::from_secs(1800),async {
        let slots=client.parallel_uploads(&id).await?;
        if slots<2||!client.transfer_supported(&id).await? {
            return Err("Expected parallel 4 MiB transfers".into());
        }
        emit(serde_json::json!({"phase":"slots","parallel_uploads":slots}));
        let files:Vec<_>=manifest.mods.iter().cloned().map(|f|(FileGroup::Mods,f))
            .chain(manifest.content.resource_packs.iter().cloned().map(|f|(FileGroup::Resources,f)))
            .chain(manifest.content.pack_files.iter().cloned().map(|f|(FileGroup::Pack,f))).collect();
        let chunks:Vec<_>=files.iter().flat_map(|(_,f)|f.chunks.iter().cloned()).collect();
        let total:u64=files.iter().map(|(_,f)|f.size).sum();
        let started=Instant::now();
        let known=client.present_chunks(&id,&chunks).await?;
        if !known.is_empty(){return Err("Fresh probe unexpectedly reused remote chunks".into());}
        phase(&mut times,"presence",started);
        let last=Arc::new(std::sync::Mutex::new(Instant::now()));
        let retries=Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let retry_count=retries.clone();
        let progress:Progress=Arc::new(move|update|{
            if update.message.contains("retrying") {retry_count.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
            let mut last=last.lock().unwrap();
            if last.elapsed()>=Duration::from_secs(5){
                emit(serde_json::json!({"phase":"progress","bytes":update.bytes,"retry":update.message.contains("retrying")}));
                *last=Instant::now();
            }
        });
        let progress=Arc::new(TransferProgress::new(total,progress));
        let started=Instant::now();
        if let Some(png)=&source.artwork.png {
            client.upload_retry(&id,&hex::encode(Sha256::digest(png)),png.clone(),&control,&|_|{}).await?;
        }
        phase(&mut times,"artwork_upload",started);
        let started=Instant::now();
        transport::upload_files(&client,&source.root,&id,&files,known,&control,&progress).await?;
        phase(&mut times,"upload",started);
        let started=Instant::now();
        local::check_snapshot(&store,instance,&source,&control)?;
        phase(&mut times,"precommit_recheck",started);
        let started=Instant::now();
        client.publish(&manifest).await?;
        client.set_artwork(&id,source.artwork.reference.as_deref(),1).await?;
        phase(&mut times,"commit",started);
        let started=Instant::now();
        local::check_snapshot(&store,instance,&source,&control)?;
        phase(&mut times,"postcommit_recheck",started);
        let initial_seconds=entire.elapsed().as_secs_f64();
        let samples=tempfile::tempdir().map_err(|e|e.to_string())?;
        let mut sample_chunks=vec![];
        for (_,file) in [files.first().unwrap(),files.iter().max_by_key(|(_,f)|f.size).unwrap(),files.last().unwrap()] {
            if let Some(chunk)=file.chunks.last(){sample_chunks.push(chunk);}
        }
        for (index,chunk) in sample_chunks.iter().enumerate() {
            let location=client.chunk_location(&id,chunk).await?;
            transport::download(client.chunk_request(network::client(),&location),&location,&samples.path().join(format!("sample-{index}"))).await?;
        }
        // Measure a real revision with one new 12 KiB file, without touching the copy.
        let delta=vec![73;12*1024];
        fs::create_dir(samples.path().join("config")).map_err(|e|e.to_string())?;
        fs::write(samples.path().join("config/global-publication-probe-delta.txt"),&delta).map_err(|e|e.to_string())?;
        let hash=hex::encode(Sha256::digest(&delta));
        let file=ModFile{name:"config/global-publication-probe-delta.txt".into(),size:delta.len() as u64,sha1:hex::encode(Sha1::digest(&delta)),sha256:hash.clone(),chunks:vec![Chunk{sha256:hash,size:delta.len() as u64}]};
        let started=Instant::now();
        let progress=Arc::new(TransferProgress::new(file.size,Arc::new(|_|{})));
        transport::upload_files(&client,samples.path(),&id,&[(FileGroup::Pack,file.clone())],HashSet::new(),&control,&progress).await?;
        manifest.content.pack_files.push(file.clone());
        manifest.revision=2;
        client.publish(&manifest).await?;
        phase(&mut times,"delta_upload_commit",started);
        let location=client.chunk_location(&id,&file.chunks[0]).await?;
        transport::download(client.chunk_request(network::client(),&location),&location,&samples.path().join("delta-check")).await?;
        emit(serde_json::json!({"phase":"benchmark","label":label,"probe_id":id,"bytes":total,"files":files.len(),"chunks":chunks.len(),"initial_seconds":initial_seconds,"times":times,"retries":retries.load(std::sync::atomic::Ordering::Relaxed),"read_samples_verified":sample_chunks.len()+1,"source_unchanged":true,"client_transfers":slots,"payload_bytes":client::PAYLOAD,"debug_client":cfg!(debug_assertions)}));
        Ok::<_,String>(())
    }).await.map_err(|_|"Publication measurement timed out".to_owned()).and_then(|v|v);
    // More than 1,024 objects require multiple bounded cleanup passes.
    for _ in 0..3 {
        client.unpublish(&id).await?;
    }
    emit(serde_json::json!({"phase":"retired","probe_id":id,"probe_ok":result.is_ok()}));
    result
}
