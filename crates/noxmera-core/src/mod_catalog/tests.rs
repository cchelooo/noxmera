use super::*;
use crate::{Instance, InstanceStore};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

#[tokio::test]
#[ignore = "Uses the existing Minecraft login for Noxmera service; downloads Conquest into a temporary instance; requires NOXMERA_CF_SERVICE_PROFILE"]
async fn real_curseforge_service_installs_conquest_without_using_a_local_key() {
    let profile = std::env::var_os("NOXMERA_CF_SERVICE_PROFILE")
        .expect("Set NOXMERA_CF_SERVICE_PROFILE to the existing launcher data root");
    let api = CatalogApi::fixture_service(&LauncherPaths::new(profile));
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mut instance = Instance::new("Conquest service fixture".into(), "1.20.1".into());
    instance.loader = Some("forge".into());
    instance.loader_version = Some("47.4.0".into());
    store.create(&instance).unwrap();
    let filter = Compatibility::from_instance(&instance);
    let found = api
        .search(
            Provider::CurseForge,
            &filter,
            "Conquest of Westeros",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap();
    assert!(found.projects.iter().any(|project| project.id == "1665946"));
    let plan = api
        .plan_roots(
            store.clone(),
            instance.name.clone(),
            filter,
            vec![ChosenMod {
                provider: Provider::CurseForge,
                project: "1665946".into(),
                version: "8883362".into(),
                title: "Conquest of Westeros".into(),
                icon: None,
            }],
        )
        .await
        .unwrap();
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].file.name, "COW-1.20.1-1.1.1.jar");
    let installed = install_controlled(
        plan,
        store.clone(),
        Default::default(),
        Default::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(installed, 1);
    let mods = crate::mods::ModStore::new(store.clone(), instance.name.clone());
    let page = mods.list_page(0).unwrap();
    assert!(page.entries[0].warning.is_none());
    let snapshot = crate::global::snapshot(&store, &instance.name, &Default::default()).unwrap();
    assert_eq!(snapshot.manifest.mods.len(), 1);
    assert!(!store.paths().root().join("curseforge-api-key").exists());
    println!(
        "Noxmera CurseForge service: authenticated catalog search, Conquest 8883362 installed, JAR metadata and Global snapshot verified; no local CurseForge key used, no user instance changed, Java not launched."
    );
}
pub(super) struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl Server {
    pub(super) fn new(routes: HashMap<String, Value>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = stop.clone();
        let requests = Arc::new(Mutex::new(vec![]));
        let captured = requests.clone();
        let thread = std::thread::spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        socket.set_nonblocking(false).unwrap();
                        socket
                            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                            .unwrap();
                        // A client that stops reading at its budget leaves the rest of a
                        // large body unsent. macOS's smaller socket buffer then blocked
                        // this write, and dropping the server waited for it forever.
                        socket
                            .set_write_timeout(Some(std::time::Duration::from_secs(2)))
                            .unwrap();
                        let mut request = vec![];
                        let mut buffer = [0; 4096];
                        while let Ok(len) = socket.read(&mut buffer) {
                            if len == 0 {
                                break;
                            }
                            request.extend_from_slice(&buffer[..len]);
                            if let Some(end) =
                                request.windows(4).position(|bytes| bytes == b"\r\n\r\n")
                            {
                                let length = String::from_utf8_lossy(&request[..end])
                                    .lines()
                                    .find_map(|line| {
                                        let (key, value) = line.split_once(':')?;
                                        key.eq_ignore_ascii_case("content-length")
                                            .then(|| value.trim().parse::<usize>().ok())
                                            .flatten()
                                    })
                                    .unwrap_or(0);
                                if request.len() >= end + 4 + length {
                                    break;
                                }
                            }
                        }
                        let request = String::from_utf8(request).unwrap();
                        let path = request
                            .lines()
                            .next()
                            .unwrap()
                            .split_whitespace()
                            .nth(1)
                            .unwrap()
                            .split('?')
                            .next()
                            .unwrap();
                        let body = serde_json::to_vec(
                            routes
                                .get(path)
                                .unwrap_or(&json!({"error":"missing fixture"})),
                        )
                        .unwrap();
                        let status = if routes.contains_key(path) {
                            "200 OK"
                        } else {
                            "404 Not Found"
                        };
                        // Publish the request before the response can complete on
                        // the client. Windows exposed a race in immediate queries.
                        captured.lock().unwrap().push(request);
                        let _ = write!(
                            socket,
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(&body);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(1))
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url,
            requests,
            stop,
            thread: Some(thread),
        }
    }
    pub(super) fn api(&self) -> CatalogApi {
        CatalogApi {
            modrinth: self.url.clone(),
            curseforge: self.url.clone(),
            key: Ok(HeaderValue::from_static("fixture-key")),
            service_store: None,
            cache: Default::default(),
        }
    }
    pub(super) fn query(&self, path: &str) -> HashMap<String, String> {
        let requests = self.requests.lock().unwrap();
        let request = requests
            .iter()
            .find(|request| request.starts_with(&format!("GET {path}?")))
            .unwrap();
        let target = request
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap();
        reqwest::Url::parse(&format!("http://fixture{target}"))
            .unwrap()
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.take().unwrap().join();
    }
}
fn compat() -> Compatibility {
    Compatibility {
        kind: ContentKind::Mod,
        minecraft: "1.21.1".into(),
        loader: "fabric".into(),
    }
}
fn release(project: &str, id: &str, date: &str, deps: Value) -> Value {
    json!({"id":id,"project_id":project,"name":id,"version_number":id,"version_type":"release","date_published":date,"game_versions":["1.21.1"],"loaders":["fabric"],"files":[{"filename":format!("{project}-{id}.jar"),"url":format!("https://cdn.modrinth.com/{project}/{id}.jar"),"size":10,"primary":true,"hashes":{"sha1":"a".repeat(40)}}],"dependencies":deps})
}
fn term(id: &str, exclude: bool) -> CategoryTerm {
    CategoryTerm {
        id: id.into(),
        exclude,
    }
}
fn chosen(project: &str, version: &str) -> ChosenMod {
    ChosenMod {
        provider: Provider::Modrinth,
        project: project.into(),
        version: version.into(),
        title: project.into(),
        icon: None,
    }
}
fn instance() -> (tempfile::TempDir, InstanceStore) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mut instance = Instance::new("test".into(), "1.21.1".into());
    instance.loader = Some("fabric".into());
    store.create(&instance).unwrap();
    (root, store)
}
#[tokio::test]
async fn installed_highlighting_uses_file_identity_including_renamed_and_disabled_mods() {
    let (_root, store) = instance();
    let mods = crate::mods::ModStore::new(store.clone(), "test".into());
    let folder = mods.folder(false).unwrap();
    std::fs::write(folder.join("renamed.jar"), b"hello").unwrap();
    std::fs::write(folder.join("disabled.jar.disabled"), b"other").unwrap();
    std::fs::write(folder.join("ignore.txt"), b"not a mod").unwrap();
    let hello = hex::encode(Sha1::digest(b"hello"));
    let other = hex::encode(Sha1::digest(b"other"));
    let server = Server::new(HashMap::from([
        (
            "/version_files".into(),
            json!({hello.clone(): {"project_id":"project-one"},other.clone():{"project_id":"project-two"},"not-requested":{"project_id":"unrelated"}}),
        ),
        (
            "/fingerprints/432".into(),
            json!({"data":{"exactMatches":[
                {"file":{"modId":42,"fileLength":5,"hashes":[{"algo":1,"value":hello.clone()}]}},
                {"file":{"modId":43,"fileLength":5,"hashes":[{"algo":1,"value":"0".repeat(40)}]}},
                {"file":{"modId":44,"fileLength":999,"hashes":[{"algo":1,"value":other}]}}
            ]}}),
        ),
    ]));
    assert_eq!(
        server
            .api()
            .installed_projects(Provider::Modrinth, mods.clone())
            .await
            .unwrap(),
        std::collections::HashSet::from(["project-one".into(), "project-two".into()])
    );
    assert_eq!(
        server
            .api()
            .installed_projects(Provider::CurseForge, mods.clone())
            .await
            .unwrap(),
        std::collections::HashSet::from(["42".into()])
    );
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].starts_with("POST /version_files "));
    assert!(requests[0].contains(&hello));
    assert!(requests[1].starts_with("POST /fingerprints/432 "));
    assert!(requests[1].contains("2788266382"));
    std::fs::remove_file(folder.join("renamed.jar")).unwrap();
    std::fs::remove_file(folder.join("disabled.jar.disabled")).unwrap();
    assert!(
        server
            .api()
            .installed_projects(Provider::Modrinth, mods)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        server.requests.lock().unwrap().len(),
        2,
        "An empty folder must not query the provider"
    );
}
#[tokio::test]
async fn popular_project_version_history_can_exceed_general_json_budget() {
    let mut version = release("popular", "v1", "2026-10-15", json!([]));
    version["changelog"] = json!("x".repeat(3 * 1024 * 1024));
    let server = Server::new(HashMap::from([
        ("/project/popular".into(), json!({"body":"README"})),
        ("/project/popular/version".into(), json!([version])),
    ]));
    let api = server.api();
    let details = api
        .browse_details(Provider::Modrinth, BrowseType::Modpack, "popular", None)
        .await
        .unwrap();
    assert_eq!(details.versions.len(), 1);
    assert_eq!(details.versions[0].id, "v1");
    assert!(!details.truncated);
    assert!(
        crate::network::json::<Value>(
            crate::network::client().get(format!("{}/project/popular/version", server.url))
        )
        .await
        .is_err(),
        "The general JSON budget must remain bounded at 2 MiB"
    );
}

