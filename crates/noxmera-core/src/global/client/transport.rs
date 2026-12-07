use super::*;
use crate::mod_catalog::DownloadControl;
#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
pub(crate) const PAYLOAD: usize = 4 * 1024 * 1024;
pub(crate) const PARTS: usize = 32;
pub(crate) const HEADER: usize = 16 * 1024;
/// Upper bound for concurrent transfers; each holds one payload buffer, so the
/// client never keeps more than this many 4 MiB frames alive. Matches the Worker.
pub(crate) const MAX_UPLOAD_SLOTS: usize = 8;
/// Hashes per presence question; matches the Worker's `PRESENT_HASHES`.
pub(crate) const PRESENT_HASHES: usize = 2048;
/// Batched follower downloads; match the Worker's `DOWNLOAD_PARTS`/`DOWNLOAD_BYTES`.
pub(crate) const DOWNLOAD_PARTS: usize = 64;
pub(crate) const DOWNLOAD_BYTES: u64 = 16 * 1024 * 1024;
/// Batches in flight; each buffers at most one 4 MiB chunk.
pub(crate) const DOWNLOAD_SLOTS: usize = 8;
#[derive(Clone, Serialize)]
pub(crate) struct BatchPart {
    pub sha256: String,
    pub size: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ByteRange {
    pub offset: u64,
    pub total: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadLocation {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub range: Option<ByteRange>,
    #[serde(skip)]
    pub authenticated: bool,
}

impl Client {
    pub(crate) async fn parallel_uploads(&self, id: &str) -> Result<usize, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Settings {
            parallel_uploads: usize,
        }
        let value = self
            .optional_get::<Settings>(&format!("instances/{id}/transfer-settings"))
            .await?;
        let slots = value.map_or(1, |settings| settings.parallel_uploads);
        if !(1..=MAX_UPLOAD_SLOTS).contains(&slots) {
            return Err("Invalid Global upload concurrency".into());
        }
        Ok(slots)
    }
    pub(crate) async fn transfer_supported(&self, id: &str) -> Result<bool, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Feature {
            enabled: bool,
        }
        Ok(self
            .optional_get::<Feature>(&format!("instances/{id}/transfer-capabilities"))
            .await?
            .is_some_and(|f| f.enabled))
    }
    pub(crate) async fn present_chunks(
        &self,
        id: &str,
        chunks: &[Chunk],
    ) -> Result<std::collections::HashSet<String>, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored {
            chunks: Vec<Chunk>,
        }
        use futures::{FutureExt, StreamExt, TryStreamExt, stream};
        let mut expected = std::collections::HashMap::new();
        for chunk in chunks {
            expected.entry(chunk.sha256.as_str()).or_insert(chunk.size);
        }
        // Large groups, a few in flight: a 5,800-chunk pack asks 3 questions at once.
        // Owned bodies and boxed futures keep callers' spawned futures `Send`.
        let unique: Vec<_> = expected.keys().copied().collect();
        let bodies: Vec<_> = unique
            .chunks(PRESENT_HASHES)
            .map(|group| serde_json::json!({ "hashes": group }))
            .collect();
        let path = format!("instances/{id}/chunks-present");
        let answers: Vec<Stored> = stream::iter(bodies)
            .map(|body| {
                let path = path.clone();
                async move { self.api::<Stored>(Method::POST, &path, Some(body)).await }.boxed()
            })
            .buffer_unordered(4)
            .try_collect()
            .await?;
        let mut known = std::collections::HashSet::new();
        for chunk in answers.into_iter().flat_map(|answer| answer.chunks) {
            if expected.get(chunk.sha256.as_str()) != Some(&chunk.size)
                || !known.insert(chunk.sha256)
            {
                return Err("Stored chunk size or hash does not match".into());
            }
        }
        Ok(known)
    }
    pub(crate) async fn upload_batch(
        &self,
        id: &str,
        mut payload: Vec<u8>,
        parts: &[BatchPart],
        control: &DownloadControl,
        waiting: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<(), String> {
        let header = serde_json::to_vec(parts).map_err(|_| "Invalid transfer header")?;
        if payload.is_empty()
            || payload.len() > PAYLOAD
            || parts.is_empty()
            || parts.len() > PARTS
            || header.len() > HEADER
        {
            return Err("Invalid Global transfer size".into());
        }
        payload.extend_from_slice(&header);
        payload.extend_from_slice(&(header.len() as u32).to_le_bytes());
        let request = self
            .http
            .post(
                self.endpoint
                    .join(&format!("v1/instances/{id}/chunk-batches"))
                    .map_err(|_| "Invalid Global path")?,
            )
            .bearer_auth(&*self.token)
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", payload.len())
            .body(payload);
        self.upload_request(request, control, waiting).await
    }
    pub(crate) async fn upload_retry(
        &self,
        id: &str,
        hash: &str,
        bytes: Vec<u8>,
        control: &DownloadControl,
        waiting: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<(), String> {
        let request = self
            .http
            .put(
                self.endpoint
                    .join(&format!("v1/instances/{id}/chunks/{hash}"))
                    .map_err(|_| "Invalid Global path")?,
            )
            .bearer_auth(&*self.token)
            .header("Content-Type", "application/octet-stream")
            .body(bytes);
        self.upload_request(request, control, waiting).await
    }
    async fn upload_request(
        &self,
        request: reqwest::RequestBuilder,
        control: &DownloadControl,
        waiting: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<(), String> {
        for attempt in 0..8u32 {
            control.check()?;
            let copy = request
                .try_clone()
                .ok_or("Global transfer cannot be retried")?;
            let result = tokio::select! {biased;_=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),value=network::response_with_status(copy,LIMIT)=>value};
            let (status, bytes) = match result {
                Ok(value) => value,
                Err(_) if attempt < 5 => {
                    let delay = 2u64 << attempt;
                    waiting(delay);
                    tokio::select! {biased;_=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),_=tokio::time::sleep(Duration::from_secs(delay))=>{}}
                    continue;
                }
                Err(_) => {
                    return Err(
                        "Could not connect to Global; retry publishing to resume verified uploads"
                            .into(),
                    );
                }
            };
            if status.is_success() {
                let response: serde_json::Value = decode_response(status, &bytes)?;
                if response["stored"] != true {
                    return Err("Global transfer was not stored".into());
                }
                return Ok(());
            }
            let error = decode_response::<serde_json::Value>(status, &bytes).unwrap_err();
            if attempt == 7
                || attempt >= 5 && status.as_u16() != 429
                || !matches!(status.as_u16(), 429 | 502 | 503 | 504)
            {
                return Err(error);
            }
            let specified = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v["retry_after"].as_u64());
            // Authentication/permission failures are not a transient storage outage.
            if status.as_u16() == 503 && specified.is_none() && error.contains("permissions") {
                return Err(error);
            }
            let delay = specified
                .unwrap_or(if status.as_u16() == 429 {
                    60
                } else {
                    2u64 << attempt
                })
                .max(if status.as_u16() == 429 {
                    2u64 << attempt
                } else {
                    1
                });
            if delay > 3600 {
                return Err(format!(
                    "GitHub upload quota is paused for {delay} seconds; retry publishing later to resume"
                ));
            }
            waiting(delay);
            tokio::select! {biased;_=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),_=tokio::time::sleep(Duration::from_secs(delay))=>{}}
        }
        Err("Global transfer retry limit reached".into())
    }
    pub(crate) async fn chunk_location(
        &self,
        id: &str,
        chunk: &Chunk,
    ) -> Result<DownloadLocation, String> {
        let Some(value) = self
            .optional_get::<DownloadLocation>(&format!(
                "instances/{id}/chunk-locations/{}",
                chunk.sha256
            ))
            .await?
        else {
            return Ok(DownloadLocation {
                url: self.chunk_url(id, chunk).await?,
                size: chunk.size,
                sha256: chunk.sha256.clone(),
                range: None,
                authenticated: false,
            });
        };
        if value.size != chunk.size || value.sha256 != chunk.sha256 {
            return Err("Invalid Global chunk location".into());
        }
        let url: Url = value
            .url
            .parse()
            .map_err(|_| "Invalid Global storage URL")?;
        let service = self
            .endpoint
            .join(&format!("v1/instances/{id}/chunk-data/{}", chunk.sha256))
            .map_err(|_| "Invalid Global content path")?;
        if url == service {
            if value.range.is_some() {
                return Err("Invalid Global authenticated range".into());
            }
            return Ok(DownloadLocation {
                authenticated: true,
                ..value
            });
        }
        let asset = url
            .path()
            .rsplit('/')
            .next()
            .and_then(|file| file.strip_suffix(".bin"))
            .ok_or("Invalid Global storage asset")?;
        validate_hex(asset, 64)?;
        let expected = format!("/releases/download/noxmera-global-{id}/{asset}.bin");
        if url.scheme() != "https"
            || url.host_str() != Some("github.com")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.path().ends_with(&expected)
        {
            return Err("Global download is outside its GitHub release".into());
        }
        if let Some(range) = &value.range {
            // Read bundles created before the CPU budget adjustment as well.
            if range.total > 16 * 1024 * 1024
                || range
                    .offset
                    .checked_add(chunk.size)
                    .is_none_or(|end| end > range.total)
            {
                return Err("Invalid Global byte range".into());
            }
        } else if asset != chunk.sha256 {
            return Err("Invalid Global storage hash".into());
        }
        #[cfg(test)]
        let value = if let Some(base) = &self.downloads {
            DownloadLocation {
                url: format!("{base}/download/{asset}"),
                ..value
            }
        } else {
            value
        };
        Ok(value)
    }
    /// One streamed request for many published chunks (Worker `chunk-batch`).
    /// Each part is hashed and handed to `save` as soon as it is complete, so
    /// at most one chunk is buffered. Returns hashes the service did not stream;
    /// callers fetch those individually.
    pub(crate) async fn download_batch<'a, F>(
        &self,
        id: &str,
        chunks: &[Chunk],
        control: &DownloadControl,
        mut save: F,
    ) -> Result<Vec<String>, String>
    where
        F: FnMut(Chunk, Vec<u8>) -> futures::future::BoxFuture<'a, Result<(), String>>,
    {
        use sha2::{Digest, Sha256};
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Header {
            parts: Vec<Chunk>,
            missing: Vec<String>,
        }
        if chunks.is_empty() || chunks.len() > DOWNLOAD_PARTS {
            return Err("Invalid Global download batch".into());
        }
        let requested: std::collections::HashMap<&str, u64> = chunks
            .iter()
            .map(|chunk| (chunk.sha256.as_str(), chunk.size))
            .collect();
        let url = self
            .endpoint
            .join(&format!("v1/instances/{id}/chunk-batch"))
            .map_err(|_| "Invalid Global path")?;
        let request = self.http.post(url).bearer_auth(&*self.token).json(
            &serde_json::json!({ "hashes": chunks.iter().map(|c| &c.sha256).collect::<Vec<_>>() }),
        );
        let _slot = tokio::select! {biased;
            _=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
            slot=crate::network::transfer_slot()=>slot,
        };
        let mut response = tokio::select! {biased;
            _=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
            result=request.send()=>result.map_err(|_| "Could not connect to Global")?,
        };
        if !response.status().is_success() {
            return Err(format!(
                "Global download failed (HTTP {})",
                response.status().as_u16()
            ));
        }
        let limit = DOWNLOAD_BYTES + 64 * 1024 + 4;
        let mut pending: Vec<u8> = Vec::new();
        let mut received = 0u64;
        // Pulls network pieces until `pending` holds `wanted` bytes.
        macro_rules! fill {
            ($wanted:expr) => {
                while pending.len() < $wanted {
                    let piece = tokio::select! {biased;
                        _=control.cancelled()=>return Err(crate::mod_catalog::DOWNLOAD_ABORTED.into()),
                        piece=response.chunk()=>piece.map_err(|_| "Global download was interrupted")?,
                    };
                    let Some(piece) = piece else {
                        return Err("Global download ended early".into());
                    };
                    received += piece.len() as u64;
                    if received > limit {
                        return Err("Global download batch is too large".into());
                    }
                    pending.extend_from_slice(&piece);
                }
            };
        }
        fill!(4);
        let header_length = u32::from_le_bytes(pending[..4].try_into().unwrap()) as usize;
        if header_length == 0 || header_length > 64 * 1024 {
            return Err("Invalid Global download header".into());
        }
        fill!(4 + header_length);
        let header: Header = serde_json::from_slice(&pending[4..4 + header_length])
            .map_err(|_| "Invalid Global download header")?;
        pending.drain(..4 + header_length);
        let mut seen = std::collections::HashSet::new();
        for part in &header.parts {
            if requested.get(part.sha256.as_str()) != Some(&part.size)
                || part.size > CHUNK_BYTES
                || !seen.insert(part.sha256.clone())
            {
                return Err("Global download returned an unexpected chunk".into());
            }
        }
        for hash in &header.missing {
            if !requested.contains_key(hash.as_str()) || !seen.insert(hash.clone()) {
                return Err("Global download returned an unexpected chunk".into());
            }
        }
        if seen.len() != requested.len() {
            return Err("Global download skipped requested chunks".into());
        }
        for part in header.parts {
            let size = part.size as usize;
            fill!(size);
            let rest = pending.split_off(size);
            let bytes = std::mem::replace(&mut pending, rest);
            if hex::encode(Sha256::digest(&bytes)) != part.sha256 {
                return Err("Global chunk integrity check failed".into());
            }
            save(part, bytes).await?;
        }
        if !pending.is_empty() || response.chunk().await.ok().flatten().is_some() {
            return Err("Global download returned extra data".into());
        }
        Ok(header.missing)
    }
    pub(crate) fn chunk_request(
        &self,
        http: &reqwest::Client,
        location: &DownloadLocation,
    ) -> reqwest::RequestBuilder {
        if location.authenticated {
            self.http.get(&location.url).bearer_auth(&*self.token)
        } else {
            http.get(&location.url)
        }
    }
}
