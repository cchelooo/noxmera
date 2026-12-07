use super::*;
use crate::global::{
    Manifest, SCHEMA,
    tests::{server_storage, store},
};

fn sample(root: &Path) -> Vec<(FileGroup, ModFile)> {
    fs::create_dir_all(root.join("config")).unwrap();
    let mut files = vec![];
    for index in 0..4 {
        let bytes = vec![index + 1; PAYLOAD];
        let hash = hex::encode(Sha256::digest(&bytes));
        let name = format!("config/sample-{index}.bin");
        fs::write(root.join(&name), &bytes).unwrap();
        files.push((
            FileGroup::Pack,
            ModFile {
                name,
                size: bytes.len() as u64,
                sha1: hex::encode(Sha1::digest(&bytes)),
                sha256: hash.clone(),
                chunks: vec![Chunk {
                    sha256: hash,
                    size: bytes.len() as u64,
                }],
            },
        ));
    }
    let mut repeated = files[0].1.clone();
    repeated.name = "config/repeated.bin".into();
    fs::copy(root.join(&files[0].1.name), root.join(&repeated.name)).unwrap();
    files.push((FileGroup::Pack, repeated));
    files
}
fn manifest(name: &str) -> Manifest {
    Manifest {
        schema: SCHEMA,
        instance_id: "0".repeat(32),
        revision: 1,
        name: name.into(),
        minecraft: "1.21.1".into(),
        loader: None,
        loader_version: None,
        mods: vec![],
        content: Default::default(),
    }
}
async fn stats(endpoint: &str) -> serde_json::Value {
    reqwest::get(format!("{endpoint}test/stats"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}
fn observed(total: u64) -> (Arc<TransferProgress>, Arc<std::sync::Mutex<Vec<u64>>>) {
    let samples = Arc::new(std::sync::Mutex::new(vec![]));
    let record = samples.clone();
    (
        Arc::new(TransferProgress::new(
            total,
            Arc::new(move |event| {
                if let Some((done, _)) = event.bytes {
                    record.lock().unwrap().push(done);
                }
            }),
        )),
        samples,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated HTTP/Worker upload pipeline; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn bounded_pipeline_overlaps_two_batches_and_falls_back_to_one() {
    let (_server, fixture) = server_storage(true);
    let (_account, _, client) = store(&fixture, 0).await;
    let root = tempfile::tempdir().unwrap();
    let files = sample(root.path());
    let total = files.iter().map(|(_, file)| file.size).sum();
    for (slots, missing, name) in [
        (2, false, "Parallel"),
        // The sample overlaps at most three stored batches (one is duplicate
        // content): three slots shows the cap above two, two slots bounds it.
        (3, false, "Three slots"),
        (1, true, "Legacy serial"),
    ] {
        reqwest::get(format!(
            "{}test/parallel?slots={slots}&delay=150&missing={}",
            fixture.endpoint,
            usize::from(missing)
        ))
        .await
        .unwrap();
        let id = client.create(&manifest(name)).await.unwrap().instance_id;
        let (progress, samples) = observed(total);
        upload_files(
            &client,
            root.path(),
            &id,
            &files,
            HashSet::new(),
            &DownloadControl::default(),
            &progress,
        )
        .await
        .unwrap();
        let result = stats(&fixture.endpoint).await;
        assert_eq!(result["peak_batches"], slots);
        assert_eq!(result["uploads"], 4, "Duplicate content uploads only once");
        let samples = samples.lock().unwrap();
        assert_eq!(samples.last(), Some(&total));
        assert!(samples.windows(2).all(|pair| pair[0] <= pair[1]));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated HTTP/Worker upload cancellation; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn cancellation_drops_both_uploads_and_never_completes_publication() {
    let (_server, fixture) = server_storage(true);
    let (_account, _, client) = store(&fixture, 0).await;
    reqwest::get(format!(
        "{}test/parallel?slots=2&delay=1000",
        fixture.endpoint
    ))
    .await
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let files = sample(root.path());
    let id = client
        .create(&manifest("Cancelled pipeline"))
        .await
        .unwrap()
        .instance_id;
    let (progress, samples) = observed(files.iter().map(|(_, file)| file.size).sum());
    let control = DownloadControl::default();
    let future = upload_files(
        &client,
        root.path(),
        &id,
        &files,
        HashSet::new(),
        &control,
        &progress,
    );
    let cancel = async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if stats(&fixture.endpoint).await["active_batches"] == 2 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Two uploads must overlap before cancellation");
        control.abort();
    };
    let (result, _) = tokio::join!(future, cancel);
    assert_eq!(result.unwrap_err(), crate::mod_catalog::DOWNLOAD_ABORTED);
    let before = samples.lock().unwrap().clone();
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert_eq!(
        *samples.lock().unwrap(),
        before,
        "Aborted workers must stop progress callbacks"
    );
    assert!(client.details(&id).await.is_err());
    assert_eq!(stats(&fixture.endpoint).await["peak_batches"], 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "production benchmark; requires NOXMERA_GLOBAL_PARALLEL_PROBE=1 and owner login"]
async fn live_serial_parallel_comparison() -> Result<(), String> {
    use crate::{LauncherPaths, global::ServiceSettings};
    if std::env::var("NOXMERA_GLOBAL_PARALLEL_PROBE").as_deref() != Ok("1") {
        return Err("Set NOXMERA_GLOBAL_PARALLEL_PROBE=1 explicitly".into());
    }
    let store = InstanceStore::new(LauncherPaths::discover().map_err(str::to_owned)?);
    if ServiceSettings::load(&store)?
        .endpoint
        .trim_end_matches('/')
        != "https://noxmera-global.noxmera-launcher.workers.dev"
    {
        return Err("Unexpected service".into());
    }
    let client = Client::connect(&store).await?;
    if client.status().await?.publisher_uuid != client.identity.uuid {
        return Err("Requires the original owner".into());
    }
    let root = tempfile::tempdir().map_err(|e| e.to_string())?;
    fs::create_dir(root.path().join("config")).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let mut files = vec![];
    for index in 0..288usize {
        let size = if index < 32 { PAYLOAD } else { 1024 };
        let mut bytes = vec![(index % 256) as u8; size];
        bytes[..8].copy_from_slice(&(index as u64).to_le_bytes());
        let hash = hex::encode(Sha256::digest(&bytes));
        let name = format!("config/benchmark-{index}.bin");
        fs::write(root.path().join(&name), &bytes).map_err(|e| e.to_string())?;
        files.push((
            FileGroup::Pack,
            ModFile {
                name,
                size: size as u64,
                sha1: hex::encode(Sha1::digest(&bytes)),
                sha256: hash.clone(),
                chunks: vec![Chunk {
                    sha256: hash,
                    size: size as u64,
                }],
            },
        ));
    }
    let total = files.iter().map(|(_, file)| file.size).sum::<u64>();
    for slots in [1, 2] {
        let mut manifest = manifest(&format!("Noxmera parallel probe {stamp:x} slots{slots}"));
        let id = client.create(&manifest).await?.instance_id;
        manifest.instance_id = id.clone();
        println!(
            "{}",
            serde_json::json!({"phase":"created","slots":slots,"probe_id":id})
        );
        let result = tokio::time::timeout(std::time::Duration::from_secs(600), async {
            if client.parallel_uploads(&id).await? != 2 {
                return Err("Two slots are not enabled on the service".to_owned());
            }
            let (progress, samples) = observed(total);
            let control = DownloadControl::default();
            let start = std::time::Instant::now();
            upload_with_pool(root.path(), &files, HashSet::new(),
                UploadPool::new(&client,&id,&control,&progress,slots)).await?;
            let elapsed = start.elapsed().as_secs_f64();
            if samples.lock().unwrap().last().copied() != Some(total) {
                return Err("Progress did not finish".into());
            }
            manifest.content.pack_files = files.iter().map(|(_,file)|file.clone()).collect();
            client.publish(&manifest).await?;
            for (_,file) in [files.first().unwrap(),files.last().unwrap()] {
                let chunk=&file.chunks[0];
                let location=client.chunk_location(&id,chunk).await?;
                let response=client.chunk_request(crate::network::client(),&location)
                    .send().await.map_err(|e|e.to_string())?;
                if response.status()!=200 {return Err("Probe download failed".into());}
                let bytes=response.bytes().await.map_err(|e|e.to_string())?;
                if bytes.len() as u64 != chunk.size || hex::encode(Sha256::digest(&bytes))!=chunk.sha256 {
                    return Err("Probe download hash mismatch".into());
                }
            }
            println!("{}",serde_json::json!({"phase":"benchmark","slots":slots,"bytes":total,
                "files":files.len(),"upload_seconds":elapsed,"mib_per_second":total as f64/1048576.0/elapsed,
                "published_and_read_verified":true}));
            Ok::<_,String>(())
        }).await.map_err(|_|"Production benchmark timed out".to_owned()).and_then(|v|v);
        let cleanup = client.unpublish(&id).await;
        println!(
            "{}",
            serde_json::json!({"phase":"retired","probe_id":id,"acknowledged":cleanup.is_ok(),"probe_ok":result.is_ok()})
        );
        cleanup?;
        result?;
    }
    Ok(())
}