#[tokio::test]
async fn modrinth_search_details_and_exact_older_selection_are_compatible() {
    let older = release("mod", "old", "2026-01-01", json!([]));
    let newer = release("mod", "new", "2026-02-01", json!([]));
    let mut wrong = release("mod", "wrong", "2026-03-01", json!([]));
    wrong["loaders"] = json!(["forge"]);
    let server = Server::new(HashMap::from([
        (
            "/search".into(),
            json!({"hits":[{"project_id":"mod","title":"Example","description":"Summary","author":"Author","versions":["1.21.1"],"project_type":"mod","icon_url":null}],"total_hits":45}),
        ),
        (
            "/project/mod".into(),
            json!({"body":"# Actual README\n\nText"}),
        ),
        (
            "/project/mod/version".into(),
            json!([older.clone(), wrong, newer]),
        ),
        ("/version/old".into(), older),
    ]));
    let api = server.api();
    let page = api
        .search(
            Provider::Modrinth,
            &compat(),
            "example",
            20,
            SortOrder::Downloads,
        )
        .await
        .unwrap();
    assert_eq!(page.total, 45);
    let query = server.query("/search");
    assert_eq!(query["index"], "downloads");
    assert_eq!(query["offset"], "20");
    assert!(query["facets"].contains("categories:fabric"));
    assert!(query["facets"].contains("versions:1.21.1"));
    let details = api
        .details(Provider::Modrinth, "mod", &compat())
        .await
        .unwrap();
    assert!(details.body.contains("Actual README"));
    assert_eq!(details.versions.len(), 2);
    assert_eq!(details.versions[0].id, "new");
    assert_eq!(
        api.version(&chosen("mod", "old"), &compat())
            .await
            .unwrap()
            .id,
        "old"
    );
    assert!(
        api.version(&chosen("other", "old"), &compat())
            .await
            .is_err()
    );
    let query = server.query("/project/mod/version");
    assert_eq!(query["loaders"], "[\"fabric\"]");
    assert_eq!(query["include_changelog"], "false");
}
#[tokio::test]
async fn details_share_bounded_version_lists_without_repeating_version_requests() {
    let releases: Vec<_> = (0..MAX_VERSIONS + 2)
        .map(|index| release("mod", &index.to_string(), &format!("{index:04}"), json!([])))
        .collect();
    let server = Server::new(HashMap::from([
        ("/project/mod".into(), json!({"body":"# Example"})),
        ("/project/mod/version".into(), json!(releases)),
    ]));
    let api = server.api();
    let first = api
        .details(Provider::Modrinth, "mod", &compat())
        .await
        .unwrap();
    let second = api
        .details(Provider::Modrinth, "mod", &compat())
        .await
        .unwrap();
    assert_eq!(first.versions.len(), MAX_VERSIONS);
    assert!(first.truncated && second.truncated);
    assert!(Arc::ptr_eq(&first.versions, &second.versions));
    assert_eq!(first.versions[0].id, (MAX_VERSIONS + 1).to_string());
    assert_eq!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.starts_with("GET /project/mod/version?"))
            .count(),
        1
    );
    // Compatibility changes must not reuse an incompatible release list.
    let mut incompatible = compat();
    incompatible.loader = "forge".into();
    let other = api
        .details(Provider::Modrinth, "mod", &incompatible)
        .await
        .unwrap();
    assert!(other.versions.is_empty());
    assert!(!other.truncated);
}
#[tokio::test]
async fn curseforge_filters_key_html_and_restricted_files_follow_contract() {
    let file = json!({"id":9,"modId":1,"displayName":"Older release","fileName":"mod.jar","fileDate":"2026-01-01","fileLength":10,"downloadUrl":null,"gameVersions":["1.21.1","Fabric"],"hashes":[],"releaseType":1,"dependencies":[{"modId":2,"relationType":3}],"isAvailable":true});
    let server = Server::new(HashMap::from([
        (
            "/mods/search".into(),
            json!({"data":[{"id":1,"name":"Example","summary":"Test","authors":[{"name":"Author"}],"logo":null,"links":{"websiteUrl":"https://www.curseforge.com/minecraft/mc-mods/example"}}],"pagination":{"totalCount":1}}),
        ),
        (
            "/mods/1/description".into(),
            json!({"data":"<h2>README</h2><p>Example</p>"}),
        ),
        (
            "/mods/1/files".into(),
            json!({"data":[file.clone()],"pagination":{"totalCount":1}}),
        ),
        ("/mods/1/files/9".into(), json!({"data":file})),
    ]));
    let api = server.api();
    api.search(
        Provider::CurseForge,
        &compat(),
        "example",
        0,
        SortOrder::Downloads,
    )
    .await
    .unwrap();
    let query = server.query("/mods/search");
    assert_eq!(query["gameId"], "432");
    assert_eq!(query["modLoaderType"], "4");
    assert_eq!(query["sortField"], "6");
    assert_eq!(query["gameVersion"], "1.21.1");
    let details = api
        .details(Provider::CurseForge, "1", &compat())
        .await
        .unwrap();
    assert!(details.html);
    assert!(details.body.contains("README"));
    assert!(details.versions[0].file.is_none());
    assert_eq!(
        details.versions[0].required[0].project.as_deref(),
        Some("2")
    );
    assert!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|request| request.to_lowercase().contains("x-api-key: fixture-key"))
    );
    let mut unavailable = api.clone();
    unavailable.key = Err("missing key".into());
    assert!(
        unavailable
            .search(Provider::CurseForge, &compat(), "", 0, SortOrder::Relevance)
            .await
            .is_err()
    );
}
#[tokio::test]
async fn plan_preserves_chosen_older_dependency_handles_cycles_and_rejects_pinned_conflicts() {
    let dep = json!([{"project_id":"base","version_id":null,"dependency_type":"required"}]);
    let cycle = json!([{"project_id":"mod","version_id":"old","dependency_type":"required"}]);
    let mut routes = HashMap::from([
        (
            "/version/old".into(),
            release("mod", "old", "2026-01-01", dep.clone()),
        ),
        (
            "/version/baseOld".into(),
            release("base", "baseOld", "2026-01-01", cycle),
        ),
        (
            "/project/base/version".into(),
            json!([release("base", "baseNew", "2026-02-01", json!([]))]),
        ),
        (
            "/version/baseNew".into(),
            release("base", "baseNew", "2026-02-01", json!([])),
        ),
    ]);
    let (_root, store) = instance();
    let server = Server::new(routes.clone());
    let plan = server
        .api()
        .plan(
            store.clone(),
            "test".into(),
            compat(),
            vec![chosen("mod", "old"), chosen("base", "baseOld")],
        )
        .await
        .unwrap();
    assert_eq!(plan.files.len(), 2);
    assert!(
        plan.files
            .iter()
            .any(|item| item.choice.version == "baseOld")
    );
    assert!(
        !server
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request.contains("/project/base/version"))
    );
    let automatic = server
        .api()
        .plan(
            store.clone(),
            "test".into(),
            compat(),
            vec![chosen("mod", "old")],
        )
        .await
        .unwrap();
    assert!(
        automatic
            .files
            .iter()
            .any(|item| item.dependency && item.choice.version == "baseNew")
    );
    routes.insert(
        "/version/old".into(),
        release(
            "mod",
            "old",
            "2026-01-01",
            json!([{"project_id":"base","version_id":"baseNew","dependency_type":"required"}]),
        ),
    );
    let conflict = Server::new(routes);
    assert!(
        conflict
            .api()
            .plan(
                store,
                "test".into(),
                compat(),
                vec![chosen("mod", "old"), chosen("base", "baseOld")]
            )
            .await
            .is_err()
    );
}
/// Review A2: a declared incompatibility is checked against active installed mods too.
#[tokio::test]
async fn plan_rejects_incompatibility_with_an_active_installed_mod() {
    let (_root, store) = instance();
    let mods = crate::mods::ModStore::new(store.clone(), "test".into());
    let folder = mods.folder(false).unwrap();
    std::fs::write(folder.join("renamed-b.jar"), b"installed b").unwrap();
    let installed = hex::encode(Sha1::digest(b"installed b"));
    let routes = |dependency: Value| {
        HashMap::from([
            (
                "/version/a".into(),
                release("a", "a", "2026-01-01", json!([dependency])),
            ),
            (
                "/version_files".into(),
                json!({installed.clone(): {"id":"b-release","project_id":"b"}}),
            ),
        ])
    };
    for dependency in [
        json!({"project_id":"b","version_id":null,"dependency_type":"incompatible"}),
        json!({"project_id":null,"version_id":"b-release","dependency_type":"incompatible"}),
    ] {
        let server = Server::new(routes(dependency));
        let error = server
            .api()
            .plan(
                store.clone(),
                "test".into(),
                compat(),
                vec![chosen("a", "a")],
            )
            .await
            .err()
            .unwrap();
        assert!(
            error.contains("incompatible con un mod ya instalado"),
            "{error}"
        );
    }
    // A disabled copy cannot conflict at launch, and releases without declared
    // incompatibilities never trigger the local identification.
    std::fs::rename(
        folder.join("renamed-b.jar"),
        folder.join("renamed-b.jar.disabled"),
    )
    .unwrap();
    let server = Server::new(routes(
        json!({"project_id":"b","version_id":null,"dependency_type":"incompatible"}),
    ));
    assert!(
        server
            .api()
            .plan(
                store.clone(),
                "test".into(),
                compat(),
                vec![chosen("a", "a")]
            )
            .await
            .is_ok()
    );
    let server = Server::new(routes(
        json!({"project_id":"c","dependency_type":"optional"}),
    ));
    server
        .api()
        .plan(store, "test".into(), compat(), vec![chosen("a", "a")])
        .await
        .unwrap();
    assert!(
        !server
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.starts_with("POST /version_files "))
    );
}
#[tokio::test]
async fn plan_rejects_incompatibilities_vanilla_and_duplicate_projects() {
    let (_root, store) = instance();
    let server = Server::new(HashMap::from([
        (
            "/version/a".into(),
            release(
                "a",
                "a",
                "2026-01-01",
                json!([{"project_id":"b","version_id":null,"dependency_type":"incompatible"}]),
            ),
        ),
        (
            "/version/b".into(),
            release("b", "b", "2026-01-01", json!([])),
        ),
    ]));
    assert!(
        server
            .api()
            .plan(
                store.clone(),
                "test".into(),
                compat(),
                vec![chosen("a", "a"), chosen("b", "b")]
            )
            .await
            .is_err()
    );
    assert!(
        server
            .api()
            .plan(
                store.clone(),
                "test".into(),
                Compatibility {
                    loader: "vanilla".into(),
                    ..compat()
                },
                vec![chosen("a", "a")]
            )
            .await
            .is_err()
    );
    assert!(
        server
            .api()
            .plan(
                store,
                "test".into(),
                compat(),
                vec![chosen("a", "a"), chosen("a", "b")]
            )
            .await
            .is_err()
    );
}
#[test]
fn file_contract_rejects_untrusted_urls_names_sizes_and_hashes() {
    let good = DownloadFile {
        name: "mod.jar".into(),
        url: "https://cdn.modrinth.com/mod.jar".into(),
        sha1: "a".repeat(40),
        size: 10,
    };
    assert!(check_files(&good, Provider::Modrinth).is_ok());
    for url in [
        "http://cdn.modrinth.com/mod.jar",
        "https://cdn.modrinth.com.evil.test/mod.jar",
        "https://user@cdn.modrinth.com/mod.jar",
        "file:///tmp/mod.jar",
    ] {
        assert!(
            check_files(
                &DownloadFile {
                    url: url.into(),
                    ..good.clone()
                },
                Provider::Modrinth
            )
            .is_err()
        );
    }
    for name in ["../mod.jar", "mod.exe", "CON.jar"] {
        assert!(
            check_files(
                &DownloadFile {
                    name: name.into(),
                    ..good.clone()
                },
                Provider::Modrinth
            )
            .is_err()
        );
    }
    assert!(
        check_files(
            &DownloadFile {
                size: 512 * 1024 * 1024 + 1,
                ..good.clone()
            },
            Provider::Modrinth
        )
        .is_err()
    );
    assert!(
        check_files(
            &DownloadFile {
                sha1: "bad".into(),
                ..good
            },
            Provider::Modrinth
        )
        .is_err()
    );
    assert!(!safe_project_link("javascript:alert(1)"));
    assert!(safe_project_link("https://modrinth.com/mod/sodium"));
}
#[tokio::test]
async fn streaming_download_checks_hash_and_announced_size_before_publication() {
    async fn fetch(body: &[u8], size: u64, sha1: String) -> Result<(), String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let body = body.to_vec();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request);
            write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").unwrap();
            socket.write_all(&body).unwrap();
        });
        let temp = tempfile::tempdir().unwrap();
        let result = install::download_fixture(
            &DownloadFile {
                name: "test.jar".into(),
                url,
                sha1,
                size,
            },
            &temp.path().join("test.jar"),
        )
        .await;
        server.join().unwrap();
        result
    }
    let body = b"fixture jar bytes";
    let hash = hex::encode(Sha1::digest(body));
    assert!(fetch(body, body.len() as u64, hash.clone()).await.is_ok());
    assert!(
        fetch(body, body.len() as u64, "0".repeat(40))
            .await
            .is_err()
    );
    assert!(fetch(body, 2, hash).await.is_err());
}
/// Catalog page data from both providers: result facts, Modrinth's environment
/// filter and changelogs. Read-only; CurseForge uses the local key or service.
#[tokio::test]
#[ignore = "Explicit live provider check; uses local credentials without logging them"]
async fn live_catalog_page_facts_environment_and_changelog() {
    let paths = LauncherPaths::discover().unwrap();
    let api = CatalogApi::new(&paths);
    let search = |provider, environment, query: &'static str| {
        let api = api.clone();
        async move {
            api.browse_filtered_search(
                provider,
                BrowseFilter {
                    kind: BrowseType::Mod,
                    compatibility: None,
                    categories: &[],
                    environment,
                },
                query,
                0,
                SortOrder::Relevance,
            )
            .await
            .unwrap()
            .projects
        }
    };
    for provider in [Provider::Modrinth, Provider::CurseForge] {
        let projects = search(provider, None, "sodium").await;
        let first = &projects[0];
        println!(
            "{}: {} loaders={:?} updated={} downloads={} gallery={}",
            provider.label(),
            first.title,
            first.loaders,
            first.updated,
            first.downloads,
            first.gallery.len()
        );
        assert!(projects.iter().any(|p| !p.loaders.is_empty()));
        assert!(projects.iter().all(|p| p.updated.len() >= 10));
        assert!(projects.iter().any(|p| p.downloads > 0));
        let details = api
            .browse_filtered_details(provider, BrowseType::Mod, &first.id, None)
            .await
            .unwrap();
        let mut found = false;
        for release in details.versions.iter().take(5) {
            let changelog = api
                .changelog(provider, &first.id, &release.id)
                .await
                .unwrap();
            found |= !changelog.trim().is_empty();
        }
        assert!(
            found,
            "{}: no changelog in the newest releases",
            provider.label()
        );
    }
    // Sodium is client-only on Modrinth: listed for clients, never for servers.
    let client = search(Provider::Modrinth, Some(Environment::Client), "sodium").await;
    let server = search(Provider::Modrinth, Some(Environment::Server), "sodium").await;
    assert!(client.iter().any(|p| p.id == "AANobbMI"));
    assert!(server.iter().all(|p| p.id != "AANobbMI"));
}
/// CurseForge through the Noxmera service (the user's Global sign-in, no local
/// key): search and a file's changelog, as friends without a key read them.
#[tokio::test]
#[ignore = "Uses the existing Minecraft login for the Noxmera service"]
async fn live_service_curseforge_changelog() {
    let paths = LauncherPaths::discover().unwrap();
    let api = CatalogApi::fixture_service(&paths);
    let projects = api
        .browse_filtered_search(
            Provider::CurseForge,
            BrowseFilter {
                kind: BrowseType::Mod,
                compatibility: None,
                categories: &[],
                environment: None,
            },
            "sodium",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap()
        .projects;
    let first = &projects[0];
    let details = api
        .browse_filtered_details(Provider::CurseForge, BrowseType::Mod, &first.id, None)
        .await
        .unwrap();
    let release = &details.versions[0];
    let changelog = api
        .changelog(Provider::CurseForge, &first.id, &release.id)
        .await
        .unwrap();
    println!(
        "{} {}: changelog {} bytes",
        first.title,
        release.name,
        changelog.len()
    );
}
#[tokio::test]
#[ignore = "Explicit live provider check; uses local credentials without logging them"]
async fn live_providers_search_and_read_real_descriptions() {
    let paths = LauncherPaths::discover().unwrap();
    let api = CatalogApi::new(&paths);
    for provider in [Provider::Modrinth, Provider::CurseForge] {
        let page = api
            .search(provider, &compat(), "AppleSkin", 0, SortOrder::Relevance)
            .await
            .unwrap();
        assert!(!page.projects.is_empty());
        let details = api
            .details(provider, &page.projects[0].id, &compat())
            .await
            .unwrap();
        assert!(!details.body.is_empty());
        assert!(!details.versions.is_empty());
        let project = api.project(provider, &page.projects[0].id).await.unwrap();
        assert!(!project.title.is_empty());
        assert!(project.icon.is_some());
        let version = details
            .versions
            .iter()
            .find(|release| release.file.is_some())
            .unwrap();
        api.remember_release(provider, version.clone());
        let (_root, store) = instance();
        let plan = api
            .plan(
                store,
                "test".into(),
                compat(),
                vec![ChosenMod {
                    provider,
                    project: project.id,
                    version: version.id.clone(),
                    title: project.title,
                    icon: project.icon,
                }],
            )
            .await
            .unwrap();
        assert!(!plan.files.is_empty());
        assert!(plan.files.iter().all(|item| !item.choice.title.is_empty()));
        println!(
            "{}: búsqueda, descripción y {} versiones compatibles verificadas",
            provider.label(),
            details.versions.len()
        );
    }
}

fn local_base(store: &InstanceStore) -> (String, u64) {
    let folder = crate::mods::ModStore::new(store.clone(), "test".into())
        .folder(false)
        .unwrap();
    let path = folder.join("user-renamed.jar");
    let mut jar = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    jar.write_all(br#"{"id":"base","name":"Base API","version":"1"}"#)
        .unwrap();
    jar.finish().unwrap();
    let bytes = std::fs::read(path).unwrap();
    std::fs::write(folder.join("not-a-mod.txt"), &bytes).unwrap();
    (hex::encode(Sha1::digest(&bytes)), bytes.len() as u64)
}
#[tokio::test]
async fn installs_exact_mod_from_other_instance_then_cache_without_cdn_or_linked_files() {
    let (_root, store) = instance();
    let (hash, size) = local_base(&store);
    let target_folder = crate::mods::ModStore::new(store.clone(), "test".into())
        .folder(false)
        .unwrap();
    let bytes = std::fs::read(target_folder.join("user-renamed.jar")).unwrap();
    std::fs::remove_file(target_folder.join("user-renamed.jar")).unwrap();
    // Source version and filename are irrelevant: the selected catalog release
    // remains compatible with the target and must match the exact content hash.
    store
        .create(&Instance::new("source".into(), "1.20.1".into()))
        .unwrap();
    let source_folder = crate::mods::ModStore::new(store.clone(), "source".into())
        .folder(false)
        .unwrap();
    let source = source_folder.join("renamed.jar.disabled");
    std::fs::write(&source, &bytes).unwrap();
    let mut release = release("base", "selected", "2026-01-01", json!([]));
    release["files"][0]["size"] = json!(size);
    release["files"][0]["hashes"]["sha1"] = json!(hash);
    let server = Server::new(HashMap::from([("/version/selected".into(), release)]));
    let api = server.api();
    let plan = api
        .plan(
            store.clone(),
            "test".into(),
            compat(),
            vec![chosen("base", "selected")],
        )
        .await
        .unwrap();
    assert_eq!(plan.download_count(), 1);
    let values = Arc::new(Mutex::new(Vec::new()));
    let updates = values.clone();
    let game = crate::game::GameLauncher::default();
    assert_eq!(
        install_controlled(
            plan.clone(),
            store.clone(),
            game.clone(),
            DownloadControl::default(),
            Arc::new(move |value| updates.lock().unwrap().push(value))
        )
        .await
        .unwrap(),
        1
    );
    {
        let events = values.lock().unwrap();
        let last = events.last().unwrap();
        assert_eq!(last.downloaded_bytes, 0);
        assert_eq!(last.reused_bytes, size);
        assert_eq!(last.fraction(), 1.);
        assert!(
            events
                .iter()
                .any(|value| value.phase == DownloadPhase::Reusing)
        );
    }
    let target = target_folder.join("base-selected.jar");
    assert_eq!(std::fs::read(&target).unwrap(), bytes);
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    std::fs::write(target, &changed).unwrap();
    assert_eq!(
        std::fs::read(&source).unwrap(),
        bytes,
        "instance copies must not share mutable files"
    );
    store.delete("source").unwrap();
    let mut second = Instance::new("second".into(), "1.21.1".into());
    second.loader = Some("fabric".into());
    store.create(&second).unwrap();
    let second_plan = api
        .plan(
            store.clone(),
            "second".into(),
            compat(),
            vec![chosen("base", "selected")],
        )
        .await
        .unwrap();
    // The normal game reservation still guards publication of reused files.
    let reservation = game.reserve_modification("second").unwrap();
    assert!(
        install_controlled(
            second_plan.clone(),
            store.clone(),
            game.clone(),
            DownloadControl::default(),
            Arc::new(|_| {})
        )
        .await
        .is_err()
    );
    drop(reservation);
    assert_eq!(
        install_controlled(
            second_plan,
            store.clone(),
            game,
            DownloadControl::default(),
            Arc::new(|value| {
                assert_eq!(value.downloaded_bytes, 0);
            })
        )
        .await
        .unwrap(),
        1
    );
    assert_eq!(
        std::fs::read(
            store
                .directory("second")
                .unwrap()
                .join("mods/base-selected.jar")
        )
        .unwrap(),
        bytes
    );
}
#[tokio::test]
async fn installed_older_dependency_is_reused_by_hash_and_graph_is_shared() {
    let (_root, store) = instance();
    let (hash, size) = local_base(&store);
    let mut old = release("base", "baseOld", "2026-01-01", json!([]));
    old["files"][0]["size"] = json!(size);
    old["files"][0]["hashes"]["sha1"] = json!(hash);
    let deps = json!([{"project_id":"base","version_id":null,"dependency_type":"required"}]);
    let server = Server::new(HashMap::from([
        (
            "/version/a".into(),
            release("a", "a", "2026-01-01", deps.clone()),
        ),
        ("/version/b".into(), release("b", "b", "2026-01-01", deps)),
        (
            "/project/base/version".into(),
            json!([
                old.clone(),
                release("base", "baseNew", "2026-02-01", json!([]))
            ]),
        ),
        ("/version/baseOld".into(), old),
        (
            "/project/base".into(),
            json!({"title":"Base API","description":"Shared dependency","icon_url":"https://cdn.modrinth.com/base.png"}),
        ),
    ]));
    let api = server.api();
    let plan = api
        .plan(
            store.clone(),
            "test".into(),
            compat(),
            vec![chosen("a", "a"), chosen("b", "b")],
        )
        .await
        .unwrap();
    assert_eq!(plan.files.len(), 3);
    assert_eq!(plan.download_count(), 2);
    let dependency = plan.files.iter().find(|item| item.dependency).unwrap();
    assert_eq!(dependency.choice.title, "Base API");
    assert_eq!(dependency.choice.version, "baseOld");
    assert_eq!(
        dependency.installed.as_ref().unwrap().file_name,
        "user-renamed.jar"
    );
    assert!(dependency.choice.icon.is_some());
    for root in plan.files.iter().filter(|item| !item.dependency) {
        assert_eq!(root.required, vec![(Provider::Modrinth, "base".into())]);
    }
    assert_eq!(
        plan.with_selection(false, &Default::default()).files.len(),
        2
    );
    let omitted = std::collections::HashSet::from([(Provider::Modrinth, "a".into())]);
    assert_eq!(plan.with_selection(true, &omitted).files.len(), 2);
    let requests_before = server.requests.lock().unwrap().len();
    api.plan(
        store.clone(),
        "test".into(),
        compat(),
        vec![chosen("a", "a"), chosen("b", "b")],
    )
    .await
    .unwrap();
    assert_eq!(server.requests.lock().unwrap().len(), requests_before);
    // A disabled JAR is not considered an installed dependency.
    crate::mods::ModStore::new(store.clone(), "test".into())
        .set_enabled(&["user-renamed.jar".into()], false)
        .unwrap();
    let fresh = api
        .plan(store, "test".into(), compat(), vec![chosen("a", "a")])
        .await
        .unwrap();
    assert!(fresh.files.iter().any(|item| item.dependency
        && item.choice.version == "baseNew"
        && item.installed.is_none()));
}
#[tokio::test]
async fn already_installed_selection_needs_no_cdn_request_and_detects_later_changes() {
    let (_root, store) = instance();
    let (hash, size) = local_base(&store);
    let mut old = release("base", "old", "2026-01-01", json!([]));
    old["files"][0]["size"] = json!(size);
    old["files"][0]["hashes"]["sha1"] = json!(hash);
    let server = Server::new(HashMap::from([("/version/old".into(), old)]));
    let api = server.api();
    let plan = api
        .plan(
            store.clone(),
            "test".into(),
            compat(),
            vec![chosen("base", "old")],
        )
        .await
        .unwrap();
    assert_eq!(plan.download_count(), 0);
    let count = install(
        plan.clone(),
        store.clone(),
        crate::game::GameLauncher::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(count, 0);
    let folder = crate::mods::ModStore::new(store.clone(), "test".into())
        .folder(false)
        .unwrap();
    let path = folder.join("user-renamed.jar");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 1;
    std::fs::write(path, bytes).unwrap();
    assert!(
        install(
            plan,
            store,
            crate::game::GameLauncher::default(),
            Arc::new(|_| {})
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn dependency_opt_out_allows_unavailable_requirements_but_validates_roots() {
    let server = Server::new(HashMap::from([(
        "/version/root".into(),
        release(
            "mod",
            "root",
            "2026-01-01",
            json!([{"project_id":"missing","dependency_type":"required"}]),
        ),
    )]));
    let api = server.api();
    let (_root, store) = instance();
    let choices = vec![chosen("mod", "root")];
    assert!(
        api.plan(store.clone(), "test".into(), compat(), choices.clone())
            .await
            .is_err()
    );
    let requests = server.requests.lock().unwrap().len();
    let plan = api
        .plan_roots(store.clone(), "test".into(), compat(), choices)
        .await
        .unwrap();
    assert_eq!(plan.files.len(), 1);
    assert!(plan.files[0].required.is_empty());
    assert_eq!(server.requests.lock().unwrap().len(), requests);
    assert!(
        api.plan_roots(
            store,
            "test".into(),
            compat(),
            vec![chosen("other", "root")]
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn pack_catalogs_use_their_category_without_a_modloader_filter() {
    for kind in [ContentKind::ResourcePack, ContentKind::Shader] {
        let mut version = release("pack", "zip", "2026-01-01", json!([]));
        version["loaders"] = json!([if kind == ContentKind::Shader {
            "iris"
        } else {
            "minecraft"
        }]);
        version["files"][0]["filename"] = json!("pack.zip");
        let server = Server::new(HashMap::from([
            ("/search".into(), json!({"hits":[],"total_hits":0})),
            ("/project/pack".into(), json!({"body":"Pack README"})),
            ("/project/pack/version".into(), json!([version])),
            (
                "/categories".into(),
                json!({"data":[{"id":12,"slug":"texture-packs","name":"Resource Packs"},{"id":6552,"slug":"shaders","name":"Shaders"}]}),
            ),
            (
                "/mods/search".into(),
                json!({"data":[],"pagination":{"totalCount":0}}),
            ),
        ]));
        let compatibility = Compatibility {
            kind,
            loader: "vanilla".into(),
            ..compat()
        };
        let api = server.api();
        assert!(compatibility.can_install());
        api.search(
            Provider::Modrinth,
            &compatibility,
            "",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap();
        let query = server.query("/search");
        assert!(query["facets"].contains(&format!("project_type:{}", kind.project_type())));
        assert!(!query["facets"].contains("categories:"));
        let details = api
            .details(Provider::Modrinth, "pack", &compatibility)
            .await
            .unwrap();
        assert_eq!(details.versions.len(), 1);
        assert_eq!(details.versions[0].file.as_ref().unwrap().name, "pack.zip");
        assert!(
            !server
                .query("/project/pack/version")
                .contains_key("loaders")
        );
        api.search(
            Provider::CurseForge,
            &compatibility,
            "",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap();
        let query = server.query("/mods/search");
        assert_eq!(
            query["classId"],
            if kind == ContentKind::ResourcePack {
                "12"
            } else {
                "6552"
            }
        );
        assert!(!query.contains_key("modLoaderType"));
    }
}
#[tokio::test]
async fn vanilla_pack_plan_reuses_zip_and_never_publishes_in_mods() {
    use sha1::{Digest, Sha1};
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let instance = Instance::new("test".into(), "1.21.1".into());
    store.create(&instance).unwrap();
    let pack =
        crate::mods::ModStore::for_content(store.clone(), "test".into(), ContentKind::ResourcePack);
    let path = root.path().join("pack.zip");
    {
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"pack":{"pack_format":34,"description":"Pack"}}"#)
            .unwrap();
        zip.finish().unwrap();
    }
    pack.add(std::slice::from_ref(&path)).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let sha1 = hex::encode(Sha1::digest(&bytes));
    let server = Server::new(HashMap::new());
    let api = server.api();
    api.remember_release(
        Provider::Modrinth,
        Release {
            id: "zip".into(),
            project: "pack".into(),
            name: "v1".into(),
            channel: "release".into(),
            published: String::new(),
            game_versions: vec!["1.21.1".into()],
            loaders: vec!["minecraft".into()],
            file: Some(DownloadFile {
                name: "pack.zip".into(),
                url: "https://cdn.modrinth.com/pack.zip".into(),
                sha1,
                size: bytes.len() as u64,
            }),
            required: vec![],
            incompatible: vec![],
        },
    );
    let compatibility = Compatibility::for_content(&instance, ContentKind::ResourcePack);
    let plan = api
        .plan(
            store.clone(),
            "test".into(),
            compatibility,
            vec![chosen("pack", "zip")],
        )
        .await
        .unwrap();
    assert_eq!(plan.download_count(), 0);
    assert_eq!(
        install(
            plan,
            store.clone(),
            crate::game::GameLauncher::default(),
            Arc::new(|_| {})
        )
        .await
        .unwrap(),
        0
    );
    assert_eq!(pack.list_page(0).unwrap().total, 1);
    assert_eq!(
        crate::mods::ModStore::new(store, "test".into())
            .list_page(0)
            .unwrap()
            .total,
        0
    );
}

#[tokio::test]
async fn catalog_installs_while_minecraft_runs_but_wait_for_other_activity() {
    use sha1::{Digest, Sha1};
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br#"{"pack":{"pack_format":34,"description":"Fixture"}}"#)
        .unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let hash = hex::encode(Sha1::digest(&bytes));
    for (late, running) in [(false, false), (true, false), (false, true)] {
        for kind in [
            ContentKind::ResourcePack,
            ContentKind::Mod,
            ContentKind::Shader,
            ContentKind::DataPack,
        ] {
            let root = tempfile::tempdir().unwrap();
            let store = InstanceStore::new(LauncherPaths::new(root.path()));
            let mut instance = Instance::new("test".into(), "1.21.1".into());
            instance.loader = Some("fabric".into());
            store.create(&instance).unwrap();
            let cache = root
                .path()
                .join(format!("cache/content/{}/{hash}", &hash[..2]));
            std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
            std::fs::write(cache, &bytes).unwrap();
            let server = Server::new(HashMap::new());
            let api = server.api();
            api.remember_release(
                Provider::Modrinth,
                Release {
                    id: "zip".into(),
                    project: "pack".into(),
                    name: "v1".into(),
                    channel: "release".into(),
                    published: String::new(),
                    game_versions: vec!["1.21.1".into()],
                    loaders: vec!["minecraft".into()],
                    file: Some(DownloadFile {
                        name: "pack.zip".into(),
                        url: "https://cdn.modrinth.com/pack.zip".into(),
                        sha1: hash.clone(),
                        size: bytes.len() as u64,
                    }),
                    required: vec![],
                    incompatible: vec![],
                },
            );
            let mut plan = api
                .plan(
                    store.clone(),
                    "test".into(),
                    Compatibility::for_content(&instance, ContentKind::ResourcePack),
                    vec![chosen("pack", "zip")],
                )
                .await
                .unwrap();
            assert_eq!(plan.download_count(), 1);
            plan.compatibility = Compatibility::for_content(&instance, kind);
            let game = crate::game::GameLauncher::default();
            if running {
                game.mark_running("test");
            }
            let reservation = Arc::new(Mutex::new(if late || running {
                None
            } else {
                Some(game.reserve_modification("test").unwrap())
            }));
            let held = reservation.clone();
            let activity = game.clone();
            let result = install_controlled(
                plan,
                store.clone(),
                game.clone(),
                DownloadControl::default(),
                Arc::new(move |value| {
                    if late && value.phase == DownloadPhase::Installing {
                        let mut guard = held.lock().unwrap();
                        if guard.is_none() {
                            *guard = Some(activity.reserve_modification("test").unwrap());
                        }
                    }
                }),
            )
            .await;
            assert!(
                game.is_active("test"),
                "Installation must not clear another activity's reservation"
            );
            if running {
                // A running game never blocks the publication and keeps its PID.
                // (The fixture is a .zip, which the mods folder rejects by type.)
                assert!(matches!(
                    game.state("test"),
                    Some(crate::game::GameState::Running { .. })
                ));
                if kind == ContentKind::Mod {
                    if let Err(error) = &result {
                        assert_ne!(error, "Espera a que termine la operación actual");
                    }
                } else {
                    assert_eq!(result.unwrap(), 1, "{kind:?}");
                    let folder = store.directory("test").unwrap().join(kind.folder());
                    assert_eq!(std::fs::read(folder.join("pack.zip")).unwrap(), bytes);
                }
                continue;
            }
            if kind == ContentKind::ResourcePack {
                assert_eq!(result.unwrap(), 1);
                assert_eq!(
                    std::fs::read(
                        store
                            .directory("test")
                            .unwrap()
                            .join("resourcepacks/pack.zip")
                    )
                    .unwrap(),
                    bytes
                );
            } else {
                let error = result.unwrap_err();
                assert_eq!(error, "Espera a que termine la operación actual");
                assert!(
                    !store
                        .directory("test")
                        .unwrap()
                        .join(kind.folder())
                        .join("pack.zip")
                        .exists()
                );
            }
            drop(reservation.lock().unwrap().take());
            assert!(!game.is_active("test"));
        }
    }
}

#[tokio::test]
async fn global_browse_types_do_not_inherit_instance_filters() {
    for kind in BrowseType::ALL {
        let server = Server::new(HashMap::from([(
            "/search".into(),
            json!({"hits":[],"total_hits":0}),
        )]));
        server
            .api()
            .browse_search(
                Provider::Modrinth,
                kind,
                None,
                "example",
                0,
                SortOrder::Newest,
            )
            .await
            .unwrap();
        let query = server.query("/search");
        assert_eq!(
            serde_json::from_str::<Value>(&query["facets"]).unwrap(),
            json!([[format!("project_type:{}", kind.id())]])
        );
        assert_eq!(query["index"], "newest");
    }
    let server = Server::new(HashMap::from([(
        "/search".into(),
        json!({"hits":[],"total_hits":0}),
    )]));
    let resourcepack = Compatibility {
        kind: ContentKind::ResourcePack,
        ..compat()
    };
    server
        .api()
        .browse_search(
            Provider::Modrinth,
            BrowseType::ResourcePack,
            Some(&resourcepack),
            "",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap();
    let query = server.query("/search");
    assert_eq!(
        serde_json::from_str::<Value>(&query["facets"]).unwrap(),
        json!([["project_type:resourcepack"], ["versions:1.21.1"]])
    );
}

#[tokio::test]
async fn filtered_and_global_versions_have_separate_bounded_cache_entries() {
    let fabric = release("mod", "fabric", "2026-01-01", json!([]));
    let mut forge = release("mod", "forge", "2026-02-01", json!([]));
    forge["loaders"] = json!(["forge"]);
    let mut other_game = release("mod", "older-game", "2026-03-01", json!([]));
    other_game["game_versions"] = json!(["1.20.1"]);
    let server = Server::new(HashMap::from([
        ("/project/mod".into(), json!({"body":"# README"})),
        (
            "/project/mod/version".into(),
            json!([fabric, forge, other_game]),
        ),
    ]));
    let api = server.api();
    for _ in 0..2 {
        let filtered = api
            .browse_details(Provider::Modrinth, BrowseType::Mod, "mod", Some(&compat()))
            .await
            .unwrap();
        assert_eq!(filtered.versions.len(), 1);
        assert_eq!(filtered.versions[0].id, "fabric");
        let global = api
            .browse_details(Provider::Modrinth, BrowseType::Mod, "mod", None)
            .await
            .unwrap();
        assert_eq!(global.versions.len(), 3);
    }
    let query = server.query("/project/mod/version");
    assert_eq!(query["game_versions"], "[\"1.21.1\"]");
    assert_eq!(query["loaders"], "[\"fabric\"]");
    let requests = server.requests.lock().unwrap();
    let version_requests: Vec<_> = requests
        .iter()
        .filter(|r| r.starts_with("GET /project/mod/version?"))
        .collect();
    assert_eq!(
        version_requests.len(),
        2,
        "Cached versions should be reused without leaking filters"
    );
    assert!(version_requests[1].contains("include_changelog=false"));
    assert!(!version_requests[1].contains("game_versions="));
    assert!(!version_requests[1].contains("loaders="));
}

#[tokio::test]
async fn datapack_browsing_excludes_mod_wrappers_and_modpacks_keep_mrpack_files() {
    let wrapper = release("pack", "wrapper", "2026-01-01", json!([]));
    let mut datapack = release("pack", "data", "2026-02-01", json!([]));
    datapack["loaders"] = json!(["datapack"]);
    datapack["files"][0]["filename"] = json!("data.zip");
    let mut modpack = release("pack", "modpack", "2026-03-01", json!([]));
    modpack["files"][0]["filename"] = json!("pack.mrpack");
    let server = Server::new(HashMap::from([
        ("/project/pack".into(), json!({"body":"Pack"})),
        (
            "/project/pack/version".into(),
            json!([wrapper, datapack, modpack]),
        ),
    ]));
    let api = server.api();
    let data = api
        .browse_details(Provider::Modrinth, BrowseType::DataPack, "pack", None)
        .await
        .unwrap();
    assert_eq!(data.versions.len(), 1);
    assert_eq!(data.versions[0].file.as_ref().unwrap().name, "data.zip");
    let pack = api
        .browse_details(Provider::Modrinth, BrowseType::Modpack, "pack", None)
        .await
        .unwrap();
    assert_eq!(pack.versions[0].file.as_ref().unwrap().name, "pack.mrpack");
    api.remember_release(Provider::Modrinth, pack.versions[0].clone());
    let (_root, store) = instance();
    assert!(
        api.plan_roots(
            store,
            "test".into(),
            compat(),
            vec![chosen("pack", "modpack")]
        )
        .await
        .is_err_and(|error| error.contains("tipo de archivo")),
        "A modpack must never be installed as a mod"
    );
}

#[tokio::test]
async fn saving_a_catalog_file_rejects_untrusted_downloads_without_touching_destination() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("existing.zip");
    std::fs::write(&target, b"keep").unwrap();
    let file = DownloadFile {
        name: "file.zip".into(),
        url: "https://example.com/file.zip".into(),
        sha1: "a".repeat(40),
        size: 10,
    };
    assert!(
        save_download(Provider::Modrinth, file, target.clone())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn curseforge_global_types_discover_classes_and_filter_only_selected_instances() {
    let classes = json!({"data":[
        {"id":4471,"slug":"modpacks","name":"Modpacks"},
        {"id":12,"slug":"texture-packs","name":"Resource Packs"},
        {"id":99,"slug":"data-packs","name":"Data Packs"}
    ]});
    let server = Server::new(HashMap::from([
        ("/categories".into(), classes),
        (
            "/mods/search".into(),
            json!({"data":[],"pagination":{"totalCount":0}}),
        ),
    ]));
    let api = server.api();
    for kind in BrowseType::ALL {
        api.browse_search(
            Provider::CurseForge,
            kind,
            None,
            "example",
            0,
            SortOrder::Newest,
        )
        .await
        .unwrap();
        api.browse_search(
            Provider::CurseForge,
            kind,
            None,
            "example",
            0,
            SortOrder::Newest,
        )
        .await
        .unwrap();
    }
    let resourcepack = Compatibility {
        kind: ContentKind::ResourcePack,
        ..compat()
    };
    api.browse_search(
        Provider::CurseForge,
        BrowseType::ResourcePack,
        Some(&resourcepack),
        "",
        0,
        SortOrder::Relevance,
    )
    .await
    .unwrap();
    api.browse_search(
        Provider::CurseForge,
        BrowseType::Mod,
        Some(&compat()),
        "",
        0,
        SortOrder::Downloads,
    )
    .await
    .unwrap();
    {
        let requests = server.requests.lock().unwrap();
        let queries: Vec<HashMap<String, String>> = requests
            .iter()
            .filter(|request| request.starts_with("GET /mods/search?"))
            .map(|request| {
                reqwest::Url::parse(&format!(
                    "http://fixture{}",
                    request
                        .lines()
                        .next()
                        .unwrap()
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                ))
                .unwrap()
                .query_pairs()
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect()
            })
            .collect();
        for (query, class) in queries[..8]
            .iter()
            .zip(["6", "6", "4471", "4471", "12", "12", "99", "99"])
        {
            assert_eq!(query["classId"], class);
            assert_eq!(query["sortField"], "11");
            assert!(!query.contains_key("gameVersion"));
            assert!(!query.contains_key("modLoaderType"));
        }
        assert_eq!(queries[8]["gameVersion"], "1.21.1");
        assert!(!queries[8].contains_key("modLoaderType"));
        assert_eq!(queries[9]["modLoaderType"], "4");
        assert_eq!(
            requests
                .iter()
                .filter(|r| r.starts_with("GET /categories?"))
                .count(),
            3,
            "Class lookup is cached per type rather than repeated for every page"
        );
    }
    assert!(
        api.browse_search(
            Provider::CurseForge,
            BrowseType::Mod,
            None,
            "",
            usize::MAX,
            SortOrder::Newest
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn curseforge_global_versions_preserve_html_restrictions_and_isolate_filtered_cache() {
    let fabric = json!({"id":9,"modId":1,"displayName":"Fabric","fileName":"mod.jar",
        "fileDate":"2026-01-01","fileLength":10,"downloadUrl":null,
        "gameVersions":["1.21.1","Fabric"],"hashes":[],"releaseType":1});
    let mut pack = fabric.clone();
    pack["id"] = json!(10);
    pack["fileName"] = json!("pack.zip");
    pack["gameVersions"] = json!(["1.20.1", "Forge"]);
    pack["downloadUrl"] = json!("https://mediafilez.forgecdn.net/files/1/10/pack.zip");
    pack["hashes"] = json!([{"algo":1,"value":"a".repeat(40)}]);
    let server = Server::new(HashMap::from([
        (
            "/mods/1/description".into(),
            json!({"data":"<h2>README</h2>"}),
        ),
        (
            "/mods/1/files".into(),
            json!({"data":[fabric,pack],"pagination":{"totalCount":2}}),
        ),
    ]));
    let api = server.api();
    for _ in 0..2 {
        let filtered = api
            .browse_details(Provider::CurseForge, BrowseType::Mod, "1", Some(&compat()))
            .await
            .unwrap();
        assert!(filtered.html);
        assert_eq!(filtered.versions.len(), 1);
        assert!(
            filtered.versions[0].file.is_none(),
            "Restricted files must stay unavailable"
        );
        let global = api
            .browse_details(Provider::CurseForge, BrowseType::Modpack, "1", None)
            .await
            .unwrap();
        assert_eq!(global.versions.len(), 2);
        assert_eq!(global.versions[1].file.as_ref().unwrap().name, "pack.zip");
    }
    let requests = server.requests.lock().unwrap();
    let versions: Vec<_> = requests
        .iter()
        .filter(|r| r.starts_with("GET /mods/1/files?"))
        .collect();
    assert_eq!(
        versions.len(),
        2,
        "Global/filtered versions have separate reusable cache entries"
    );
    assert!(versions[0].contains("gameVersion=1.21.1"));
    assert!(versions[0].contains("modLoaderType=4"));
    assert!(!versions[1].contains("gameVersion="));
    assert!(!versions[1].contains("modLoaderType="));
}

#[tokio::test]
async fn saving_checks_the_selected_providers_cdn_before_touching_the_destination() {
    let root = tempfile::tempdir().unwrap();
    let file = DownloadFile {
        name: "pack.zip".into(),
        size: 10,
        sha1: "a".repeat(40),
        url: "https://mediafilez.forgecdn.net/files/1/10/pack.zip".into(),
    };
    assert!(check_files(&file, Provider::CurseForge).is_ok());
    assert!(
        save_download(
            Provider::Modrinth,
            file,
            root.path().join("wrong-provider.zip")
        )
        .await
        .is_err()
    );
    let file = DownloadFile {
        name: "pack.zip".into(),
        size: 10,
        sha1: "a".repeat(40),
        url: "https://cdn.modrinth.com/pack.zip".into(),
    };
    assert!(
        save_download(
            Provider::CurseForge,
            file,
            root.path().join("wrong-provider.zip")
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn several_categories_are_required_excluded_and_grouped_per_provider() {
    let server = Server::new(HashMap::from([
        (
            "/tag/category".into(),
            json!([
                {"name":"low","project_type":"mod","header":"performance impact"},
                {"name":"magic","project_type":"mod","header":"categories"},
                {"name":"adventure","project_type":"mod","header":"categories"},
                {"name":"cursed","project_type":"mod","header":"categories"},
                {"name":"iris","project_type":"mod","header":"features"}
            ]),
        ),
        ("/search".into(), json!({"hits":[],"total_hits":0})),
        (
            "/categories".into(),
            json!({"data":[
                {"id":6,"name":"Mods","slug":"mc-mods","isClass":true,"classId":6},
                {"id":406,"name":"World Gen","slug":"world-gen","classId":6},
                {"id":407,"name":"Magic","slug":"magic","classId":6}
            ]}),
        ),
        (
            "/mods/search".into(),
            json!({"data":[],"pagination":{"totalCount":0}}),
        ),
    ]));
    let api = server.api();
    let groups: Vec<_> = api
        .categories(Provider::Modrinth, BrowseType::Mod)
        .await
        .unwrap()
        .iter()
        .map(|c| (c.group.clone().unwrap(), c.id.clone()))
        .collect();
    let groups: Vec<_> = groups
        .iter()
        .map(|(g, i)| (g.as_str(), i.as_str()))
        .collect();
    assert_eq!(
        groups,
        [
            ("categories", "adventure"),
            ("categories", "cursed"),
            ("categories", "magic"),
            ("features", "iris"),
            ("performance impact", "low"),
        ]
    );
    let search = |provider, terms: Vec<CategoryTerm>| {
        let api = &api;
        async move {
            api.browse_filtered_search(
                provider,
                BrowseFilter {
                    kind: BrowseType::Mod,
                    compatibility: None,
                    categories: &terms,
                    environment: None,
                },
                "",
                0,
                SortOrder::Relevance,
            )
            .await
        }
    };
    search(
        Provider::Modrinth,
        vec![
            term("adventure", false),
            term("magic", false),
            term("cursed", true),
        ],
    )
    .await
    .unwrap();
    let facets: Vec<Vec<String>> =
        serde_json::from_str(&server.query("/search")["facets"]).unwrap();
    for facet in [
        "categories:adventure",
        "categories:magic",
        "categories!=cursed",
    ] {
        assert!(facets.contains(&vec![facet.into()]), "{facets:?}");
    }
    search(
        Provider::CurseForge,
        vec![term("406", false), term("407", false)],
    )
    .await
    .unwrap();
    let cf = server.query("/mods/search");
    assert_eq!(cf["categoryIds"], "[406,407]");
    assert!(!cf.contains_key("categoryId"));
    assert!(
        search(Provider::CurseForge, vec![term("406", true)])
            .await
            .err()
            .unwrap()
            .contains("excluir")
    );
    let many = (0..11).map(|_| term("magic", false)).collect();
    assert!(search(Provider::Modrinth, many).await.is_err());
    assert!(
        api.categories(Provider::CurseForge, BrowseType::Mod)
            .await
            .unwrap()
            .iter()
            .all(|c| c.group.is_none())
    );
}

#[tokio::test]
async fn categories_are_scoped_cached_and_combined_with_instance_filters() {
    let server = Server::new(HashMap::from([
        (
            "/tag/category".into(),
            json!([
                {"name":"world-generation","project_type":"mod"},
                {"name":"adventure","project_type":"modpack"},
                {"name":"16x","project_type":"resourcepack"},
                {"name":"utility","project_type":"datapack"}
            ]),
        ),
        ("/search".into(), json!({"hits":[],"total_hits":0})),
        (
            "/categories".into(),
            json!({"data":[
                {"id":6,"name":"Mods","slug":"mc-mods","isClass":true,"classId":6},
                {"id":12,"name":"Resource Packs","slug":"texture-packs","isClass":true,"classId":12},
                {"id":406,"name":"World Gen","slug":"world-gen","classId":6},
                {"id":16,"name":"16x","slug":"16x","classId":12}
            ]}),
        ),
        (
            "/mods/search".into(),
            json!({"data":[],"pagination":{"totalCount":0}}),
        ),
    ]));
    let api = server.api();
    for provider in [Provider::Modrinth, Provider::CurseForge] {
        let categories = api.categories(provider, BrowseType::Mod).await.unwrap();
        assert_eq!(categories.len(), 1);
        let cached = api.categories(provider, BrowseType::Mod).await.unwrap();
        assert!(Arc::ptr_eq(&categories, &cached));
        api.browse_filtered_search(
            provider,
            BrowseFilter {
                kind: BrowseType::Mod,
                compatibility: Some(&BrowseCompatibility::from_instance_filter(&compat())),
                categories: &[term(&categories[0].id, false)],
                environment: None,
            },
            "example",
            20,
            SortOrder::Downloads,
        )
        .await
        .unwrap();
        assert!(
            api.browse_filtered_search(
                provider,
                BrowseFilter {
                    kind: BrowseType::Mod,
                    compatibility: None,
                    categories: &[term("16x", false)],
                    environment: None,
                },
                "",
                0,
                SortOrder::Relevance
            )
            .await
            .is_err()
        );
        let packs = api
            .categories(provider, BrowseType::ResourcePack)
            .await
            .unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].label, "16x");
    }
    let mr = server.query("/search");
    let facets: Vec<Vec<String>> = serde_json::from_str(&mr["facets"]).unwrap();
    assert!(facets.contains(&vec!["categories:world-generation".into()]));
    assert!(facets.contains(&vec![format!("versions:{}", compat().minecraft)]));
    assert!(facets.contains(&vec!["categories:fabric".into()]));
    assert_eq!(mr["offset"], "20");
    let cf = server.query("/mods/search");
    assert_eq!(cf["categoryId"], "406");
    assert_eq!(cf["classId"], "6");
    assert_eq!(cf["gameVersion"], compat().minecraft);
    assert_eq!(cf["modLoaderType"], "4");
    assert_eq!(cf["index"], "20");
    let requests = server.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.starts_with("GET /tag/category "))
            .count(),
        2
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.starts_with("GET /categories?") && !r.contains("classesOnly"))
            .count(),
        2
    );
}

#[tokio::test]
async fn manual_version_loader_filters_apply_to_search_files_and_cache() {
    for provider in [Provider::Modrinth, Provider::CurseForge] {
        let fabric = release("mod", "fabric", "2026-01-01", json!([]));
        let mut forge = release("mod", "forge", "2026-02-01", json!([]));
        forge["loaders"] = json!(["forge"]);
        let mut old = release("mod", "old", "2026-03-01", json!([]));
        old["game_versions"] = json!(["1.20.1"]);
        let cf_files: Vec<_> = [
            (1, "1.21.1", "Fabric"),
            (2, "1.21.1", "Forge"),
            (3, "1.20.1", "Fabric"),
        ]
        .into_iter()
        .map(|(id, minecraft, loader)| {
            json!({
                "id": id, "modId": 1, "displayName": id.to_string(), "fileName": "mod.jar",
                "fileDate": "2026-01-01", "fileLength": 10, "downloadUrl": null,
                "gameVersions": [minecraft, loader], "hashes": [], "releaseType": 1
            })
        })
        .collect();
        let server = Server::new(HashMap::from([
            ("/search".into(), json!({"hits": [], "total_hits": 0})),
            (
                "/mods/search".into(),
                json!({"data": [], "pagination": {"totalCount": 0}}),
            ),
            ("/project/mod".into(), json!({"body": "README"})),
            ("/project/mod/version".into(), json!([fabric, forge, old])),
            ("/mods/1/description".into(), json!({"data": "README"})),
            (
                "/mods/1/files".into(),
                json!({"data": cf_files, "pagination": {"totalCount": 3}}),
            ),
        ]));
        let api = server.api();
        let project = if provider == Provider::Modrinth {
            "mod"
        } else {
            "1"
        };
        let path = if provider == Provider::Modrinth {
            "/project/mod/version"
        } else {
            "/mods/1/files"
        };
        let cases = vec![
            (BrowseCompatibility::default(), 3),
            (
                BrowseCompatibility {
                    minecraft: Some("1.21.1".into()),
                    loader: None,
                },
                2,
            ),
            (
                BrowseCompatibility {
                    minecraft: Some("1.21.1".into()),
                    loader: Some("fabric".into()),
                },
                1,
            ),
            (
                BrowseCompatibility {
                    minecraft: Some("1.20.1".into()),
                    loader: Some("fabric".into()),
                },
                1,
            ),
            (
                BrowseCompatibility {
                    minecraft: None,
                    loader: Some("fabric".into()),
                },
                2,
            ),
        ];
        for (filter, count) in &cases {
            api.browse_filtered_search(
                provider,
                BrowseFilter {
                    kind: BrowseType::Mod,
                    compatibility: Some(filter),
                    categories: &[],
                    environment: None,
                },
                "",
                0,
                SortOrder::Relevance,
            )
            .await
            .unwrap();
            let first = api
                .browse_filtered_details(provider, BrowseType::Mod, project, Some(filter))
                .await
                .unwrap();
            assert_eq!(first.versions.len(), *count, "{provider:?}, {filter:?}");
            let cached = api
                .browse_filtered_details(provider, BrowseType::Mod, project, Some(filter))
                .await
                .unwrap();
            assert!(Arc::ptr_eq(&first.versions, &cached.versions));
        }
        let requests = server.requests.lock().unwrap();
        let versions: Vec<_> = requests
            .iter()
            .filter(|r| r.starts_with(&format!("GET {path}?")))
            .collect();
        assert_eq!(
            versions.len(),
            cases.len(),
            "Each filter has its own cached release list"
        );
        for (request, (filter, _)) in versions.iter().zip(&cases) {
            let target = request
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            let params: HashMap<_, _> = reqwest::Url::parse(&format!("http://fixture{target}"))
                .unwrap()
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            if provider == Provider::Modrinth {
                assert_eq!(
                    params.get("game_versions"),
                    filter
                        .minecraft
                        .as_ref()
                        .map(|v| serde_json::to_string(&[v]).unwrap())
                        .as_ref()
                );
                assert_eq!(
                    params.get("loaders"),
                    filter
                        .loader
                        .as_ref()
                        .map(|v| serde_json::to_string(&[v]).unwrap())
                        .as_ref()
                );
            } else {
                assert_eq!(params.get("gameVersion"), filter.minecraft.as_ref());
                assert_eq!(
                    params.get("modLoaderType").map(String::as_str),
                    filter.loader.as_ref().map(|_| "4")
                );
            }
        }
        let search_path = if provider == Provider::Modrinth {
            "/search"
        } else {
            "/mods/search"
        };
        let searches: Vec<_> = requests
            .iter()
            .filter(|r| r.starts_with(&format!("GET {search_path}?")))
            .collect();
        for (request, (filter, _)) in searches.iter().zip(&cases) {
            let target = request
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            let params: HashMap<_, _> = reqwest::Url::parse(&format!("http://fixture{target}"))
                .unwrap()
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            if provider == Provider::Modrinth {
                let facets: Vec<Vec<String>> = serde_json::from_str(&params["facets"]).unwrap();
                assert_eq!(
                    facets.iter().flatten().any(|f| f.starts_with("versions:")),
                    filter.minecraft.is_some()
                );
                assert_eq!(
                    facets.iter().flatten().any(|f| f == "categories:fabric"),
                    filter.loader.is_some()
                );
            } else {
                assert_eq!(params.get("gameVersion"), filter.minecraft.as_ref());
                if filter.minecraft.is_none() && filter.loader.is_some() {
                    assert_eq!(
                        params.get("modLoaderTypes").map(String::as_str),
                        Some("[4]")
                    );
                    assert!(!params.contains_key("modLoaderType"));
                    continue;
                }
                assert_eq!(
                    params.get("modLoaderType").map(String::as_str),
                    filter.loader.as_ref().map(|_| "4")
                );
            }
        }
    }
}

#[tokio::test]
async fn manual_filters_reject_invalid_input_before_network() {
    let server = Server::new(HashMap::new());
    let api = server.api();
    for filter in [
        BrowseCompatibility {
            minecraft: Some(String::new()),
            loader: None,
        },
        BrowseCompatibility {
            minecraft: Some("1.21.1".into()),
            loader: Some("arbitrary".into()),
        },
    ] {
        assert!(
            api.browse_filtered_search(
                Provider::CurseForge,
                BrowseFilter {
                    kind: BrowseType::Mod,
                    compatibility: Some(&filter),
                    categories: &[term("must-not-fetch", false)],
                    environment: None,
                },
                "",
                0,
                SortOrder::Relevance
            )
            .await
            .is_err()
        );
        assert!(
            api.browse_filtered_details(Provider::CurseForge, BrowseType::Mod, "1", Some(&filter))
                .await
                .is_err()
        );
    }
    assert!(server.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn packs_ignore_manual_modloader_but_modpacks_filter_it() {
    let mut resource = release("pack", "resource", "2026-01-01", json!([]));
    resource["loaders"] = json!(["minecraft"]);
    let server = Server::new(HashMap::from([
        ("/search".into(), json!({"hits": [], "total_hits": 0})),
        ("/project/pack".into(), json!({"body": "Pack"})),
        ("/project/pack/version".into(), json!([resource])),
    ]));
    let api = server.api();
    let filter = BrowseCompatibility {
        minecraft: Some("1.21.1".into()),
        loader: Some("fabric".into()),
    };
    let details = api
        .browse_filtered_details(
            Provider::Modrinth,
            BrowseType::ResourcePack,
            "pack",
            Some(&filter),
        )
        .await
        .unwrap();
    assert_eq!(details.versions.len(), 1);
    let query = server.query("/project/pack/version");
    assert!(!query.contains_key("loaders"));
    for kind in [
        BrowseType::ResourcePack,
        BrowseType::DataPack,
        BrowseType::Modpack,
    ] {
        api.browse_filtered_search(
            Provider::Modrinth,
            BrowseFilter {
                kind,
                compatibility: Some(&filter),
                categories: &[],
                environment: None,
            },
            "",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap();
    }
    let requests = server.requests.lock().unwrap();
    let searches: Vec<_> = requests
        .iter()
        .filter(|r| r.starts_with("GET /search?"))
        .collect();
    assert_eq!(searches.len(), 3);
    for (index, request) in searches.iter().enumerate() {
        assert_eq!(request.contains("categories%3Afabric"), index == 2);
    }
}
