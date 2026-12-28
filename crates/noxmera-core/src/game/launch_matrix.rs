//! Opt-in end-to-end check: prepares and starts real Minecraft for a matrix of
//! versions, loaders and Modrinth modpacks, waits until the client finishes
//! loading (sound engine or block atlas in its output) and closes it again.
//!
//! Everything lives in `NOXMERA_LAUNCH_MATRIX_DIR` (reused between runs as a
//! download cache) or a temporary folder. When that folder already has a signed-in
//! account (a real launcher data folder), the launch uses it exactly like the app;
//! otherwise a local fake profile is saved. Case instances are named `Matrix …`;
//! `NOXMERA_LAUNCH_MATRIX_EXISTING=1` also launches the folder's other instances.
//! Windows open on the desktop while it runs. Filter cases with
//! `NOXMERA_LAUNCH_MATRIX_ONLY` (comma-separated substrings of the case names).
use super::{GameLauncher, LaunchError, PreparationCallback};
use crate::{
    Instance, InstanceStore, LauncherPaths,
    accounts::{AccountStore, MinecraftProfile},
    auth::AuthService,
    mod_catalog::{
        BrowseCompatibility, BrowseFilter, BrowseType, CatalogApi, ChosenMod, DownloadControl,
        Provider, SortOrder, modpack,
    },
};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

enum Source {
    Plain {
        minecraft: &'static str,
        loader: Option<crate::loaders::Loader>,
    },
    /// A Modrinth pack by project and optional release id.
    Pack {
        project: &'static str,
        release: Option<&'static str>,
        minecraft: &'static str,
        loader: &'static str,
    },
    /// The most downloaded Modrinth pack for a version/loader.
    TopPack {
        minecraft: &'static str,
        loader: &'static str,
    },
    /// An instance that already exists in the data folder.
    Existing(String),
}

fn cases() -> Vec<(String, Source)> {
    use crate::loaders::Loader::*;
    let plain = |minecraft, loader| Source::Plain { minecraft, loader };
    let top = |minecraft, loader| Source::TopPack { minecraft, loader };
    let list = vec![
        ("vanilla-1.7.10", plain("1.7.10", None)),
        ("vanilla-1.12.2", plain("1.12.2", None)),
        ("vanilla-1.16.5", plain("1.16.5", None)),
        ("vanilla-1.18.2", plain("1.18.2", None)),
        ("vanilla-1.20.1", plain("1.20.1", None)),
        ("vanilla-1.21.1", plain("1.21.1", None)),
        ("vanilla-latest", plain("latest", None)),
        ("forge-1.7.10", plain("1.7.10", Some(Forge))),
        ("forge-1.8.9", plain("1.8.9", Some(Forge))),
        ("forge-1.12.2", plain("1.12.2", Some(Forge))),
        ("forge-1.16.5", plain("1.16.5", Some(Forge))),
        ("forge-1.18.2", plain("1.18.2", Some(Forge))),
        ("forge-1.20.1", plain("1.20.1", Some(Forge))),
        ("neoforge-1.20.1", plain("1.20.1", Some(NeoForge))),
        ("neoforge-1.21.1", plain("1.21.1", Some(NeoForge))),
        ("fabric-1.16.5", plain("1.16.5", Some(Fabric))),
        ("fabric-1.20.1", plain("1.20.1", Some(Fabric))),
        ("fabric-latest", plain("latest", Some(Fabric))),
        ("quilt-1.20.1", plain("1.20.1", Some(Quilt))),
        (
            "pack-1.8-pvp-forge-1.8.9",
            Source::Pack {
                project: "9C9Ggaka",
                release: Some("UmTbNCcZ"),
                minecraft: "1.8.9",
                loader: "forge",
            },
        ),
        (
            "pack-fabulously-optimized-1.21.1",
            Source::Pack {
                project: "fabulously-optimized",
                release: None,
                minecraft: "1.21.1",
                loader: "fabric",
            },
        ),
        ("pack-top-forge-1.12.2", top("1.12.2", "forge")),
        ("pack-top-forge-1.16.5", top("1.16.5", "forge")),
        ("pack-top-fabric-1.18.2", top("1.18.2", "fabric")),
        ("pack-top-forge-1.20.1", top("1.20.1", "forge")),
        ("pack-top-neoforge-1.21.1", top("1.21.1", "neoforge")),
    ];
    list.into_iter().map(|(n, s)| (n.to_owned(), s)).collect()
}

/// Answers the launcher's session check with a fixed local profile.
fn profile_server(stop: Arc<AtomicBool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
                if stream.read_exact(&mut byte).is_err() {
                    break;
                }
                request.push(byte[0]);
            }
            let body = br#"{"id":"0123456789abcdef0123456789abcdef","name":"Matrix","skins":[]}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });
    format!("{base}/profile")
}

/// Create (or reuse) the instance for a case and return its name.
async fn prepare(
    store: &InstanceStore,
    case: &str,
    source: &Source,
    state: &mut BTreeMap<String, String>,
) -> Result<String, String> {
    if let Some(existing) = state.get(case)
        && store.load(existing).is_ok()
    {
        return Ok(existing.clone());
    }
    let name = match source {
        Source::Existing(name) => return Ok(name.clone()),
        Source::Plain { minecraft, loader } => {
            let name = format!("Matrix {case}");
            let minecraft = if *minecraft == "latest" {
                crate::minecraft::version_catalog().await?.latest.release
            } else {
                (*minecraft).to_owned()
            };
            let mut instance = Instance::new(name.clone(), minecraft.clone());
            if let Some(loader) = loader {
                let versions = crate::loaders::versions(*loader, &minecraft).await?;
                let version = versions
                    .first()
                    .ok_or_else(|| format!("no {} version for {minecraft}", loader.label()))?;
                println!("  {} {version}", loader.label());
                instance.loader = loader.key().map(str::to_owned);
                instance.loader_version = Some(version.clone());
            }
            if store.load(&name).is_err() {
                store.create(&instance).map_err(|e| e.to_string())?;
            }
            name
        }
        Source::Pack {
            project,
            release,
            minecraft,
            loader,
        } => install_pack(store, case, project, *release, minecraft, loader).await?,
        Source::TopPack { minecraft, loader } => {
            let api = CatalogApi::new(store.paths());
            let compatibility = BrowseCompatibility {
                minecraft: Some((*minecraft).into()),
                loader: Some((*loader).into()),
            };
            let page = api
                .browse_filtered_search(
                    Provider::Modrinth,
                    BrowseFilter {
                        kind: BrowseType::Modpack,
                        compatibility: Some(&compatibility),
                        categories: &[],
                        environment: None,
                    },
                    "",
                    0,
                    SortOrder::Downloads,
                )
                .await?;
            let project = page
                .projects
                .first()
                .ok_or_else(|| format!("no {loader} {minecraft} pack"))?;
            println!("  top pack: {} ({})", project.title, project.id);
            install_pack(store, case, &project.id.clone(), None, minecraft, loader).await?
        }
    };
    state.insert(case.to_owned(), name.clone());
    Ok(name)
}

