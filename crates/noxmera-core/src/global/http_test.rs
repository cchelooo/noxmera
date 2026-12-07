use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
pub(super) async fn responses(
    values: Vec<(u16, &str)>,
) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let requests = count.clone();
    let values = values
        .into_iter()
        .map(|(status, body)| (status, body.to_owned()))
        .collect::<Vec<_>>();
    let task = tokio::spawn(async move {
        for (status, body) in values {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                let byte = socket.read_u8().await.unwrap();
                header.push(byte);
                assert!(header.len() < 8192);
            }
            requests.fetch_add(1, Ordering::SeqCst);
            socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    (url, count, task)
}
