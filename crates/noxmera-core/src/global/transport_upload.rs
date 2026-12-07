use super::super::client::{BatchPart, DownloadLocation, HEADER, MAX_UPLOAD_SLOTS, PARTS, PAYLOAD};
use super::*;
#[cfg(test)]
#[path = "upload_tests.rs"]
mod upload_tests;

struct UploadPool {
    client: Client,
    id: String,
    control: DownloadControl,
    progress: Arc<TransferProgress>,
    limit: usize,
    jobs: tokio::task::JoinSet<Result<(), String>>,
}
impl UploadPool {
    fn new(
        client: &Client,
        id: &str,
        control: &DownloadControl,
        progress: &Arc<TransferProgress>,
        limit: usize,
    ) -> Self {
        Self {
            client: client.clone(),
            id: id.into(),
            control: control.clone(),
            progress: progress.clone(),
            limit: limit.clamp(1, MAX_UPLOAD_SLOTS),
            jobs: Default::default(),
        }
    }
    async fn enqueue(&mut self, payload: Vec<u8>, parts: Vec<BatchPart>) -> Result<(), String> {
        self.control.check()?;
        let client = self.client.clone();
        let id = self.id.clone();
        let control = self.control.clone();
        let progress = self.progress.clone();
        let bytes = payload.len() as u64;
        // One label for the whole phase: starts and completions of parallel
        // batches interleave, and alternating texts flickered in the UI.
        let label = format!("Uploading Global content | {} at once", self.limit);
        progress.report(0, label.clone());
        self.jobs.spawn(async move {
            client
                .upload_batch(&id, payload, &parts, &control, &|seconds| {
                    progress.report(0, format!("Global busy; retrying in {seconds} seconds"))
                })
                .await?;
            progress.report(bytes, label);
            Ok(())
        });
        // Wait before allocating the next payload: at most `limit` 4 MiB buffers.
        if self.jobs.len() >= self.limit {
            self.complete_one().await?;
        }
        self.control.check()
    }
    async fn complete_one(&mut self) -> Result<(), String> {
        let result = tokio::select! {biased;_=self.control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),result=self.jobs.join_next()=>result};
        result
            .ok_or("Missing Global upload worker")?
            .map_err(|_| "Global upload worker failed".to_owned())?
    }
    async fn finish(&mut self) -> Result<(), String> {
        while !self.jobs.is_empty() {
            self.complete_one().await?;
        }
        self.control.check()
    }
}

pub(super) async fn upload_files(
    client: &Client,
    root: &Path,
    id: &str,
    files: &[(FileGroup, ModFile)],
    known: HashSet<String>,
    control: &DownloadControl,
    progress: &Arc<TransferProgress>,
) -> Result<(), String> {
    let limit = client.parallel_uploads(id).await?;
    upload_with_pool(
        root,
        files,
        known,
        UploadPool::new(client, id, control, progress, limit),
    )
    .await
}
async fn upload_with_pool(
    root: &Path,
    files: &[(FileGroup, ModFile)],
    mut known: HashSet<String>,
    mut pool: UploadPool,
) -> Result<(), String> {
    let confirmed = known.clone();
    let mut deferred_reuse = 0u64;
    let mut payload = Vec::with_capacity(PAYLOAD + HEADER + 4);
    let mut parts = vec![];
    for (group, file) in files {
        pool.control.check()?;
        // Unchecked removals keep the remote file, even when it no longer exists locally.
        if file
            .chunks
            .iter()
            .all(|chunk| known.contains(&chunk.sha256))
        {
            for chunk in &file.chunks {
                if confirmed.contains(&chunk.sha256) {
                    pool.progress
                        .report(chunk.size, format!("Reusing {}", file.name));
                } else {
                    deferred_reuse += chunk.size;
                }
            }
            continue;
        }
        let directory = match group {
            FileGroup::Pack => root.to_owned(),
            FileGroup::Mods => safe_relative(root, "mods")?,
            FileGroup::Resources => safe_relative(root, "resourcepacks")?,
        };
        let path = safe_relative(&directory, &file.name)?;
        let mut input = tokio::fs::File::open(path)
            .await
            .map_err(|e| e.to_string())?;
        for chunk in &file.chunks {
            pool.control.check()?;
            if known.contains(&chunk.sha256) {
                input
                    .seek(SeekFrom::Current(chunk.size as i64))
                    .await
                    .map_err(|e| e.to_string())?;
                if confirmed.contains(&chunk.sha256) {
                    pool.progress
                        .report(chunk.size, format!("Reusing {}", file.name));
                } else {
                    deferred_reuse += chunk.size;
                }
                continue;
            }
            if parts.len() == PARTS || payload.len() + chunk.size as usize > PAYLOAD {
                pool.enqueue(std::mem::take(&mut payload), std::mem::take(&mut parts))
                    .await?;
                payload = Vec::with_capacity(PAYLOAD + HEADER + 4);
            }
            let start = payload.len();
            payload.resize(start + chunk.size as usize, 0);
            input
                .read_exact(&mut payload[start..])
                .await
                .map_err(|_| "Local file changed during Global upload")?;
            if hex::encode(Sha256::digest(&payload[start..])) != chunk.sha256 {
                return Err("Local file changed during Global upload".into());
            }
            parts.push(BatchPart {
                sha256: chunk.sha256.clone(),
                size: chunk.size,
            });
            known.insert(chunk.sha256.clone());
        }
        if input.read_u8().await.is_ok() {
            return Err("Local file changed during Global upload".into());
        }
    }
    if !parts.is_empty() {
        pool.enqueue(payload, parts).await?;
    }
    pool.finish().await?;
    if deferred_reuse > 0 {
        pool.progress
            .report(deferred_reuse, "Reused verified Global content".into());
    }
    Ok(())
}