async fn install_pack(
    store: &InstanceStore,
    case: &str,
    project: &str,
    release: Option<&str>,
    minecraft: &str,
    loader: &str,
) -> Result<String, String> {
    let api = CatalogApi::new(store.paths());
    let filter = BrowseCompatibility {
        minecraft: Some(minecraft.into()),
        loader: Some(loader.into()),
    };
    let details = api
        .browse_filtered_details(
            Provider::Modrinth,
            BrowseType::Modpack,
            project,
            Some(&filter),
        )
        .await?;
    let found = details
        .versions
        .iter()
        .find(|r| release.is_none_or(|id| r.id == id) && r.file.is_some())
        .ok_or("no compatible pack release")?;
    println!("  pack release: {} / {}", found.id, found.name);
    let instance = modpack::install(
        store.clone(),
        ChosenMod {
            provider: Provider::Modrinth,
            project: found.project.clone(),
            version: found.id.clone(),
            // The title names the new instance; keep the matrix's ones together.
            title: format!("Matrix {case}"),
            icon: None,
        },
        found.file.clone().unwrap(),
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await?;
    println!("  installed as '{}'", instance.name);
    Ok(instance.name)
}

/// Read the game's output of this launch and decide how loading went.
fn outcome(directory: &Path, since: SystemTime) -> Option<Result<(), String>> {
    let mut text = String::new();
    for file in ["noxmera-launch.log", "logs/latest.log"] {
        let path = directory.join(file);
        let fresh = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified >= since);
        if fresh && let Ok(bytes) = std::fs::read(&path) {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    // Forge 1.7.10 prints a "Loading screen debug info" report that is not a
    // crash; only a new file under crash-reports counts.
    let crash = std::fs::read_dir(directory.join("crash-reports"))
        .into_iter()
        .flatten()
        .flatten()
        .find(|entry| {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|modified| modified >= since)
        });
    if let Some(crash) = crash {
        let report = std::fs::read_to_string(crash.path()).unwrap_or_default();
        let line = report
            .lines()
            .find(|l| l.starts_with("Description:"))
            .unwrap_or("crash report")
            .to_owned();
        return Some(Err(format!(
            "{line} ({})",
            crash.file_name().to_string_lossy()
        )));
    }
    (text.contains("Sound engine started")
        || text.contains("textures/atlas/blocks.png-atlas")
        || text.contains("Created: 1024x"))
    .then_some(Ok(()))
}

/// The last useful lines of the game's output, for failure reports.
fn tail(directory: &Path) -> String {
    let text = std::fs::read(directory.join("noxmera-launch.log"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

async fn launch(
    launcher: &GameLauncher,
    store: &InstanceStore,
    auth: &AuthService,
    name: &str,
) -> Result<super::StartedGame, LaunchError> {
    let progress: PreparationCallback = Arc::new(|_| {});
    launcher
        .launch_with_auth(store.clone(), name.into(), progress, auth.clone())
        .await
}

async fn run(
    launcher: &GameLauncher,
    store: &InstanceStore,
    auth: &AuthService,
    name: &str,
    timeout: Duration,
) -> Result<Duration, String> {
    let started_at = Instant::now();
    let since = SystemTime::now() - Duration::from_secs(2);
    let mut attempt = launch(launcher, store, auth, name).await;
    if let Err(LaunchError::JavaRequired { requirement, .. }) = &attempt {
        // What the app's Java recovery does: install a compatible runtime, retry.
        println!("  installing Java {}", requirement.major);
        let packages = crate::java::available_packages(requirement).await?;
        let package = packages
            .iter()
            .find(|p| p.distribution == "temurin")
            .or(packages.first())
            .ok_or("no Java package")?
            .clone();
        crate::java::install(store.paths().clone(), requirement.clone(), package).await?;
        attempt = launch(launcher, store, auth, name).await;
    }
    let mut started = attempt.map_err(|e| e.to_string())?;
    println!(
        "  started pid {} after {:.0} s",
        started.pid,
        started_at.elapsed().as_secs_f32()
    );
    let directory = store.directory(name).map_err(|e| e.to_string())?;
    let loaded = loop {
        if let Ok(result) = started.exit.try_recv() {
            break Err(format!(
                "game exited before loading: {result:?}\n{}",
                tail(&directory)
            ));
        }
        if let Some(result) = outcome(&directory, since) {
            break result.map_err(|e| format!("{e}\n{}", tail(&directory)));
        }
        if started_at.elapsed() > timeout {
            break Err(format!(
                "timed out waiting for the client to load\n{}",
                tail(&directory)
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let elapsed = started_at.elapsed();
    // Let the title screen settle a moment, so late errors still show up.
    if loaded.is_ok() {
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    if launcher.is_active(name) {
        let _ = launcher.kill(name).await;
        let _ = tokio::time::timeout(Duration::from_secs(30), &mut started.exit).await;
    }
    loaded.map(|()| elapsed)
}

/// The folder's account, or a local fake profile.
fn sign_in(paths: &LauncherPaths, stop: &Arc<AtomicBool>) -> AuthService {
    let accounts = AccountStore::new(paths.clone());
    let snapshot = accounts.load().unwrap();
    if snapshot.profile.is_some() {
        println!("using the folder's signed-in account");
        AuthService::default()
    } else {
        accounts
            .save(
                &MinecraftProfile {
                    name: "Matrix".into(),
                    uuid: "0123456789abcdef0123456789abcdef".into(),
                    skin_url: String::new(),
                    access_token: "FAKE-TOKEN".into(),
                    refresh_token: None,
                },
                &snapshot.revision,
            )
            .unwrap();
        AuthService::profile_at(profile_server(stop.clone()))
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "Downloads several GB and opens real Minecraft windows; run explicitly"]
async fn live_launch_matrix() {
    let temporary = tempfile::tempdir().unwrap();
    let root = std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary.path().to_path_buf());
    std::fs::create_dir_all(&root).unwrap();
    let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
    let paths = LauncherPaths::new(&root).with_folders(settings.folders.clone());
    let store = InstanceStore::new(paths.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let auth = sign_in(&paths, &stop);
    let launcher = GameLauncher::default();
    let only: Vec<String> = std::env::var("NOXMERA_LAUNCH_MATRIX_ONLY")
        .map(|v| v.split(',').map(|s| s.trim().to_owned()).collect())
        .unwrap_or_default();
    let state_path = root.join("launch-matrix-state.json");
    let mut state: BTreeMap<String, String> = std::fs::read(&state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut all = cases();
    if std::env::var_os("NOXMERA_LAUNCH_MATRIX_EXISTING").is_some() {
        let page = store.list_page(0, 100).unwrap();
        let ours: Vec<_> = state.values().cloned().collect();
        for instance in page.instances {
            if !instance.name.starts_with("Matrix ") && !ours.contains(&instance.name) {
                all.push((
                    format!("existing-{}", instance.name),
                    Source::Existing(instance.name),
                ));
            }
        }
    }
    let report_path = root.join("launch-matrix-report.json");
    let mut report = Vec::new();
    for (case, source) in all {
        if !only.is_empty() && !only.iter().any(|o| case.contains(o.as_str())) {
            continue;
        }
        println!("== {case}");
        let timeout = if matches!(source, Source::Plain { .. }) {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(900)
        };
        let prepared = prepare(&store, &case, &source, &mut state).await;
        let _ = std::fs::write(&state_path, serde_json::to_vec_pretty(&state).unwrap());
        let result = match &prepared {
            Ok(instance) => run(&launcher, &store, &auth, instance, timeout).await,
            Err(error) => Err(format!("prepare: {error}")),
        };
        match &result {
            Ok(elapsed) => println!("  OK in {:.0} s", elapsed.as_secs_f32()),
            Err(error) => println!("  FAILED: {error}"),
        }
        report.push(serde_json::json!({
            "case": case,
            "instance": prepared.as_ref().ok(),
            "ok": result.is_ok(),
            "seconds": result.as_ref().map(|d| d.as_secs()).ok(),
            "error": result.as_ref().err(),
        }));
        let _ = std::fs::write(&report_path, serde_json::to_vec_pretty(&report).unwrap());
    }
    stop.store(true, Ordering::Relaxed);
    let failed: Vec<_> = report.iter().filter(|r| r["ok"] == false).collect();
    assert!(failed.is_empty(), "failed cases: {failed:#?}");
}

/// Download the newest compatible Modrinth release of `project` into `mods`.
async fn add_mod(
    store: &InstanceStore,
    name: &str,
    project: &str,
    minecraft: &str,
    loader: &str,
    index: usize,
) -> Result<String, String> {
    let api = CatalogApi::new(store.paths());
    let filter = BrowseCompatibility {
        minecraft: Some(minecraft.into()),
        loader: Some(loader.into()),
    };
    let details = api
        .browse_filtered_details(Provider::Modrinth, BrowseType::Mod, project, Some(&filter))
        .await?;
    let file = details
        .versions
        .iter()
        .filter_map(|release| release.file.clone())
        .nth(index)
        .ok_or("no compatible mod release")?;
    let mods = store
        .directory(name)
        .map_err(|e| e.to_string())?
        .join("mods");
    std::fs::create_dir_all(&mods).map_err(|e| e.to_string())?;
    crate::network::download_file(crate::network::client(), &file.url, &mods.join(&file.name))
        .await?;
    Ok(file.name)
}

/// Opt-in: break instances on purpose (a mod without its dependencies), then let
/// the crash assistant find and install what is missing until the game loads.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Opens real Minecraft windows on purpose broken instances; run explicitly"]
async fn live_crash_assistant() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
    let store = InstanceStore::new(LauncherPaths::new(&root).with_folders(settings.folders));
    assert!(
        AccountStore::new(store.paths().clone())
            .load()
            .unwrap()
            .profile
            .is_some()
    );
    let auth = AuthService::default();
    let launcher = GameLauncher::default();
    let api = CatalogApi::new(store.paths());
    type Case = (
        &'static str,
        &'static str,
        crate::loaders::Loader,
        &'static str,
    );
    let cases: [Case; 4] = [
        (
            "fabric-sodium-extra",
            "1.21.1",
            crate::loaders::Loader::Fabric,
            "sodium-extra",
        ),
        (
            "fabric-zoomify",
            "1.20.1",
            crate::loaders::Loader::Fabric,
            "zoomify",
        ),
        ("forge-rei", "1.20.1", crate::loaders::Loader::Forge, "rei"),
        (
            "neoforge-backpacks",
            "1.21.1",
            crate::loaders::Loader::NeoForge,
            "sophisticated-backpacks",
        ),
    ];
    let only: Vec<String> = std::env::var("NOXMERA_LAUNCH_MATRIX_ONLY")
        .map(|v| v.split(',').map(|s| s.trim().to_owned()).collect())
        .unwrap_or_default();
    let mut failures = Vec::new();
    for (case, minecraft, loader, project) in cases {
        if !only.is_empty() && !only.iter().any(|o| case.contains(o.as_str())) {
            continue;
        }
        let name = format!("Matrix crash-{case}");
        println!("== {name}");
        if store.load(&name).is_err() {
            let mut instance = Instance::new(name.clone(), minecraft.into());
            let version = crate::loaders::versions(loader, minecraft).await.unwrap()[0].clone();
            instance.loader = loader.key().map(str::to_owned);
            instance.loader_version = Some(version);
            store.create(&instance).unwrap();
            let file = add_mod(&store, &name, project, minecraft, loader.key().unwrap(), 0)
                .await
                .unwrap();
            println!("  mod {file} (dependencies left out on purpose)");
        }
        let compatibility =
            crate::mod_catalog::Compatibility::from_instance(&store.load(&name).unwrap().instance);
        let directory = store.directory(&name).unwrap();
        let mut loaded = false;
        for round in 1..=4 {
            let since = SystemTime::now() - Duration::from_secs(2);
            let started_at = Instant::now();
            let mut started = launch(&launcher, &store, &auth, &name).await.unwrap();
            // Loaded, crashed/exited, or the loader's error window (it stays open).
            let mut code = None;
            let loader_error = loop {
                if let Ok(result) = started.exit.try_recv() {
                    code = result.ok();
                    break true;
                }
                if matches!(outcome(&directory, since), Some(Ok(()))) {
                    loaded = true;
                    break false;
                }
                if crate::crash_analysis::analyze(&directory, false).failed(false) {
                    break true;
                }
                if started_at.elapsed() > Duration::from_secs(300) {
                    break true;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            };
            if launcher.is_active(&name) {
                let _ = launcher.kill(&name).await;
                let _ = tokio::time::timeout(Duration::from_secs(30), &mut started.exit).await;
            }
            if loaded {
                println!("  round {round}: loaded to the menu");
                break;
            }
            let analysis = crate::crash_analysis::analyze(&directory, loader_error);
            println!(
                "  round {round}: exit {code:?}, cause {:?}, missing {:?}",
                analysis.cause, analysis.missing
            );
            let mut choices = Vec::new();
            for missing in &analysis.missing {
                match crate::crash_analysis::find_download(
                    &api,
                    &compatibility,
                    missing,
                    Some(&directory.join("mods")),
                )
                .await
                {
                    Ok(Some(download)) => {
                        println!(
                            "    {} {} -> {} {}",
                            missing.id, missing.version, download.choice.title, download.label
                        );
                        choices.push(download.choice);
                    }
                    other => println!("    {} -> not found ({other:?})", missing.id),
                }
            }
            if choices.is_empty() {
                break;
            }
            let plan = api
                .plan(store.clone(), name.clone(), compatibility.clone(), choices)
                .await
                .unwrap();
            let count = crate::mod_catalog::install(
                plan,
                store.clone(),
                launcher.clone(),
                Arc::new(|_| {}),
            )
            .await
            .unwrap();
            println!("    installed {count} file(s)");
        }
        if !loaded {
            failures.push(name);
        }
    }
    assert!(failures.is_empty(), "not fixed: {failures:?}");
}

/// Opt-in: install Better MC (Modrinth) and fetch its CurseForge-only files the
/// way the launcher does before launching. Browser-only files stay pending.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Downloads a large modpack into NOXMERA_LAUNCH_MATRIX_DIR; run explicitly"]
async fn live_checker_files_flow() {
    use crate::mod_catalog::checker_files;
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
    let store = InstanceStore::new(LauncherPaths::new(&root).with_folders(settings.folders));
    let name = install_pack(
        &store,
        "checker-bmc",
        "better-mc-fabric-bmc2",
        None,
        "1.20.1",
        "fabric",
    )
    .await
    .unwrap();
    let directory = store.directory(&name).unwrap();
    let pending = checker_files::pending_checker_files(&directory).unwrap();
    println!("pending before: {}", pending.len());
    assert!(
        !pending.is_empty(),
        "Better MC should list CurseForge-only files"
    );
    let api = CatalogApi::new(store.paths());
    let items = api.resolve_checker_files(pending).await.unwrap();
    let count = checker_files::download_checker_files(&directory, &items, |done, total, name| {
        println!("  {done}/{total} {name}")
    })
    .await
    .unwrap();
    let left = checker_files::pending_checker_files(&directory).unwrap();
    println!(
        "downloaded {count}; still pending: {:?}",
        left.iter().map(|f| &f.display_name).collect::<Vec<_>>()
    );
    let manual = items.iter().filter(|item| !item.automatic).count();
    assert_eq!(left.len(), manual, "only browser-only files remain");
}

/// Opt-in: does a new instance keep the Sync options after its first session?
/// Launches vanilla `NOXMERA_SYNC_VERSION` (default 26.1.2) once, closes it
/// normally (so Minecraft saves options.txt) and prints the relevant values.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Opens a real Minecraft window; run explicitly"]
async fn live_sync_first_launch() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    let version = std::env::var("NOXMERA_SYNC_VERSION").unwrap_or_else(|_| "26.1.2".into());
    let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
    let store = InstanceStore::new(LauncherPaths::new(&root).with_folders(settings.folders));
    let name = format!("Matrix sync-{version}");
    let _ = store.delete(&name);
    store
        .create(&Instance::new(name.clone(), version.clone()))
        .unwrap();
    let launcher = GameLauncher::default();
    crate::personal_sync::apply(&store, &name, &launcher).unwrap();
    let directory = store.directory(&name).unwrap();
    let show = |label: &str| {
        let text = std::fs::read_to_string(directory.join("options.txt")).unwrap_or_default();
        let picked: Vec<_> = text
            .lines()
            .filter(|l| {
                [
                    "version:",
                    "guiScale:",
                    "fullscreen:",
                    "exclusiveFullscreen",
                ]
                .iter()
                .any(|k| l.starts_with(k))
            })
            .collect();
        println!("{label}: {picked:?}");
    };
    show("before launch");
    let since = SystemTime::now() - Duration::from_secs(2);
    let started = launch(&launcher, &store, &AuthService::default(), &name)
        .await
        .unwrap();
    let begin = Instant::now();
    while !matches!(outcome(&directory, since), Some(Ok(())))
        && begin.elapsed() < Duration::from_secs(240)
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    tokio::time::sleep(Duration::from_secs(8)).await;
    // A normal close (WM_CLOSE) lets Minecraft save options.txt.
    close_normally(started.pid);
    let _ = tokio::time::timeout(Duration::from_secs(60), started.exit).await;
    show("after first session");
}

/// First session of a brand-new Fabric instance with the mods listed in
/// `NOXMERA_SYNC_MODS` (JAR paths, copied in). Saved personal Sync must already be in
/// the mod configs Noxmera creates before Java starts, and survive the mods' own load
/// and save. Prints differences against the saved profiles; deletes the instance after.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Opens a real Minecraft window; run explicitly"]
async fn live_sync_first_launch_mods() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    let version = std::env::var("NOXMERA_SYNC_VERSION").expect("NOXMERA_SYNC_VERSION");
    let mods = std::env::var_os("NOXMERA_SYNC_MODS").expect("NOXMERA_SYNC_MODS");
    let settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
    let paths = LauncherPaths::new(&root).with_folders(settings.folders);
    let store = InstanceStore::new(paths.clone());
    let name = format!("Matrix sync-mods-{version}");
    let _ = store.delete(&name);
    let mut instance = Instance::new(name.clone(), version.clone());
    let loader = crate::loaders::Loader::Fabric;
    instance.loader = loader.key().map(str::to_owned);
    instance.loader_version = crate::loaders::versions(loader, &version)
        .await
        .unwrap()
        .first()
        .cloned();
    store.create(&instance).unwrap();
    let directory = store.directory(&name).unwrap();
    std::fs::create_dir_all(directory.join("mods")).unwrap();
    for jar in std::env::split_paths(&mods) {
        std::fs::copy(&jar, directory.join("mods").join(jar.file_name().unwrap())).unwrap();
    }
    let launcher = GameLauncher::default();
    crate::personal_sync::apply(&store, &name, &launcher).unwrap();
    // Optional mod keybindings (`name=value;…`) staged as a new instance's Sync would,
    // without changing the saved profile.
    let mod_keys: BTreeMap<String, crate::minecraft_settings::mod_keys::ModKey> =
        std::env::var("NOXMERA_SYNC_MOD_KEYS")
            .unwrap_or_default()
            .split(';')
            .filter_map(|pair| pair.split_once('='))
            .map(|(k, v)| {
                (
                    k.to_owned(),
                    crate::minecraft_settings::mod_keys::ModKey {
                        value: v.to_owned(),
                        ..Default::default()
                    },
                )
            })
            .collect();
    crate::minecraft_settings::mod_keys::stage(&directory, &mod_keys).unwrap();
    let list = |label: &str| {
        let mut found: Vec<_> = std::fs::read_dir(&directory)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with(".noxmera-"))
            .collect();
        found.sort();
        println!("{label}: pending markers {found:?}");
    };
    list("before launch");
    let since = SystemTime::now() - Duration::from_secs(2);
    let started = launch(&launcher, &store, &AuthService::default(), &name)
        .await
        .unwrap();
    let begin = Instant::now();
    while !matches!(outcome(&directory, since), Some(Ok(())))
        && begin.elapsed() < Duration::from_secs(300)
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    println!("game ready: {:?}", outcome(&directory, since));
    tokio::time::sleep(Duration::from_secs(10)).await;
    close_normally(started.pid);
    let _ = tokio::time::timeout(Duration::from_secs(60), started.exit).await;
    list("after first session");
    if !mod_keys.is_empty() {
        let options = std::fs::read_to_string(directory.join("options.txt")).unwrap_or_default();
        for name in mod_keys.keys() {
            let line = options.lines().find(|l| l.starts_with(&format!("{name}:")));
            println!("mod key {name}: after the game {line:?}");
        }
        println!(
            "mod keys before the second launch (applied, waiting): {:?}",
            crate::minecraft_settings::mod_keys::apply_pending(&directory, &version)
        );
    }
    let compare = |label: &str,
                   saved: Option<BTreeMap<String, String>>,
                   now: Option<BTreeMap<String, String>>| {
        let (Some(saved), Some(now)) = (saved, now) else {
            println!("{label}: no saved profile or no config written");
            return;
        };
        let common: Vec<_> = saved.keys().filter(|k| now.contains_key(*k)).collect();
        let differ: Vec<_> = common
            .iter()
            .filter(|k| saved[**k] != now[**k])
            .map(|k| format!("{k}: saved {} / game {}", saved[*k], now[*k]))
            .collect();
        println!(
            "{label}: {} saved, {} in the config written by the game, {} differ {differ:?}",
            saved.len(),
            common.len(),
            differ.len()
        );
    };
    let read = |file: &str| std::fs::read(directory.join(file)).ok();
    compare(
        "Sodium",
        crate::sodium_settings::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .map(|p| p.values),
        read("config/sodium-options.json")
            .and_then(|b| crate::sodium_settings::Profile::from_config(&b).ok())
            .map(|p| p.values),
    );
    compare(
        "Sodium Extra",
        crate::sodium_extra_settings::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .map(|p| p.values),
        read("config/sodium-extra-options.json")
            .and_then(|b| crate::sodium_extra_settings::Profile::from_config(&b).ok())
            .map(|p| p.values),
    );
    for (component, file) in [
        (
            crate::recipe_settings::Component::Jei,
            "config/jei/client/jei-client.ini",
        ),
        (
            crate::recipe_settings::Component::Rei,
            "config/roughlyenoughitems/config.json5",
        ),
        (crate::recipe_settings::Component::Emi, "config/emi.css"),
    ] {
        let store = crate::recipe_settings::SettingsStore::new(paths.clone(), component);
        let text = |values: BTreeMap<String, serde_json::Value>| {
            values
                .into_iter()
                .map(|(k, v)| (k, v.to_string()))
                .collect::<BTreeMap<_, _>>()
        };
        let path = directory.join(file);
        compare(
            component.name(),
            store.load().unwrap().map(|p| text(p.values)),
            path.exists()
                .then(|| store.import(&path).ok().map(|p| text(p.values)))
                .flatten(),
        );
    }
    for folder in ["minimap", "world-map"] {
        let dir = directory.join(format!("config/xaero/{folder}/profiles"));
        let files: Vec<_> = std::fs::read_dir(&dir)
            .map(|d| {
                d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        println!("Xaero {folder}: profiles {files:?}");
    }
    let log = std::fs::read_to_string(directory.join("logs/latest.log")).unwrap_or_default();
    for line in log.lines().filter(|l| {
        let l = l.to_ascii_lowercase();
        ["sodium", "xaero", "jei", "roughlyenoughitems", "emi"]
            .iter()
            .any(|m| l.contains(m))
            && (l.contains("config") || l.contains("option"))
            && (l.contains("error")
                || l.contains("fail")
                || l.contains("invalid")
                || l.contains("reset"))
    }) {
        println!("log: {line}");
    }
    // Keep the evidence, then remove the disposable instance from the launcher.
    let evidence = std::env::temp_dir().join(format!("noxmera-{name}"));
    let _ = std::fs::remove_dir_all(&evidence);
    std::fs::create_dir_all(&evidence).unwrap();
    for file in [
        "config/sodium-options.json",
        "config/sodium-extra-options.json",
        "logs/latest.log",
        "noxmera-launch.log",
        "options.txt",
        "config/xaero/minimap/client.cfg",
        "config/xaero/minimap/profiles/default.cfg",
        "config/xaero/world-map/client.cfg",
        "config/xaero/world-map/profiles/default.cfg",
        "config/jei/client/jei-client.ini",
        "config/roughlyenoughitems/config.json5",
        "config/emi.css",
    ] {
        let _ = std::fs::copy(directory.join(file), evidence.join(file.replace('/', "_")));
    }
    println!("evidence: {}", evidence.display());
    store.delete(&name).unwrap();
}

/// Live Sync and command history through the real launch and close hooks. The instances
/// live in a temporary folder (the real ones are never listed or written), and the saved
/// Minecraft profile, live Sync settings and command history are restored afterwards.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Opens a real Minecraft window; run explicitly"]
async fn live_sync_carries_in_game_changes() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    struct Restore(Vec<(std::path::PathBuf, Option<Vec<u8>>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (path, bytes) in &self.0 {
                match bytes {
                    Some(bytes) => std::fs::write(path, bytes).unwrap(),
                    None => {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
        }
    }
    let _restore = Restore(
        [
            "minecraft-settings.json",
            "live-sync.json",
            "command-history.json",
        ]
        .into_iter()
        .map(|file| {
            let path = root.join(file);
            let bytes = std::fs::read(&path).ok();
            (path, bytes)
        })
        .collect(),
    );
    let _ = std::fs::remove_file(root.join("command-history.json"));
    let instances = tempfile::tempdir().unwrap();
    let mut settings = crate::launcher_settings::LauncherSettings::load(&root).unwrap();
    settings.folders.instances = instances.path().to_path_buf();
    let paths = LauncherPaths::new(&root).with_folders(settings.folders);
    let store = InstanceStore::new(paths.clone());
    crate::live_sync::Settings {
        components: [crate::sync_transfer::Component::Minecraft].into(),
        command_history: true,
    }
    .save(&paths)
    .unwrap();
    // Optional Fabric mods for "Live A" and mod keybindings (`name=value;…`).
    let mods = std::env::var_os("NOXMERA_SYNC_MODS");
    for name in ["Live A", "Live B"] {
        let mut instance = Instance::new(name.into(), "1.21.1".into());
        if mods.is_some() {
            let loader = crate::loaders::Loader::Fabric;
            instance.loader = loader.key().map(str::to_owned);
            instance.loader_version = crate::loaders::versions(loader, "1.21.1")
                .await
                .unwrap()
                .first()
                .cloned();
        }
        store.create(&instance).unwrap();
    }
    let a = store.directory("Live A").unwrap();
    let b = store.directory("Live B").unwrap();
    if let Some(mods) = &mods {
        std::fs::create_dir_all(a.join("mods")).unwrap();
        for jar in std::env::split_paths(mods) {
            std::fs::copy(&jar, a.join("mods").join(jar.file_name().unwrap())).unwrap();
        }
    }
    let mod_keys: BTreeMap<String, crate::minecraft_settings::mod_keys::ModKey> =
        std::env::var("NOXMERA_SYNC_MOD_KEYS")
            .unwrap_or_default()
            .split(';')
            .filter_map(|pair| pair.split_once('='))
            .map(|(k, v)| {
                let key = crate::minecraft_settings::mod_keys::ModKey {
                    value: v.to_owned(),
                    ..Default::default()
                };
                (k.to_owned(), key)
            })
            .collect();
    crate::minecraft_settings::mod_keys::stage(&a, &mod_keys).unwrap();
    // Interactive: someone changes options in the game menu and quits the game.
    let interactive = std::env::var_os("NOXMERA_LIVE_INTERACTIVE").is_some();
    std::fs::write(a.join("command_history.txt"), "/home\n/login secret\n").unwrap();
    let before = std::fs::read_to_string(a.join("options.txt")).unwrap_or_default();
    println!(
        "A render distance at creation: {:?}",
        before.lines().find(|l| l.starts_with("renderDistance:"))
    );
    let launcher = GameLauncher::default();
    let since = SystemTime::now() - Duration::from_secs(2);
    let started = launch(&launcher, &store, &AuthService::default(), "Live A")
        .await
        .unwrap();
    let begin = Instant::now();
    while !matches!(outcome(&a, since), Some(Ok(()))) && begin.elapsed() < Duration::from_secs(300)
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    println!("game ready: {:?}", outcome(&a, since));
    println!(
        "base taken before Java: {}",
        a.join(crate::live_sync::BASE).exists()
    );
    if interactive {
        println!("INTERACTIVE: change options in the game menu, then quit the game");
        let _ = tokio::time::timeout(Duration::from_secs(900), started.exit).await;
        let options = std::fs::read_to_string(a.join("options.txt")).unwrap_or_default();
        println!(
            "A options.txt after the game: {} lines",
            options.lines().count()
        );
        for line in options.lines().filter(|l| {
            l.starts_with("renderDistance:") || mod_keys.keys().any(|k| l.starts_with(k.as_str()))
        }) {
            println!("A after the game: {line}");
        }
        for name in mod_keys.keys() {
            if !options.lines().any(|l| l.starts_with(&format!("{name}:"))) {
                println!("A after the game: {name} not listed");
            }
        }
        println!(
            "A mod keys before its next launch (applied, waiting): {:?}",
            crate::minecraft_settings::mod_keys::apply_pending(&a, "1.21.1")
        );
        let saved = crate::minecraft_settings::SettingsStore::new(paths.clone())
            .load()
            .unwrap()
            .unwrap();
        println!(
            "profile render distance after close: {}",
            saved.values["renderDistance"]
        );
        println!(
            "B pending: {:?}",
            std::fs::read_to_string(b.join(".noxmera-minecraft-settings.json")).ok()
        );
        let log = std::fs::read_to_string(a.join("noxmera-launch.log")).unwrap_or_default();
        for line in log.lines().filter(|l| l.contains("[Noxmera Sync]")) {
            println!("console: {line}");
        }
        return;
    }
    // What the player would change in game: render distance 7 and two commands.
    let options = std::fs::read_to_string(a.join("options.txt")).unwrap();
    let changed: String = options
        .lines()
        .map(|l| {
            if l.starts_with("renderDistance:") {
                "renderDistance:7".to_owned()
            } else {
                l.to_owned()
            }
        })
        .map(|l| l + "\n")
        .collect();
    std::fs::write(a.join("options.txt"), changed).unwrap();
    let history = std::fs::read_to_string(a.join("command_history.txt")).unwrap();
    println!("history written before Java: {history:?}");
    std::fs::write(
        a.join("command_history.txt"),
        format!("{history}/spawn\n/register x x\n"),
    )
    .unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    close_normally(started.pid);
    let _ = tokio::time::timeout(Duration::from_secs(60), started.exit).await;
    let saved = crate::minecraft_settings::SettingsStore::new(paths.clone())
        .load()
        .unwrap()
        .unwrap();
    println!(
        "profile render distance after close: {}",
        saved.values["renderDistance"]
    );
    println!(
        "B pending: {:?}",
        std::fs::read_to_string(b.join(".noxmera-minecraft-settings.json")).ok()
    );
    println!(
        "personal history: {:?}",
        std::fs::read_to_string(root.join("command-history.json")).ok()
    );
    let log = std::fs::read_to_string(a.join("noxmera-launch.log")).unwrap_or_default();
    for line in log.lines().filter(|l| l.contains("[Noxmera Sync]")) {
        println!("console: {line}");
    }
    // B's next launch preparation applies it once.
    crate::mod_settings::prepare_pending(&b, "1.21.1");
    println!(
        "B options after preparation: {:?}",
        std::fs::read_to_string(b.join("options.txt"))
            .unwrap_or_default()
            .lines()
            .find(|l| l.starts_with("renderDistance:"))
    );
    crate::command_history::before_launch(&paths, &b).unwrap();
    println!(
        "B history before its launch: {:?}",
        std::fs::read_to_string(b.join("command_history.txt")).ok()
    );
    assert_eq!(saved.values["renderDistance"], "7");
}

/// Asks the game to close the way its window's close button does, so Minecraft
/// saves options.txt: WM_CLOSE on Windows, SIGTERM (its shutdown hook) on macOS.
fn close_normally(pid: u32) {
    #[cfg(windows)]
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string()])
        .status();
    #[cfg(unix)]
    let _ = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
}

/// Opt-in, about four minutes: a session that closes well is remembered, one that does not
/// load tells what changed, and going back makes it load again. With real Minecraft, closed
/// as a person does.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Opens real Minecraft windows; run explicitly"]
async fn live_last_good() {
    use crate::last_good::{Choice, Kind, compare, restore};
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    let paths = LauncherPaths::new(&root);
    let store = InstanceStore::new(paths.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let auth = sign_in(&paths, &stop);
    let launcher = GameLauncher::default();
    // A copy of a big pack tells more: its mods write their settings at every start.
    let (name, gone) = if let Ok(name) = std::env::var("NOXMERA_LAST_GOOD_NAME") {
        let mods = store.directory(&name).unwrap().join("mods");
        let files = std::fs::read_dir(mods).unwrap().flatten();
        let mut files = files.map(|entry| entry.file_name().into_string().unwrap());
        (
            name,
            files.find(|file| file.starts_with("lithium")).unwrap(),
        )
    } else {
        let mut instance = Instance::new("Matrix last good".into(), "1.21.1".into());
        let versions = crate::loaders::versions(crate::loaders::Loader::Fabric, "1.21.1").await;
        instance.loader = Some("fabric".into());
        instance.loader_version = versions.unwrap().into_iter().next();
        let name = store.create_unique(&instance).unwrap().name;
        for project in ["sodium", "modmenu"] {
            let file = add_mod(&store, &name, project, "1.21.1", "fabric", 0).await;
            file.unwrap();
        }
        // The other two carry the parts of it they use: they load without it.
        let api = add_mod(&store, &name, "fabric-api", "1.21.1", "fabric", 0).await;
        (name, api.unwrap())
    };
    let folder = store.directory(&name).unwrap();
    // Ends as when the person closes the window.
    let close = |pid: u32| {
        let script = format!("(Get-Process -Id {pid}).CloseMainWindow()");
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output();
    };
    let session = async |least: Duration| {
        let since = SystemTime::now() - Duration::from_secs(2);
        let start = Instant::now();
        let mut game = launch(&launcher, &store, &auth, &name).await.unwrap();
        let mut asked = Instant::now();
        loop {
            if let Ok(result) = game.exit.try_recv() {
                println!("  closed with {result:?} after {:?}", start.elapsed());
                return (result, outcome(&folder, since));
            }
            assert!(
                start.elapsed() < Duration::from_secs(300),
                "{}",
                tail(&folder)
            );
            // Fabric's error window has to be closed too.
            let failed = tail(&folder).contains("Incompatible mods found");
            let ready = failed || outcome(&folder, since).is_some();
            if ready && start.elapsed() > least && asked.elapsed() > Duration::from_secs(5) {
                asked = Instant::now();
                close(game.pid);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    let long = super::SETTLED + Duration::from_secs(8);
    let (result, loaded) = session(long).await;
    assert_eq!((result, loaded), (Ok(0), Some(Ok(()))));
    let good = compare(&store, &name).unwrap().unwrap();
    println!("  after the good one: {good:?}");
    assert!(good.is_empty());

    std::fs::remove_file(folder.join("mods").join(&gone)).unwrap();
    let broken = std::fs::File::create(folder.join("mods/broken.jar")).unwrap();
    let mut broken = zip::ZipWriter::new(broken);
    broken
        .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    let metadata =
        br#"{"schemaVersion":1,"id":"broken","version":"1.0","depends":{"nowhere":"*"}}"#;
    broken.write_all(metadata).unwrap();
    broken.finish().unwrap();
    let (result, _) = session(Duration::ZERO).await;
    assert_ne!(result, Ok(0));
    assert!(crate::crash_analysis::analyze(&folder, true).failed(true));
    let found = compare(&store, &name).unwrap().unwrap();
    let kinds: Vec<_> = found
        .mods
        .iter()
        .map(|m| (m.kind, m.can_return()))
        .collect();
    println!("  after the bad one: {kinds:?}, files {:?}", found.files);
    assert_eq!(kinds, [(Kind::Added, true), (Kind::Removed, true)]);

    restore(&store, &name, &Choice::Everything).unwrap();
    assert!(folder.join("mods").join(&gone).is_file());
    let (result, loaded) = session(Duration::ZERO).await;
    assert_eq!((result, loaded), (Ok(0), Some(Ok(()))));
    // What the game writes by itself is not a change.
    let found = compare(&store, &name).unwrap().unwrap();
    println!("  after loading again: files {:?}", found.files);
    stop.store(true, Ordering::Relaxed);
}

/// Opt-in, about two minutes each: how much memory an instance takes while it loads and
/// inside a world, which is what the warning about little free memory is based on.
/// `NOXMERA_MEMORY_NAME` says what to open; with several, separated by `|`, each one opens
/// when the one before is in its world. Their auto-join chooses the world.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "Opens real Minecraft windows; run explicitly"]
async fn live_memory_use() {
    let root = std::path::PathBuf::from(
        std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").expect("NOXMERA_LAUNCH_MATRIX_DIR"),
    );
    let names = std::env::var("NOXMERA_MEMORY_NAME").expect("NOXMERA_MEMORY_NAME");
    // The computer is not to be left without memory.
    let number = |key: &str, usual: u64| {
        let value = std::env::var(format!("NOXMERA_MEMORY_{key}"));
        value.map_or(usual, |value| value.parse().unwrap())
    };
    let (floor, stay) = (number("FLOOR", 700), number("STAY", 75));
    let paths = LauncherPaths::new(&root);
    let store = InstanceStore::new(paths.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let auth = sign_in(&paths, &stop);
    let launcher = GameLauncher::default();
    let start = Instant::now();
    let mut games = vec![];
    let mut short = false;
    for name in names.split('|') {
        let before = crate::memory::computer().unwrap();
        println!("{name}, before: {before:?}");
        println!("  open: {:?}", launcher.memory_in_use());
        println!(
            "  told: {:?}",
            crate::memory::shortage(&store, name, before)
        );
        let mut game = launch(&launcher, &store, &auth, name).await.unwrap();
        let folder = store.directory(name).unwrap();
        let opened = Instant::now();
        let mut joined: Option<Instant> = None;
        let mut lowest = crate::memory::computer().unwrap();
        loop {
            let now = crate::memory::computer().unwrap();
            lowest.free = lowest.free.min(now.free);
            lowest.promised = lowest.promised.min(now.promised);
            if let Ok(result) = game.exit.try_recv() {
                println!("  {name} closed by itself: {result:?}\n{}", tail(&folder));
                break;
            }
            let log = folder.join("noxmera-launch.log");
            let log = std::fs::read_to_string(log).unwrap_or_default();
            if joined.is_none() && log.contains("joined the game") {
                joined = Some(Instant::now());
                println!("  in the world after {:?}", opened.elapsed());
            }
            if opened.elapsed().as_secs().is_multiple_of(10) {
                println!("  {:>3} s {now:?}", start.elapsed().as_secs());
            }
            short = now.free < floor || now.promised < 1500;
            let settled = joined.is_some_and(|since| since.elapsed() > Duration::from_secs(stay));
            if short || settled || opened.elapsed() > Duration::from_secs(300) {
                println!("  done (short: {short}), lowest {lowest:?}");
                games.push((name, game));
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if short {
            break;
        }
    }
    for (name, game) in games {
        let _ = launcher.kill(name).await;
        let _ = tokio::time::timeout(Duration::from_secs(30), game.exit).await;
    }
    stop.store(true, Ordering::Relaxed);
}
