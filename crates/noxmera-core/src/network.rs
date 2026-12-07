//! Cliente HTTP compartido y descargas de archivos sin cargarlos completos en RAM.
use reqwest::Client;
use sha1::{Digest, Sha1};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
mod media;
pub use media::{media_url, public_image_bytes};

pub fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent(concat!("NoxmeraLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .pool_idle_timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(2)
            .build()
            .expect("No se pudo inicializar el cliente HTTP")
    })
}

/// Downloads receiving data at once in the whole launcher. Each operation keeps its own limit
/// (4 assets, libraries, mods or Java files; 8 Global batches); this caps their sum when
/// several run together, such as a modpack install during a Global update. It is above any
/// single limit, so one operation alone is never slowed.
pub(crate) const TRANSFER_SLOTS: usize = 12;
static TRANSFERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(TRANSFER_SLOTS);

/// One of [`TRANSFER_SLOTS`], released on drop. Hold it around a single transfer only, never
/// while waiting for another one.
pub(crate) async fn transfer_slot() -> tokio::sync::SemaphorePermit<'static> {
    TRANSFERS
        .acquire()
        .await
        .expect("the transfer semaphore is never closed")
}

/// The client kept in `cell`, built on first use. Clones share one connection pool, so
/// later requests reuse warm TLS connections instead of negotiating them again.
pub(crate) fn shared(
    cell: &'static OnceLock<Client>,
    build: impl FnOnce() -> reqwest::Result<Client>,
) -> reqwest::Result<Client> {
    if let Some(client) = cell.get() {
        return Ok(client.clone());
    }
    let client = build()?;
    Ok(cell.get_or_init(|| client).clone())
}

/// Bounded JSON responses; binary files continue to use streaming-to-disk.
pub async fn json<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> Result<T, String> {
    let bytes = response_bytes(request, 2 * 1024 * 1024).await?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

pub async fn response_bytes(
    request: reqwest::RequestBuilder,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let (status, bytes) = response_with_status(request, limit).await?;
    if !status.is_success() {
        return Err(format!("El servidor respondió HTTP {status}"));
    }
    Ok(bytes)
}

/// A transfer that receives nothing for this long is treated as stalled. The
/// shared client's total timeout would otherwise hold a frozen server for minutes.
pub const STALL: Duration = Duration::from_secs(45);
/// Whole files may take long on slow connections; stalls are caught per chunk.
pub const TRANSFER: Duration = Duration::from_secs(4 * 60 * 60);
/// Attempts for idempotent downloads before reporting a network failure.
const ATTEMPTS: u32 = 3;

/// The next body chunk, failing if the server stops sending for [`STALL`].
pub async fn next_chunk(response: &mut reqwest::Response) -> Result<Option<bytes::Bytes>, String> {
    match tokio::time::timeout(STALL, response.chunk()).await {
        Ok(chunk) => chunk.map_err(|error| error.to_string()),
        Err(_) => Err(format!(
            "El servidor dejó de enviar datos durante {} s",
            STALL.as_secs()
        )),
    }
}

/// A failed attempt, and whether repeating the same request may succeed.
enum Failure {
    Retry(String),
    Stop(String),
}

/// Only transient server failures; a 429 has its own quota handling upstream.
fn retry_status(status: reqwest::StatusCode) -> bool {
    status.is_server_error()
}

async fn retry_pause(attempt: u32) {
    tokio::time::sleep(Duration::from_secs(u64::from(attempt) * 2)).await;
}

/// OAuth errors use non-2xx JSON; retain the status while bounding their bodies.
/// Callers decide about repeating; see [`get_with_status`] for public metadata.
pub async fn response_with_status(
    request: reqwest::RequestBuilder,
    limit: usize,
) -> Result<(reqwest::StatusCode, Vec<u8>), String> {
    response_attempt(request, limit)
        .await
        .map_err(|(Failure::Retry(error) | Failure::Stop(error))| error)
}

/// Like [`response_with_status`], plus the server's clock from its `Date` header
/// (Unix seconds), for checks that must not trust this computer's clock.
pub async fn response_with_date(
    request: reqwest::RequestBuilder,
    limit: usize,
) -> Result<(reqwest::StatusCode, Vec<u8>, Option<u64>), String> {
    let mut date = None;
    let (status, bytes) = response_attempt_with(request, limit, |response| {
        date = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|value| value.to_str().ok())
            .and_then(http_date);
    })
    .await
    .map_err(|(Failure::Retry(error) | Failure::Stop(error))| error)?;
    Ok((status, bytes, date))
}

