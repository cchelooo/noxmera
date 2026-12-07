//! Explicit live smoke test. All downloaded data lives in a disposable directory.
#![cfg(feature = "network")]
use noxmera_core::{
    InstanceStore, LauncherPaths,
    mod_catalog::{
        BrowseCompatibility, BrowseType, CatalogApi, ChosenMod, DownloadControl, Provider, modpack,
    },
};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "Downloads and combines two real packs in disposable instances; explicit network/disk consent required"]
async fn live_modrinth_pack_merge_in_temporary_library() {
    exercise_merge(
        "1.21.11",
        &[("fabulously-optimized", None), ("sop", Some("UP68ggjK"))],
    )
    .await;
}

#[tokio::test]
#[ignore = "Downloads FPS Modpack and Fabulously Optimized for 1.21.4 into a temporary library"]
async fn live_fps_into_fabulously_optimized_1214() {
    exercise_merge(
        "1.21.4",
        &[
            ("fabulously-optimized", Some("37TmHvhB")),
            ("fps", Some("gi8pRz5n")),
        ],
    )
    .await;
}

async fn exercise_merge(minecraft: &str, packs: &[(&str, Option<&str>)]) {
    let temporary = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temporary.path()));
    let api = CatalogApi::new(store.paths());
    let mut base: Option<String> = None;
    let filter = BrowseCompatibility {
        minecraft: Some(minecraft.into()),
        loader: Some("fabric".into()),
    };
    for &(slug, id) in packs {
        let details = api
            .browse_filtered_details(Provider::Modrinth, BrowseType::Modpack, slug, Some(&filter))
            .await
            .unwrap();
        let release = details
            .versions
            .iter()
            .find(|r| id.is_none_or(|id| r.id == id) && r.file.is_some())
            .expect("Compatible pack release");
        let choice = ChosenMod {
            provider: Provider::Modrinth,
            project: release.project.clone(),
            version: release.id.clone(),
            title: slug.into(),
            icon: None,
        };
        println!(
            "Preparing real merge fixture {slug}: {} / {}",
            release.id, release.name
        );
        if let Some(instance) = base.take() {
            let primary = store.load(&instance).unwrap().instance.modpack_id;
            let workspace = modpack::merge::Workspace::new(&store, instance).unwrap();
            let incoming = modpack::install(
                workspace.store.clone(),
                choice,
                release.file.clone().unwrap(),
                true,
                DownloadControl::default(),
                Arc::new(|_| {}),
            )
            .await
            .unwrap();
            let java = noxmera_core::game::runtime_requirement(store.paths(), &incoming.version)
                .await
                .unwrap()
                .major;
            let plan = workspace
                .review(&store, &incoming, java, &DownloadControl::default())
                .unwrap();
            assert!(
                plan.errors.is_empty(),
                "Real pack merge blocked: {:?}",
                plan.errors
            );
            println!(
                "Reviewed {} changes, {} configuration files kept",
                plan.change_count(),
                plan.review
                    .as_ref()
                    .map_or(0, |review| review.kept_files.len())
            );
            let instance = plan.apply(&store, &DownloadControl::default()).unwrap();
            assert_eq!(instance.modpack_id, primary);
            assert_eq!(store.list_summaries().unwrap().instances.len(), 1);
            println!(
                "Real pack merge committed; primary pack identity and one-instance library preserved"
            );
        } else {
            let instance = modpack::install(
                store.clone(),
                choice,
                release.file.clone().unwrap(),
                true,
                DownloadControl::default(),
                Arc::new(|_| {}),
            )
            .await
            .unwrap();
            base = Some(instance.name);
        }
    }
}

