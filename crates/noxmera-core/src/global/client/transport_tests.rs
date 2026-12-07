use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn server(responses: Vec<(u16, serde_json::Value)>) -> (Client, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint: Url = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let task = tokio::spawn(async move {
        for (status, body) in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = vec![];
            while !header.ends_with(b"\r\n\r\n") {
                header.push(socket.read_u8().await.unwrap());
            }
            let header = String::from_utf8(header).unwrap().to_lowercase();
            let size: usize = header
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let mut payload = vec![0; size];
            socket.read_exact(&mut payload).await.unwrap();
            assert_eq!(payload, b"verified fixture");
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (
        Client {
            endpoint,
            http: reqwest::Client::new(),
            token: "fixture-session".into(),
            identity: Identity {
                uuid: "1".repeat(32),
                name: "Fixture".into(),
            },
            downloads: None,
        },
        task,
    )
}

#[tokio::test]
async fn retry_preserves_upload_bytes_and_obeys_server_wait() {
    let (client, task) = server(vec![
        (
            503,
            serde_json::json!({"error":"Storage busy","retry_after":1}),
        ),
        (200, serde_json::json!({"stored":true})),
    ])
    .await;
    let waited = std::sync::Mutex::new(vec![]);
    let start = tokio::time::Instant::now();
    client
        .upload_retry(
            "fixture",
            &"a".repeat(64),
            b"verified fixture".to_vec(),
            &DownloadControl::default(),
            &|delay| waited.lock().unwrap().push(delay),
        )
        .await
        .unwrap();
    task.await.unwrap();
    assert_eq!(*waited.lock().unwrap(), vec![1]);
    assert!(start.elapsed() >= Duration::from_secs(1));
}

#[tokio::test]
async fn cancel_interrupts_quota_wait_without_resending() {
    let (client, task) = server(vec![(
        429,
        serde_json::json!({"error":"GitHub quota","retry_after":60}),
    )])
    .await;
    let control = DownloadControl::default();
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        client.upload_retry(
            "fixture",
            &"a".repeat(64),
            b"verified fixture".to_vec(),
            &control,
            &|delay| {
                assert_eq!(delay, 60);
                control.abort();
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(result.unwrap_err(), crate::mod_catalog::DOWNLOAD_ABORTED);
    task.await.unwrap();
}

#[tokio::test]
async fn permission_failure_and_long_quota_do_not_retry_early() {
    for body in [
        serde_json::json!({"error":"GitHub rejected Global publishing permissions (HTTP 403)"}),
        serde_json::json!({"error":"GitHub quota","retry_after":7200}),
    ] {
        let status = if body["retry_after"].is_null() {
            503
        } else {
            429
        };
        let (client, task) = server(vec![(status, body)]).await;
        let result = client
            .upload_retry(
                "fixture",
                &"a".repeat(64),
                b"verified fixture".to_vec(),
                &DownloadControl::default(),
                &|_| panic!("must not retry"),
            )
            .await;
        assert!(result.is_err());
        task.await.unwrap();
    }
}
