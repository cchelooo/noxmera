//! Explicit production probe. Creates and retires only its own temporary instance.
use super::*;
use sha2::{Digest, Sha256};

#[tokio::test]
#[ignore = "Production upload probe; requires NOXMERA_GLOBAL_UPLOAD_PROBE=1 and active Minecraft login"]
async fn live_grouped_upload_and_range_download() -> Result<(), String> {
    if std::env::var("NOXMERA_GLOBAL_UPLOAD_PROBE").as_deref() != Ok("1") {
        return Err("Set NOXMERA_GLOBAL_UPLOAD_PROBE=1 explicitly".into());
    }
    let scaled = std::env::var("NOXMERA_GLOBAL_UPLOAD_PROBE_SCALE").as_deref() == Ok("1");
    let small_files: usize = if scaled { 1700 } else { 32 };
    let large_groups: usize = if scaled { 256 } else { 1 };
    let store = InstanceStore::new(LauncherPaths::discover().map_err(str::to_owned)?);
    if ServiceSettings::load(&store)?
        .endpoint
        .trim_end_matches('/')
        != "https://noxmera-global.noxmera-launcher.workers.dev"
    {
        return Err("Unexpected production service".into());
    }
    let client = Client::connect(&store).await?;
    if client.status().await?.publisher_uuid != client.identity.uuid {
        return Err("Probe requires the original service owner".into());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "Invalid clock")?
        .as_nanos();
    let mut manifest = Manifest {
        schema: SCHEMA,
        instance_id: "0".repeat(32),
        revision: 1,
        name: format!("Noxmera transfer probe {stamp:x}"),
        minecraft: "1.21.1".into(),
        loader: None,
        loader_version: None,
        mods: vec![],
        content: Default::default(),
    };
    let access = client.create(&manifest).await?;
    let id = access.instance_id;
    manifest.instance_id = id.clone();
    println!("{}", serde_json::json!({"phase":"created","probe_id":id}));
    let result = tokio::time::timeout(std::time::Duration::from_secs(if scaled {1800} else {150}), async {
        if !client.transfer_supported(&id).await? {
            return Err("Grouped transport is not active".into());
        }
        if client.create(&manifest).await?.instance_id != id {
            return Err("Pending probe was not resumed".into());
        }
        let mut all = vec![];
        for (large, group) in (0..small_files.div_ceil(32)).map(|group|(false,group)).chain((0..large_groups).map(|group|(true,group))) {
            let count = if large { 1 } else { (small_files-group*32).min(32) };
            let size = if large { CHUNK_BYTES as usize } else { 1024 };
            let mut payload = Vec::with_capacity(count * size + client::HEADER + 4);
            let mut parts = vec![];
            let mut sha1 = sha1::Sha1::new();
            let mut sha256 = Sha256::new();
            for index in 0..count {
                let start = payload.len();
                let serial=if large {group*4+index+small_files}else{group*32+index};
                payload.resize(start + size, (serial%256) as u8);
                payload[start..start+8].copy_from_slice(&(serial as u64).to_le_bytes());
                let bytes = &payload[start..];
                let hash = hex::encode(Sha256::digest(bytes));
                parts.push(client::BatchPart {
                    sha256: hash.clone(),
                    size: size as u64,
                });
                all.push(Chunk {
                    sha256: hash.clone(),
                    size: size as u64,
                });
                if large {
                    sha1.update(bytes);
                    sha256.update(bytes);
                } else {
                    manifest.content.pack_files.push(ModFile {
                        name: format!("config/probe-{serial}.txt"),
                        size: size as u64,
                        sha1: hex::encode(sha1::Sha1::digest(bytes)),
                        sha256: hash.clone(),
                        chunks: vec![Chunk {
                            sha256: hash,
                            size: size as u64,
                        }],
                    });
                }
            }
            if large {
                manifest.content.pack_files.push(ModFile {
                    name: format!("config/probe-large-{group}.bin"),
                    size: payload.len() as u64,
                    sha1: hex::encode(sha1.finalize()),
                    sha256: hex::encode(sha256.finalize()),
                    chunks: all[all.len()-count..].to_vec(),
                });
            }
            println!(
                "{}",
                serde_json::json!({"phase":"uploading","bytes":payload.len(),"parts":parts.len()})
            );
            client
                .upload_batch(
                    &id,
                    payload,
                    &parts,
                    &DownloadControl::default(),
                    &|seconds| {
                        println!("{}", serde_json::json!({"phase":"retry","seconds":seconds}))
                    },
                )
                .await?;
            println!("{}", serde_json::json!({"phase":"stored","large":large,"group":group}));
        }
        if client.present_chunks(&id, &all).await?.len() != small_files+large_groups {
            return Err("Verified chunk presence did not match".into());
        }
        client.publish(&manifest).await?;
        println!(
            "{}",
            serde_json::json!({"phase":"published","files":manifest.content.pack_files.len()})
        );
        for chunk in [&all[0], all.last().ok_or("Missing probe chunks")?] {
            let location = client.chunk_location(&id, chunk).await?;
            let request=client.chunk_request(crate::network::client(),&location).header("Accept-Encoding","identity");
            let (request,status,range_header)=if let Some(range)=&location.range {
                let end=range.offset+chunk.size-1;
                (request.header("Range",format!("bytes={}-{}",range.offset,end)),206,Some(format!("bytes {}-{}/{}",range.offset,end,range.total)))
            }else{(request,200,None)};
            let response = request
                .send()
                .await
                .map_err(|_| "Range request failed")?;
            if response.status() != status
                || response
                    .headers()
                    .get("Content-Range")
                    .and_then(|v| v.to_str().ok())
                    != range_header.as_deref()
            {
                return Err("Production storage did not honor exact ranges".into());
            }
            let bytes = response.bytes().await.map_err(|_| "Range body failed")?;
            if bytes.len() as u64 != chunk.size
                || hex::encode(Sha256::digest(&bytes)) != chunk.sha256
            {
                return Err("Production range integrity check failed".into());
            }
            println!(
                "{}",
                serde_json::json!({"phase":"download_verified","bytes":bytes.len()})
            );
        }
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "Production upload probe timed out".to_owned())
    .and_then(|value| value);
    let cleanup = client.unpublish(&id).await;
    println!(
        "{}",
        serde_json::json!({"phase":"retired","probe_id":id,"acknowledged":cleanup.is_ok(),"probe_ok":result.is_ok()})
    );
    cleanup?;
    result
}