#[tokio::test]
#[ignore = "Downloads four real Modrinth packs into one disposable library; explicit network/disk consent required"]
async fn live_modrinth_pack_matrix_installs_in_temporary_library() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let store = InstanceStore::new(paths.clone());
    let api = CatalogApi::new(&paths);
    for (slug, exact) in [
        ("better-mc-fabric-bmc2", Some("M5BnAIQy")),
        ("better-mc-forge-bmc4", None),
        ("fabulously-optimized", None),
        ("sop", None),
    ] {
        let details = api
            .browse_filtered_details(Provider::Modrinth, BrowseType::Modpack, slug, None)
            .await
            .unwrap();
        let release = details
            .versions
            .iter()
            .find(|release| {
                exact.is_none_or(|id| release.id == id)
                    && release
                        .file
                        .as_ref()
                        .is_some_and(|file| file.name.ends_with(".mrpack"))
            })
            .expect("Installable official release");
        println!("Testing {slug}: {} / {}", release.id, release.name);
        let stats = Arc::new(Mutex::new(None));
        let captured = stats.clone();
        let last = Arc::new(Mutex::new(std::time::Instant::now()));
        let instance = modpack::install(
            store.clone(),
            ChosenMod {
                provider: Provider::Modrinth,
                project: release.project.clone(),
                version: release.id.clone(),
                title: slug.into(),
                icon: None,
            },
            release.file.clone().unwrap(),
            true,
            DownloadControl::default(),
            Arc::new(move |value| {
                let mut last = last.lock().unwrap();
                if last.elapsed().as_secs() >= 10 {
                    println!(
                        "{slug}: {:?}, file {}/{}, {} MiB downloaded, {} MiB reused",
                        value.phase,
                        value.file_index,
                        value.file_count,
                        value.downloaded_bytes / 1048576,
                        value.reused_bytes / 1048576
                    );
                    *last = std::time::Instant::now();
                }
                *captured.lock().unwrap() = Some(value);
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("{slug}: {error}"));
        assert!(modpack::is_installed(
            &store.load(&instance.name).unwrap().instance
        ));
        let stats = stats.lock().unwrap();
        let stats = stats.as_ref().unwrap();
        assert_eq!(stats.fraction(), 1.);
        println!(
            "Installed {slug}: Minecraft {} / {:?}, files {}, downloaded {}, reused {}, total {}",
            instance.version,
            instance.loader,
            stats.file_count,
            stats.downloaded_bytes,
            stats.reused_bytes,
            stats.total_bytes
        );
    }
}

#[tokio::test]
#[ignore = "Downloads Java 8 into a temporary library, runs -version and tests recovery selection"]
async fn live_java8_recovery_download_and_selection() {
    use noxmera_core::{
        java::{self, JavaProvider},
        minecraft::RuntimeRequirement,
    };
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let requirement = RuntimeRequirement {
        major: 8,
        architecture: std::env::consts::ARCH.into(),
    };
    let releases = java::available_releases(JavaProvider::Temurin, requirement.clone())
        .await
        .unwrap();
    let release = releases
        .into_iter()
        .next()
        .expect("Java 8 download must be available");
    println!(
        "Java 8 recovery: {} / {} / {:.1} MiB",
        release.name,
        release.requirement.architecture,
        release.size as f64 / 1048576.
    );
    let installed = release
        .install(paths.clone(), DownloadControl::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    let mut command = std::process::Command::new(&installed.executable);
    command.arg("-version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command.output().unwrap();
    assert!(output.status.success());
    let version = String::from_utf8_lossy(&output.stderr);
    assert!(version.contains("1.8.0"), "{version}");
    let store = InstanceStore::new(paths);
    let mut instance = noxmera_core::Instance::new("Legacy".into(), "1.12.2".into());
    instance.java_bin = Some("missing-runtime".into());
    store.create(&instance).unwrap();
    let selected = java::select_for_instance(
        &store,
        "Legacy",
        "1.12.2",
        &installed.executable,
        &requirement,
    )
    .unwrap();
    assert_eq!(
        selected.instance.java_bin.as_deref(),
        installed.executable.to_str()
    );
    println!(
        "{}; selection saved for Minecraft 1.12.2",
        version.lines().next().unwrap()
    );
}

#[tokio::test]
#[ignore = "Reads the real unfiltered Fabulously Optimized version history"]
async fn live_fabulously_optimized_versions_without_filters() {
    let root = tempfile::tempdir().unwrap();
    let api = CatalogApi::new(&LauncherPaths::new(root.path()));
    let details = api
        .browse_filtered_details(
            Provider::Modrinth,
            BrowseType::Modpack,
            "fabulously-optimized",
            None,
        )
        .await
        .unwrap();
    assert!(!details.versions.is_empty());
    assert!(
        details
            .versions
            .iter()
            .any(|v| v.file.as_ref().is_some_and(|f| f.name.ends_with(".mrpack")))
    );
    println!(
        "Fabulously Optimized: {} versions; truncated={}",
        details.versions.len(),
        details.truncated
    );
}

#[tokio::test]
#[ignore = "Downloads a real Modrinth pack and its mods into a temporary library"]
async fn live_modrinth_modpack_creates_complete_instance() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let api = CatalogApi::new(&paths);
    let compatibility = BrowseCompatibility {
        minecraft: Some("1.21.1".into()),
        loader: None,
    };
    let details = api
        .browse_filtered_details(
            Provider::Modrinth,
            BrowseType::Modpack,
            "sop",
            Some(&compatibility),
        )
        .await
        .unwrap();
    let release = details
        .versions
        .iter()
        .find(|r| r.file.as_ref().is_some_and(|f| f.name.ends_with(".mrpack")))
        .unwrap();
    println!("Simply Optimized: {} / {}", release.id, release.name);
    let store = InstanceStore::new(paths);
    let stats = Arc::new(Mutex::new(None));
    let captured = stats.clone();
    let instance = modpack::install(
        store.clone(),
        ChosenMod {
            provider: Provider::Modrinth,
            project: release.project.clone(),
            version: release.id.clone(),
            title: "Simply Optimized".into(),
            icon: None,
        },
        release.file.clone().unwrap(),
        true,
        DownloadControl::default(),
        Arc::new(move |value| {
            *captured.lock().unwrap() = Some(value);
        }),
    )
    .await
    .unwrap();
    assert!(modpack::is_installed(
        &store.load(&instance.name).unwrap().instance
    ));
    assert_eq!(instance.version, "1.21.1");
    assert_eq!(instance.loader.as_deref(), Some("fabric"));
    assert!(instance.loader_version.is_some());
    let mods = std::fs::read_dir(store.directory(&instance.name).unwrap().join("mods"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "jar"))
        .count();
    assert!(mods > 0);
    let stats = stats.lock().unwrap();
    let stats = stats.as_ref().unwrap();
    assert_eq!(stats.fraction(), 1.);
    println!(
        "Installed {} mods; {:.1} MiB downloaded; {:.1} MiB reused; Minecraft {} / Fabric {}",
        mods,
        stats.downloaded_bytes as f64 / 1048576.,
        stats.reused_bytes as f64 / 1048576.,
        instance.version,
        instance.loader_version.unwrap()
    );
}

/// Copies `instance.json`, `mods/` and `config/` of a real instance (never written) into a
/// temporary library and reviews a Modrinth pack over it, printing every conflict.
/// `NOXMERA_MERGE_BASE` is the instance folder; `NOXMERA_MERGE_PACK` the pack slug.
#[tokio::test]
#[ignore = "Reads a real instance (copied to a temporary library) and downloads a pack; set NOXMERA_MERGE_BASE"]
async fn live_merge_over_copied_instance() {
    let base = std::path::PathBuf::from(std::env::var("NOXMERA_MERGE_BASE").unwrap());
    let slug = std::env::var("NOXMERA_MERGE_PACK").unwrap_or_else(|_| "vanilla-perfected".into());
    let temporary = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temporary.path()));
    let name = base.file_name().unwrap().to_string_lossy().into_owned();
    let target = temporary.path().join("instances").join(&name);
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                copy(&entry.path(), &to.join(entry.file_name()));
            } else if kind.is_file() {
                std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
    }
    std::fs::create_dir_all(&target).unwrap();
    std::fs::copy(base.join("instance.json"), target.join("instance.json")).unwrap();
    for folder in ["mods", "config"] {
        if base.join(folder).is_dir() {
            copy(&base.join(folder), &target.join(folder));
        }
    }
    let instance = store.load(&name).unwrap().instance;
    let api = CatalogApi::new(store.paths());
    let filter = BrowseCompatibility {
        minecraft: Some(instance.version.clone()),
        loader: instance.loader.clone(),
    };
    let details = api
        .browse_filtered_details(
            Provider::Modrinth,
            BrowseType::Modpack,
            &slug,
            Some(&filter),
        )
        .await
        .unwrap();
    let release = details
        .versions
        .iter()
        .find(|r| r.file.is_some())
        .expect("Compatible pack release");
    println!("Pack {slug}: {} / {}", release.id, release.name);
    let choice = ChosenMod {
        provider: Provider::Modrinth,
        project: release.project.clone(),
        version: release.id.clone(),
        title: slug.clone(),
        icon: None,
    };
    let workspace = modpack::merge::Workspace::new(&store, name).unwrap();
    let incoming = modpack::install(
        workspace.store.clone(),
        choice,
        release.file.clone().unwrap(),
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    let java = noxmera_core::game::runtime_requirement(store.paths(), &incoming.version)
        .await
        .unwrap()
        .major;
    let mut plan = workspace
        .review(&store, &incoming, java, &DownloadControl::default())
        .unwrap();
    if std::env::var_os("NOXMERA_MERGE_KEEP_MINE").is_some() {
        plan.choose_all(false);
    }
    let review = plan.review.as_ref().unwrap();
    println!("errors: {:?}", plan.errors);
    println!("issue: {:?}", review.issue);
    for (index, conflict) in review.conflicts.iter().enumerate() {
        println!("conflict {index}: {conflict:?}");
        println!("  fixes: {:?}", review.fixes[index]);
    }
    let mut found_any = None;
    for index in 0..review.conflicts.len() {
        if let Some(search) = plan.version_search(index)
            && let Ok(Some(found)) = search.run(&api, &DownloadControl::default()).await
        {
            found_any = Some(found);
            break;
        }
    }
    if let Some(found) = found_any {
        plan.use_found(found).unwrap();
        let review = plan.review.as_ref().unwrap();
        println!(
            "after the download: {} conflicts, issue {:?}, replacements {:?}",
            review.conflicts.len(),
            review.issue,
            review
                .replacements
                .iter()
                .map(|r| (&r.name, &r.version))
                .collect::<Vec<_>>()
        );
        let applied = plan.apply(&store, &DownloadControl::default()).unwrap();
        let mods: Vec<String> =
            std::fs::read_dir(store.directory(&applied.name).unwrap().join("mods"))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains("iris") || n.contains("sodium"))
                .collect();
        println!("applied; iris/sodium files: {mods:?}");
    }
}
