use super::*;
use crate::game::{PreparationCallback, PreparationProgress};
use std::{
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

struct Cdn {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Cdn {
    fn new(bodies: &[&[u8]]) -> Self {
        let objects: HashMap<_, _> = bodies
            .iter()
            .map(|body| (hash(body), body.to_vec()))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let captured = requests.clone();
        let stopped = stop.clone();
        let worker = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let (mut stream, _) = match listener.accept() {
                    Ok(socket) => socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 2048];
                let count = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..count]);
                let path = request.split_whitespace().nth(1).unwrap().to_owned();
                let key = path.rsplit('/').next().unwrap();
                let body = objects.get(key).expect("unexpected object request");
                captured.lock().unwrap().push(path);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        Self {
            base,
            requests,
            stop,
            worker: Some(worker),
        }
    }
    fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}
impl Drop for Cdn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.worker.take().unwrap().join().unwrap();
    }
}
fn hash(body: &[u8]) -> String {
    hex::encode(Sha1::digest(body))
}
fn object_path(paths: &LauncherPaths, body: &[u8]) -> PathBuf {
    let hash = hash(body);
    paths
        .root()
        .join(format!("assets/objects/{}/{hash}", &hash[..2]))
}
fn index(paths: &LauncherPaths, id: &str, bodies: &[&[u8]], legacy: bool) -> VersionDetails {
    let objects: serde_json::Map<_, _> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            (
                format!("textures/{i}.png"),
                serde_json::json!({"hash":hash(body), "size":body.len()}),
            )
        })
        .collect();
    let path = paths.root().join(format!("assets/indexes/{id}.json"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        serde_json::to_vec(
            &serde_json::json!({"objects":objects,"virtual":legacy,"map_to_resources":legacy}),
        )
        .unwrap(),
    )
    .unwrap();
    serde_json::from_value(serde_json::json!({"mainClass":"Fixture","libraries":[],"assetIndex":{"id":id,"url":"http://127.0.0.1:1/index-must-be-cached"}})).unwrap()
}
async fn run(
    paths: &LauncherPaths,
    details: &VersionDetails,
    game: &Path,
    cdn: &str,
) -> Vec<PreparationProgress> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let captured = events.clone();
    let callback: PreparationCallback = Arc::new(move |event| captured.lock().unwrap().push(event));
    prepare_from(paths, details, game, &Stage::new(&callback, 0.5, 0.95), cdn)
        .await
        .unwrap();
    drop(callback);
    Arc::try_unwrap(events).unwrap().into_inner().unwrap()
}
fn final_counts(events: &[PreparationProgress]) -> (usize, usize) {
    let value = events.last().unwrap();
    let counts = value.assets.unwrap();
    assert_eq!(value.completed.unwrap().0, value.completed.unwrap().1);
    assert_eq!(value.fraction, 0.95);
    (counts.reused, counts.downloaded)
}

#[tokio::test]
async fn versions_and_instances_share_identical_objects_and_download_only_changes() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let original = [b"unchanged".as_slice(), b"old image".as_slice()];
    let changed = [
        b"unchanged".as_slice(),
        b"new image".as_slice(),
        b"extra image".as_slice(),
    ];
    let cdn = Cdn::new(&[original[0], original[1], changed[1], changed[2]]);
    let first = index(&paths, "first", &original, true);
    assert_eq!(
        final_counts(&run(&paths, &first, &root.path().join("instance-a"), &cdn.base).await),
        (0, 2)
    );
    assert_eq!(cdn.count(), 2);
    let second = index(&paths, "compatible", &original, true);
    let game = root.path().join("instance-b");
    assert_eq!(
        final_counts(&run(&paths, &second, &game, &cdn.base).await),
        (2, 0)
    );
    assert_eq!(
        std::fs::read(game.join("resources/textures/1.png")).unwrap(),
        original[1]
    );
    // Legacy instances get independent copies and an obsolete local copy is repaired.
    std::fs::write(game.join("resources/textures/1.png"), b"bad image").unwrap();
    run(&paths, &second, &game, &cdn.base).await;
    assert_eq!(
        std::fs::read(game.join("resources/textures/1.png")).unwrap(),
        original[1]
    );
    assert_eq!(cdn.count(), 2);
    let third = index(&paths, "changed", &changed, false);
    assert_eq!(
        final_counts(&run(&paths, &third, &root.path().join("instance-c"), &cdn.base).await),
        (1, 2)
    );
    assert_eq!(cdn.count(), 4);
    assert!(
        object_path(&paths, original[1]).is_file(),
        "older assets remain available"
    );
    let counts: Vec<_> = run(&paths, &third, &game, &cdn.base)
        .await
        .iter()
        .filter_map(|event| event.completed)
        .collect();
    assert_eq!(counts, vec![(0, 3), (1, 3), (2, 3), (3, 3)]);
}