pub(super) async fn download(
    request: reqwest::RequestBuilder,
    location: &DownloadLocation,
    dest: &Path,
) -> Result<(), String> {
    let request = request.header("Accept-Encoding", "identity");
    let request = if let Some(range) = &location.range {
        request.header(
            "Range",
            format!(
                "bytes={}-{}",
                range.offset,
                range.offset + location.size - 1
            ),
        )
    } else {
        request
    };
    let mut response = request
        .send()
        .await
        .map_err(|_| "Could not download Global content")?;
    if let Some(range) = &location.range {
        let expected = format!(
            "bytes {}-{}/{}",
            range.offset,
            range.offset + location.size - 1,
            range.total
        );
        if response.status() != reqwest::StatusCode::PARTIAL_CONTENT
            || response
                .headers()
                .get("Content-Range")
                .and_then(|v| v.to_str().ok())
                != Some(expected.as_str())
        {
            return Err("Global storage returned an invalid byte range".into());
        }
    } else if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "Global storage returned HTTP {}",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|size| size > location.size)
    {
        return Err("Global content response is too large".into());
    }
    let parent = dest.parent().ok_or("Invalid Global cache path")?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|e| e.to_string())?;
    let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut output = tokio::fs::File::from_std(temporary.reopen().map_err(|e| e.to_string())?);
    let mut length = 0u64;
    let mut digest = Sha256::new();
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(|_| "Global range download failed")?
    {
        length += bytes.len() as u64;
        if length > location.size {
            return Err("Global range download is too large".into());
        }
        digest.update(&bytes);
        output.write_all(&bytes).await.map_err(|e| e.to_string())?;
    }
    if length != location.size || hex::encode(digest.finalize()) != location.sha256 {
        return Err("Global range integrity check failed".into());
    }
    output.flush().await.map_err(|e| e.to_string())?;
    output.sync_all().await.map_err(|e| e.to_string())?;
    drop(output);
    temporary.persist(dest).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn invalid_ranges_or_corrupt_data_preserve_existing_cache_and_remove_temporaries() {
        for (status, range, body) in [
            (200, "bytes 2-3/6", "abcdef"),
            (206, "bytes 0-1/6", "ab"),
            (206, "bytes 2-3/6", "xx"),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let task = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut header = vec![];
                while !header.ends_with(b"\r\n\r\n") {
                    header.push(socket.read_u8().await.unwrap());
                }
                let header = String::from_utf8(header).unwrap().to_lowercase();
                assert!(header.contains("range: bytes=2-3"));
                assert!(!header.contains("authorization:"));
                let response = format!(
                    "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nContent-Range: {range}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            });
            let root = tempfile::tempdir().unwrap();
            let dest = root.path().join("cached.bin");
            fs::write(&dest, b"previous").unwrap();
            let location: DownloadLocation = serde_json::from_value(serde_json::json!({"url":url,"size":2,"sha256":hex::encode(Sha256::digest(b"ab")),"range":{"offset":2,"total":6}})).unwrap();
            assert!(
                download(network::client().get(&location.url), &location, &dest)
                    .await
                    .is_err()
            );
            task.await.unwrap();
            assert_eq!(fs::read(&dest).unwrap(), b"previous");
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        }
    }
}