/// An IMF-fixdate (`Sun, 06 Dec 2026 03:53:35 GMT`, RFC 9110) as Unix seconds.
pub fn http_date(value: &str) -> Option<u64> {
    let mut parts = value.trim().split(' ');
    let (_, day, month, year, time, zone) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    if zone != "GMT" || parts.next().is_some() {
        return None;
    }
    let day: u64 = day.parse().ok().filter(|day| (1..=31).contains(day))?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|name| *name == month)? as u64
        + 1;
    let year: u64 = year.parse().ok().filter(|year| *year >= 1970)?;
    let mut clock = time.split(':').map(|part| part.parse::<u64>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    if clock.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's days_from_civil).
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// A public, idempotent GET (game metadata, loader installers' checksums),
/// repeated after a dropped or stalled transfer or a 5xx answer.
pub async fn get_with_status(
    url: &str,
    limit: usize,
) -> Result<(reqwest::StatusCode, Vec<u8>), String> {
    let mut attempt = 1;
    loop {
        let last = attempt >= ATTEMPTS;
        let result = match response_attempt(client().get(url), limit).await {
            // A busy server's last answer is still returned to the caller as is.
            Ok((status, _)) if retry_status(status) && !last => {
                Err(Failure::Retry(format!("HTTP {status}")))
            }
            other => other,
        };
        match result {
            Ok(result) => return Ok(result),
            Err(Failure::Retry(error)) if !last => {
                log::warn!("GET attempt {attempt} of {url} failed, retrying: {error}");
                retry_pause(attempt).await;
                attempt += 1;
            }
            Err(Failure::Retry(error) | Failure::Stop(error)) => return Err(error),
        }
    }
}

/// [`get_with_status`] for answers that must be successful.
pub async fn get_bytes(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let (status, bytes) = get_with_status(url, limit).await?;
    if !status.is_success() {
        return Err(format!("El servidor respondió HTTP {status}"));
    }
    Ok(bytes)
}

async fn response_attempt(
    request: reqwest::RequestBuilder,
    limit: usize,
) -> Result<(reqwest::StatusCode, Vec<u8>), Failure> {
    response_attempt_with(request, limit, |_| {}).await
}

/// `inspect` sees the response head (headers) before its body is read.
async fn response_attempt_with(
    request: reqwest::RequestBuilder,
    limit: usize,
    inspect: impl FnOnce(&reqwest::Response),
) -> Result<(reqwest::StatusCode, Vec<u8>), Failure> {
    let mut response = request
        .send()
        .await
        .map_err(|error| Failure::Retry(error.to_string()))?;
    inspect(&response);
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(Failure::Stop(format!(
            "La respuesta supera el límite de {limit} bytes"
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = next_chunk(&mut response).await.map_err(Failure::Retry)? {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(Failure::Stop(format!(
                "La respuesta supera el límite de {limit} bytes"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, bytes))
}

pub async fn download_file(client: &Client, url: &str, destination: &Path) -> Result<(), String> {
    download_verified(client, url, destination, None, None).await
}

/// Publica el archivo solo después de completar y verificar la descarga.
/// El temporal vive en el mismo volumen y se elimina automáticamente al fallar.
pub async fn download_verified(
    client: &Client,
    url: &str,
    destination: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> Result<(), String> {
    download_bounded(
        client,
        url,
        destination,
        expected_sha1,
        expected_size,
        512 * 1024 * 1024,
    )
    .await
}
pub(crate) async fn download_bounded(
    client: &Client,
    url: &str,
    destination: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
    maximum: u64,
) -> Result<(), String> {
    if expected_size.is_some_and(|size| size > maximum) {
        return Err("La descarga supera el límite permitido".into());
    }
    let mut attempt = 1;
    loop {
        match download_attempt(
            client,
            url,
            destination,
            expected_sha1,
            expected_size,
            maximum,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(Failure::Retry(error)) if attempt < ATTEMPTS => {
                log::warn!("Download attempt {attempt} of {url} failed, retrying: {error}");
                retry_pause(attempt).await;
                attempt += 1;
            }
            Err(Failure::Retry(error) | Failure::Stop(error)) => return Err(error),
        }
    }
}

async fn download_attempt(
    client: &Client,
    url: &str,
    destination: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
    maximum: u64,
) -> Result<(), Failure> {
    let stop = |error: String| Failure::Stop(error);
    let limit = expected_size.unwrap_or(maximum).min(maximum);
    let _slot = transfer_slot().await;
    let response = client
        .get(url)
        .timeout(TRANSFER)
        .send()
        .await
        .map_err(|e| Failure::Retry(e.to_string()))?;
    if retry_status(response.status()) {
        return Err(Failure::Retry(format!("HTTP {}", response.status())));
    }
    let mut response = response
        .error_for_status()
        .map_err(|e| stop(e.to_string()))?;
    if response.content_length().is_some_and(|size| size > limit) {
        return Err(stop(format!(
            "La descarga supera el límite de {limit} bytes"
        )));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| stop("Destino sin directorio padre".into()))?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|e| stop(e.to_string()))?;
    let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| stop(e.to_string()))?;
    let mut output =
        tokio::fs::File::from_std(temporary.reopen().map_err(|e| stop(e.to_string()))?);
    let mut hasher = Sha1::new();
    let mut size = 0_u64;
    while let Some(chunk) = next_chunk(&mut response).await.map_err(Failure::Retry)? {
        if chunk.len() as u64 > limit.saturating_sub(size) {
            return Err(stop(format!(
                "La descarga supera el límite de {limit} bytes"
            )));
        }
        output
            .write_all(&chunk)
            .await
            .map_err(|e| stop(e.to_string()))?;
        if expected_sha1.is_some() {
            hasher.update(&chunk);
        }
        size += chunk.len() as u64;
    }
    if expected_size.is_some_and(|expected| expected != size) {
        return Err(stop(format!(
            "Tamaño incorrecto de {}: {} bytes",
            destination.display(),
            size
        )));
    }
    if let Some(expected) = expected_sha1
        && !hex::encode(hasher.finalize()).eq_ignore_ascii_case(expected)
    {
        return Err(stop(format!(
            "SHA-1 incorrecto de {}",
            destination.display()
        )));
    }
    output.flush().await.map_err(|e| stop(e.to_string()))?;
    drop(output);
    temporary
        .persist(destination)
        .map_err(|e| stop(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn http_dates_read_as_unix_seconds() {
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        // The friend's diagnostics export of 6/12 (UTC epoch 1796529215).
        assert_eq!(
            http_date("Sun, 06 Dec 2026 03:53:35 GMT"),
            Some(1_796_529_215)
        );
        assert_eq!(
            http_date("Tue, 29 Feb 2028 12:00:00 GMT"),
            Some(1_835_438_400)
        );
        for bad in [
            "",
            "Sun, 06 Dec 2026 03:53:35 UTC",
            "Sun, 06 Dec 2026 03:53 GMT",
            "Sun, 32 Dec 2026 03:53:35 GMT",
            "Sun, 06 Foo 2026 03:53:35 GMT",
            "Sun, 06 Dec 2026 24:00:00 GMT",
            "Sun, 06 Dec 2026 03:53:35 GMT extra",
        ] {
            assert_eq!(http_date(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn excessive_download_is_rejected_before_eof_with_or_without_declared_length_or_size() {
        for declared in [true, false] {
            for expected in [Some(1), None] {
                let root = tempfile::tempdir().unwrap();
                let destination = root.path().join("previous.jar");
                std::fs::write(&destination, b"previous").unwrap();
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let (finish, wait) = std::sync::mpsc::channel();
                let server = std::thread::spawn(move || {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut request = vec![];
                    while !request.ends_with(b"\r\n\r\n") {
                        let mut byte = [0];
                        if socket.read_exact(&mut byte).is_err() {
                            return;
                        }
                        request.push(byte[0]);
                    }
                    let length = if declared {
                        "Content-Length: 3\r\n"
                    } else {
                        ""
                    };
                    let _ = write!(
                        socket,
                        "HTTP/1.1 200 OK\r\n{length}Connection: close\r\n\r\nxx"
                    );
                    let _ = wait.recv_timeout(Duration::from_secs(3));
                    let _ = socket.write_all(b"x");
                });
                let result = tokio::time::timeout(
                    Duration::from_secs(2),
                    download_bounded(client(), &url, &destination, None, expected, 1),
                )
                .await;
                let _ = finish.send(());
                server.join().unwrap();
                assert!(result.expect("must reject before EOF").is_err());
                assert_eq!(std::fs::read(&destination).unwrap(), b"previous");
                assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
            }
        }
    }

    fn server(status: &str, advertised_size: usize, blocks: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let header = format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            status, advertised_size
        );
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let _ = stream.read(&mut request);
            if stream.write_all(header.as_bytes()).is_ok() {
                for _ in 0..blocks {
                    if stream.write_all(&[b'x'; 8192]).is_err() {
                        break;
                    }
                }
            }
        });
        url
    }

    #[tokio::test]
    async fn response_limit_applies_with_and_without_content_length() {
        let valid = response_bytes(client().get(server("200 OK", 8192, 1)), 8192)
            .await
            .unwrap();
        assert_eq!(valid.len(), 8192);
        assert!(
            response_bytes(client().get(server("200 OK", 8192, 1)), 1024)
                .await
                .is_err()
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let _ = stream.read(&mut request);
            if stream
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                .is_ok()
            {
                let _ = stream.write_all(&[b'x'; 8192]);
            }
        });
        assert!(response_bytes(client().get(url), 1024).await.is_err());
    }

    #[tokio::test]
    async fn streams_large_files_and_verifies_integrity() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("runtime.tar.gz");
        let mut hash = Sha1::new();
        for _ in 0..512 {
            hash.update([b'x'; 8192]);
        }
        let expected = hex::encode(hash.finalize());
        let size = 512 * 8192;
        download_verified(
            client(),
            &server("200 OK", size, 512),
            &destination,
            Some(&expected),
            Some(size as u64),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::metadata(destination).unwrap().len(), size as u64);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn failed_download_keeps_previous_file_and_removes_temporary() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("mod.jar");
        std::fs::write(&destination, b"previous valid file").unwrap();
        for url in [server("404 Not Found", 0, 0), server("200 OK", 16384, 1)] {
            assert!(download_file(client(), &url, &destination).await.is_err());
            assert_eq!(std::fs::read(&destination).unwrap(), b"previous valid file");
            assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        }
        assert!(
            download_verified(
                client(),
                &server("200 OK", 8192, 1),
                &destination,
                Some("wrong hash"),
                None
            )
            .await
            .is_err()
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous valid file");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    /// Serves one canned reply per connection and counts the connections.
    fn replies(answers: Vec<&'static [u8]>) -> (String, std::thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.jar", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut served = 0;
            for answer in answers {
                let Ok((mut socket, _)) = listener.accept() else {
                    break;
                };
                served += 1;
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = vec![];
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    if socket.read_exact(&mut byte).is_err() {
                        break;
                    }
                    request.push(byte[0]);
                }
                let _ = socket.write_all(answer);
            }
            served
        });
        (url, server)
    }

    #[tokio::test]
    async fn dropped_and_failing_transfers_are_retried_but_missing_files_are_not() {
        let body = b"jar";
        let sha = hex::encode(Sha1::digest(body));
        let (url, server) = replies(vec![
            // Connection closed mid-body, then a busy server, then the file.
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nj",
            b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\njar",
        ]);
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("file.jar");
        download_verified(client(), &url, &destination, Some(&sha), Some(3))
            .await
            .unwrap();
        assert_eq!(server.join().unwrap(), 3);
        assert_eq!(std::fs::read(&destination).unwrap(), body);

        let (url, server) = replies(vec![
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ]);
        let missing = root.path().join("missing.jar");
        assert!(download_file(client(), &url, &missing).await.is_err());
        assert_eq!(server.join().unwrap(), 1);
        assert!(!missing.exists());
    }

    #[tokio::test]
    async fn transfers_beyond_the_shared_limit_wait_for_a_free_slot() {
        let mut held = Vec::new();
        for _ in 0..TRANSFER_SLOTS {
            held.push(transfer_slot().await);
        }
        assert_eq!(TRANSFERS.available_permits(), 0);
        let waiting = tokio::spawn(async { drop(transfer_slot().await) });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());
        held.pop();
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .unwrap()
            .unwrap();
    }
}