#[tokio::test]
async fn missing_corrupt_and_untrusted_assets_are_verified_and_repaired() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let body = b"correct contents";
    let cdn = Cdn::new(&[body]);
    let details = index(&paths, "repair", &[body], false);
    run(&paths, &details, root.path(), &cdn.base).await;
    let path = object_path(&paths, body);
    let receipt_path = root.path().join("assets/verified-objects.json");
    let receipt = load_receipts(&receipt_path);
    assert_eq!(receipt.objects[&hash(body)].size, body.len() as u64);
    // Same length corruption must invalidate the timestamp receipt.
    std::fs::write(&path, b"damaged contents").unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(123)))
        .unwrap();
    assert_eq!(
        final_counts(&run(&paths, &details, root.path(), &cdn.base).await),
        (0, 1)
    );
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(cdn.count(), 2);
    std::fs::remove_file(&path).unwrap();
    run(&paths, &details, root.path(), &cdn.base).await;
    assert_eq!(cdn.count(), 3);
    // Malformed acceleration data causes a full hash check, not a re-download.
    std::fs::write(&receipt_path, b"broken json").unwrap();
    assert_eq!(
        final_counts(&run(&paths, &details, root.path(), &cdn.base).await),
        (1, 0)
    );
    assert_eq!(cdn.count(), 3);
    // An existing bad object with no trusted receipt is never reused.
    std::fs::write(&path, b"damaged contents").unwrap();
    std::fs::remove_file(receipt_path).unwrap();
    run(&paths, &details, root.path(), &cdn.base).await;
    assert_eq!(cdn.count(), 4);
}

#[tokio::test]
async fn concurrent_preparations_download_each_shared_object_once() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let body = b"shared simultaneous asset";
    let cdn = Cdn::new(&[body]);
    let details = index(&paths, "simultaneous", &[body], false);
    let (a, b) = tokio::join!(
        run(&paths, &details, root.path(), &cdn.base),
        run(&paths, &details, root.path(), &cdn.base)
    );
    assert_eq!(final_counts(&a).1 + final_counts(&b).1, 1);
    assert_eq!(cdn.count(), 1);
}

#[tokio::test]
async fn duplicate_names_and_empty_objects_are_shared_and_empty_indexes_finish() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let cdn = Cdn::new(&[b""]);
    let details = index(&paths, "empty-object", &[b"", b""], true);
    assert_eq!(
        final_counts(&run(&paths, &details, root.path(), &cdn.base).await),
        (0, 1)
    );
    assert_eq!(cdn.count(), 1);
    assert_eq!(
        final_counts(&run(&paths, &details, root.path(), &cdn.base).await),
        (1, 0)
    );
    for i in 0..2 {
        assert!(
            root.path()
                .join(format!("resources/textures/{i}.png"))
                .is_file()
        );
    }
    let empty = index(&paths, "empty-index", &[], false);
    assert_eq!(
        final_counts(&run(&paths, &empty, root.path(), &cdn.base).await),
        (0, 0)
    );
    assert_eq!(cdn.count(), 1);
}

#[tokio::test]
#[ignore = "optional disk benchmark with 5000 local objects; no network"]
async fn benchmark_cold_and_warm_asset_validation() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let bodies: Vec<_> = (0u32..5000)
        .map(|i| {
            let mut body = vec![42; 32 * 1024];
            body[..4].copy_from_slice(&i.to_le_bytes());
            body
        })
        .collect();
    let refs: Vec<_> = bodies.iter().map(Vec::as_slice).collect();
    let details = index(&paths, "benchmark", &refs, false);
    for body in refs {
        let path = object_path(&paths, body);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let records: Vec<_> = bodies
        .iter()
        .map(|body| (hash(body), body.len() as u64))
        .collect();
    // Reproduce the previous four-job path with a hash read for every object.
    let baseline = Instant::now();
    let mut jobs = tokio::task::JoinSet::new();
    for (hash, size) in records {
        let path = safe_relative(
            paths.root(),
            &format!("assets/objects/{}/{hash}", &hash[..2]),
        )
        .unwrap();
        jobs.spawn(async move {
            install::ensure("http://127.0.0.1:1", path, Some(hash), Some(size)).await
        });
        if jobs.len() >= 4 {
            jobs.join_next().await.unwrap().unwrap().unwrap();
        }
    }
    while let Some(result) = jobs.join_next().await {
        result.unwrap().unwrap();
    }
    let baseline = baseline.elapsed();
    let cold = Instant::now();
    assert_eq!(
        final_counts(&run(&paths, &details, root.path(), "http://127.0.0.1:1").await),
        (5000, 0)
    );
    let cold = cold.elapsed();
    let warm = Instant::now();
    assert_eq!(
        final_counts(&run(&paths, &details, root.path(), "http://127.0.0.1:1").await),
        (5000, 0)
    );
    println!(
        "5000 objects, 156.25 MiB, previous path {baseline:?}, full hash {cold:?}, receipts {:?}",
        warm.elapsed()
    );
}
