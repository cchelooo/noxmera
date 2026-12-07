//! One file out of a ZIP on a CDN, read with byte ranges: the end of the archive
//! (its directory) and that file's bytes, never the whole pack. A pack small
//! enough, or a server that ignores ranges, is read whole within a limit.
use crate::network;
use std::io::Read;

/// Read in one request below this size: two ranges would not save anything.
const WHOLE: u64 = 1024 * 1024;
/// A server that ignores ranges may still send packs up to this size whole.
const FALLBACK: u64 = 16 * 1024 * 1024;
/// End-of-directory record (22 bytes) plus the longest comment it may carry.
const TAIL: u64 = 22 + 65_535;
/// Directory and manifest bounds (as when installing a pack).
const MAX_DIRECTORY: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;
pub(super) const MAX_MANIFEST: u64 = 8 * 1024 * 1024;

/// Where the archive's bytes come from.
pub(super) enum Source {
    Http {
        url: String,
        size: u64,
        /// The whole archive, once a server sent it instead of a range.
        whole: Option<Vec<u8>>,
        /// `url` already follows the CDN's redirects (see [`final_url`]).
        resolved: bool,
    },
    #[cfg(test)]
    Memory { bytes: Vec<u8>, read: u64 },
}

impl Source {
    fn size(&self) -> u64 {
        match self {
            Self::Http { size, whole, .. } => whole.as_ref().map_or(*size, |w| w.len() as u64),
            #[cfg(test)]
            Self::Memory { bytes, .. } => bytes.len() as u64,
        }
    }

    /// Bytes `start..end` of the archive.
    async fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, String> {
        let size = self.size();
        if start > end || end > size {
            return Err("El índice del modpack apunta fuera del archivo".into());
        }
        match self {
            #[cfg(test)]
            Self::Memory { bytes, read } => {
                *read += end - start;
                Ok(bytes[start as usize..end as usize].to_vec())
            }
            Self::Http {
                url,
                size,
                whole,
                resolved,
            } => {
                if whole.is_none() && *size <= WHOLE {
                    *whole = Some(download(url, *size, None).await?);
                }
                if let Some(whole) = whole {
                    return Ok(whole[start as usize..end as usize].to_vec());
                }
                if !*resolved {
                    *url = final_url(url).await?;
                    *resolved = true;
                }
                match download(url, *size, Some((start, end))).await {
                    Err(Partial::Ignored) if *size <= FALLBACK => {
                        let bytes = download(url, *size, None).await?;
                        let slice = bytes[start as usize..end as usize].to_vec();
                        *whole = Some(bytes);
                        Ok(slice)
                    }
                    Err(Partial::Ignored) => {
                        Err("El servidor no permite leer la lista de mods de este modpack".into())
                    }
                    Err(Partial::Failed(error)) => Err(error),
                    Ok(bytes) => Ok(bytes),
                }
            }
        }
    }
}

enum Partial {
    /// The server answered with the whole file instead of the range.
    Ignored,
    Failed(String),
}
impl From<String> for Partial {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}
impl From<Partial> for String {
    fn from(error: Partial) -> Self {
        match error {
            Partial::Ignored => "El servidor no respetó el rango pedido".into(),
            Partial::Failed(error) => error,
        }
    }
}

/// Where the CDN really serves the file. CurseForge's `edge.forgecdn.net` answers
/// a ranged request with 404 instead of its usual redirect to
/// `mediafilez.forgecdn.net`, so the redirect is followed once without a range.
/// The URL is never rebuilt; the destination must still be an official CDN.
async fn final_url(url: &str) -> Result<String, String> {
    let response = network::client()
        .head(url)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("El servidor respondió HTTP {status}"));
    }
    let target = response.url();
    let host = target.host_str().unwrap_or_default();
    if target.scheme() != "https"
        || !(host == "cdn.modrinth.com" || host.ends_with(".forgecdn.net"))
        || !target.username().is_empty()
        || target.password().is_some()
    {
        return Err("El archivo no procede del CDN oficial del proveedor".into());
    }
    Ok(target.to_string())
}

