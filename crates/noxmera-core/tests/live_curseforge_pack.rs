//! Opt-in network smoke. Uses an API key only from the environment; all writes are temporary.
#![cfg(feature = "network")]
use noxmera_core::{
    InstanceStore, LauncherPaths,
    mod_catalog::{
        BrowseCompatibility, BrowseFilter, BrowseType, CatalogApi, ChosenMod, DownloadControl,
        Provider, SortOrder, modpack,
    },
};
use std::sync::Arc;

#[tokio::test]
#[ignore = "Read-only CurseForge loader-only search; requires CURSEFORGE_API_KEY"]
async fn live_curseforge_loader_without_minecraft() {
    assert!(std::env::var_os("CURSEFORGE_API_KEY").is_some());
    let root = tempfile::tempdir().unwrap();
    let api = CatalogApi::new(&LauncherPaths::new(root.path()));
    for (kind, query, expected) in [
        (BrowseType::Mod, "Fabric API", "306612"),
        (BrowseType::Modpack, "Fabulously Optimized", "396246"),
    ] {
        for loader in ["fabric", "forge"] {
            let compatibility = BrowseCompatibility {
                minecraft: None,
                loader: Some(loader.into()),
            };
            let page = api
                .browse_filtered_search(
                    Provider::CurseForge,
                    BrowseFilter {
                        kind,
                        compatibility: Some(&compatibility),
                        categories: &[],
                        environment: None,
                    },
                    query,
                    0,
                    SortOrder::Relevance,
                )
                .await
                .unwrap();
            let found = page.projects.iter().any(|project| project.id == expected);
            assert_eq!(found, loader == "fabric", "{query} / {loader}");
            println!("{query}: all Minecraft versions / {loader} / exact project present={found}");
        }
    }
}

#[tokio::test]
#[ignore = "Downloads a real CurseForge modpack into a disposable instance; requires CURSEFORGE_API_KEY"]
async fn live_curseforge_modpack_downloads_exact_files_or_lists_manual_restrictions() {
    assert!(
        std::env::var_os("CURSEFORGE_API_KEY").is_some(),
        "Set CURSEFORGE_API_KEY for this opt-in check"
    );
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let store = InstanceStore::new(paths.clone());
    let api = CatalogApi::new(&paths);
    let filter = BrowseCompatibility {
        minecraft: Some("1.21.1".into()),
        loader: Some("fabric".into()),
    };
    let details = api
        .browse_filtered_details(
            Provider::CurseForge,
            BrowseType::Modpack,
            "396246",
            Some(&filter),
        )
        .await
        .unwrap();
    let release = details
        .versions
        .iter()
        .find(|version| version.file.is_some())
        .expect("Fabulously Optimized must have a downloadable release");
    println!("CurseForge release {}: {}", release.id, release.name);
    let choice = ChosenMod {
        provider: Provider::CurseForge,
        project: "396246".into(),
        version: release.id.clone(),
        title: "Fabulously Optimized".into(),
        icon: None,
    };
    let pack = modpack::prepare_curseforge(
        api,
        store.clone(),
        choice,
        release.file.clone().unwrap(),
        true,
        DownloadControl::default(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert!(
        std::fs::read_dir(paths.instances())
            .unwrap()
            .next()
            .is_none()
    );
    if pack.missing_files().is_empty() {
        let instance = pack
            .install(DownloadControl::default(), Arc::new(|_| {}))
            .await
            .unwrap();
        assert!(modpack::is_installed(&instance));
        assert_eq!(instance.modpack_provider.as_deref(), Some("curseforge"));
        assert!(
            store
                .directory(&instance.name)
                .unwrap()
                .join("mods")
                .is_dir()
        );
        println!(
            "Complete CurseForge instance: {} / {} / {:?}",
            instance.name, instance.version, instance.loader_version
        );
    } else {
        println!(
            "Downloaded automatic files; {} manual files pending:",
            pack.missing_files().len()
        );
        for file in pack.missing_files() {
            println!("{} / {} bytes / {}", file.name, file.size, file.url);
        }
        drop(pack);
        assert!(
            std::fs::read_dir(paths.instances())
                .unwrap()
                .next()
                .is_none()
        );
    }
    assert!(
        !std::fs::read_dir(root.path())
            .unwrap()
            .flatten()
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with(".noxmera-modpack-"))
    );
}