/// The file whole (`range` empty) or one range of it, checked against `size`.
async fn download(url: &str, size: u64, range: Option<(u64, u64)>) -> Result<Vec<u8>, Partial> {
    let mut request = network::client()
        .get(url)
        .timeout(std::time::Duration::from_secs(60));
    if let Some((start, end)) = range {
        if start == end {
            return Ok(Vec::new());
        }
        request = request.header(reqwest::header::RANGE, format!("bytes={start}-{}", end - 1));
    }
    let mut response = request.send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let expected = match range {
        Some((start, end)) => {
            if status == reqwest::StatusCode::OK {
                return Err(Partial::Ignored);
            }
            if status != reqwest::StatusCode::PARTIAL_CONTENT {
                return Err(format!("El servidor respondió HTTP {status}").into());
            }
            let answered = response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !answered.starts_with(&format!("bytes {start}-{}/", end - 1)) {
                return Err(Partial::Ignored);
            }
            end - start
        }
        None if !status.is_success() => {
            return Err(format!("El servidor respondió HTTP {status}").into());
        }
        None => size,
    };
    let mut bytes = Vec::with_capacity(expected.min(FALLBACK) as usize);
    while let Some(chunk) = network::next_chunk(&mut response).await? {
        if bytes.len() as u64 + chunk.len() as u64 > expected {
            return Err("El modpack no tiene el tamaño que indica el catálogo"
                .to_owned()
                .into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() as u64 != expected {
        return Err("El modpack no tiene el tamaño que indica el catálogo"
            .to_owned()
            .into());
    }
    Ok(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}
const INVALID: &str = "El modpack no es un ZIP válido";

/// Where the central directory is: (offset, size, entries).
fn directory(tail: &[u8], tail_start: u64) -> Result<(u64, u64, u64), String> {
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&at| u32_at(tail, at) == Some(0x0605_4b50))
        .ok_or(INVALID)?;
    let entries = u64::from(u16_at(tail, end + 10).ok_or(INVALID)?);
    let size = u64::from(u32_at(tail, end + 12).ok_or(INVALID)?);
    let offset = u64::from(u32_at(tail, end + 16).ok_or(INVALID)?);
    if offset != u64::from(u32::MAX) && size != u64::from(u32::MAX) && entries != 0xffff {
        return Ok((offset, size, entries));
    }
    // ZIP64: the locator just before the record points at the larger record.
    let locator = end.checked_sub(20).ok_or(INVALID)?;
    if u32_at(tail, locator) != Some(0x0706_4b50) {
        return Err(INVALID.into());
    }
    let record = u64_at(tail, locator + 8).ok_or(INVALID)?;
    let record = record
        .checked_sub(tail_start)
        .and_then(|at| usize::try_from(at).ok())
        .ok_or(INVALID)?;
    if u32_at(tail, record) != Some(0x0606_4b50) {
        return Err(INVALID.into());
    }
    Ok((
        u64_at(tail, record + 48).ok_or(INVALID)?,
        u64_at(tail, record + 40).ok_or(INVALID)?,
        u64_at(tail, record + 32).ok_or(INVALID)?,
    ))
}

pub(super) struct Entry {
    pub name: String,
    method: u16,
    flags: u16,
    compressed: u64,
    size: u64,
    local: u64,
}

/// The directory's entries, with ZIP64 sizes and offsets when present.
fn entries(directory: &[u8], count: u64) -> Result<Vec<Entry>, String> {
    if count > MAX_ENTRIES as u64 {
        return Err("El modpack contiene demasiadas entradas".into());
    }
    let mut entries = Vec::with_capacity(count as usize);
    let mut at = 0;
    while entries.len() < count as usize {
        if u32_at(directory, at) != Some(0x0201_4b50) {
            return Err(INVALID.into());
        }
        let flags = u16_at(directory, at + 8).ok_or(INVALID)?;
        let method = u16_at(directory, at + 10).ok_or(INVALID)?;
        let mut compressed = u64::from(u32_at(directory, at + 20).ok_or(INVALID)?);
        let mut size = u64::from(u32_at(directory, at + 24).ok_or(INVALID)?);
        let name_len = usize::from(u16_at(directory, at + 28).ok_or(INVALID)?);
        let extra_len = usize::from(u16_at(directory, at + 30).ok_or(INVALID)?);
        let comment_len = usize::from(u16_at(directory, at + 32).ok_or(INVALID)?);
        let mut local = u64::from(u32_at(directory, at + 42).ok_or(INVALID)?);
        let name = directory.get(at + 46..at + 46 + name_len).ok_or(INVALID)?;
        let name = String::from_utf8_lossy(name).replace('\\', "/");
        let extra = directory
            .get(at + 46 + name_len..at + 46 + name_len + extra_len)
            .ok_or(INVALID)?;
        // ZIP64 extra field: only the values saturated above, in this order.
        let mut field = 0;
        while field + 4 <= extra.len() {
            let id = u16_at(extra, field).ok_or(INVALID)?;
            let len = usize::from(u16_at(extra, field + 2).ok_or(INVALID)?);
            let data = extra.get(field + 4..field + 4 + len).ok_or(INVALID)?;
            if id == 1 {
                let mut values = data
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .copied()
                    .map(u64::from_le_bytes);
                for target in [&mut size, &mut compressed, &mut local] {
                    if *target == u64::from(u32::MAX) {
                        *target = values.next().ok_or(INVALID)?;
                    }
                }
            }
            field += 4 + len;
        }
        entries.push(Entry {
            name,
            method,
            flags,
            compressed,
            size,
            local,
        });
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

/// Every entry name of the archive and the content of `wanted` (≤ [`MAX_MANIFEST`]).
pub(super) async fn read(
    source: &mut Source,
    wanted: &str,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let size = source.size();
    let tail_start = size.saturating_sub(TAIL);
    let tail = source.range(tail_start, size).await?;
    let (offset, length, count) = directory(&tail, tail_start)?;
    if length > MAX_DIRECTORY {
        return Err("El índice del modpack es demasiado grande".into());
    }
    let end = offset.checked_add(length).ok_or(INVALID)?;
    let listing = if offset >= tail_start && end <= size {
        tail[(offset - tail_start) as usize..(end - tail_start) as usize].to_vec()
    } else {
        source.range(offset, end).await?
    };
    drop(tail);
    let entries = entries(&listing, count)?;
    drop(listing);
    let entry = entries
        .iter()
        .find(|entry| entry.name == wanted)
        .ok_or_else(|| format!("Falta {wanted}"))?;
    if entry.flags & 1 != 0 {
        return Err("El modpack está cifrado".into());
    }
    if entry.size > MAX_MANIFEST || entry.compressed > MAX_MANIFEST {
        return Err(format!("{wanted} supera 8 MiB"));
    }
    // The local header repeats the name and may carry a different extra field.
    let header = source
        .range(entry.local, (entry.local + 30).min(size))
        .await?;
    if u32_at(&header, 0) != Some(0x0403_4b50) {
        return Err(INVALID.into());
    }
    let skip = 30
        + u64::from(u16_at(&header, 26).ok_or(INVALID)?)
        + u64::from(u16_at(&header, 28).ok_or(INVALID)?);
    let start = entry.local.checked_add(skip).ok_or(INVALID)?;
    let data = source
        .range(start, start.checked_add(entry.compressed).ok_or(INVALID)?)
        .await?;
    let mut content = Vec::with_capacity(entry.size as usize);
    match entry.method {
        0 => content = data,
        8 => {
            flate2::read::DeflateDecoder::new(data.as_slice())
                .take(MAX_MANIFEST + 1)
                .read_to_end(&mut content)
                .map_err(|_| INVALID)?;
        }
        _ => return Err("El modpack usa una compresión no compatible".into()),
    }
    if content.len() as u64 != entry.size {
        return Err(INVALID.into());
    }
    let names = entries.into_iter().map(|entry| entry.name).collect();
    Ok((content, names))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::Write;

    pub(in crate::mod_catalog) fn archive(
        files: &[(&str, &[u8])],
        padding: usize,
        zip64: bool,
    ) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(zip64);
        // Incompressible filler stands for a pack's overrides.
        let filler: Vec<u8> = (0..padding as u64)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        zip.start_file(
            "overrides/big.bin",
            options.compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(&filler).unwrap();
        for (name, bytes) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn reads_one_entry_and_the_names_without_the_rest() {
        let index = br#"{"files":[]}"#.repeat(200);
        for zip64 in [false, true] {
            let bytes = archive(
                &[
                    ("modrinth.index.json", &index),
                    ("overrides/mods/extra.jar", b"jar"),
                ],
                3 * 1024 * 1024,
                zip64,
            );
            let total = bytes.len() as u64;
            let mut source = Source::Memory { bytes, read: 0 };
            let (content, names) = read(&mut source, "modrinth.index.json").await.unwrap();
            assert_eq!(content, index);
            assert!(names.contains(&"overrides/mods/extra.jar".to_owned()));
            let Source::Memory { read: fetched, .. } = source else {
                unreachable!()
            };
            assert!(fetched < 256 * 1024, "{fetched} of {total} bytes read");
            let mut source = Source::Memory {
                bytes: archive(&[], 0, zip64),
                read: 0,
            };
            assert_eq!(
                read(&mut source, "modrinth.index.json").await.unwrap_err(),
                "Falta modrinth.index.json"
            );
        }
        let mut source = Source::Memory {
            bytes: b"not a zip at all".to_vec(),
            read: 0,
        };
        assert_eq!(read(&mut source, "x").await.unwrap_err(), INVALID);
    }
}
