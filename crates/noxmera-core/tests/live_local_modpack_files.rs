//! Opt-in: real modpack files installed the way Import → ZIP does (a file on
//! disk, no catalog project behind the new instance). Downloads the pack files
//! into temporary folders and installs into a temporary library; CurseForge uses
//! the local key or the Noxmera service of the existing installation.
#![cfg(feature = "network")]
use noxmera_core::{
    InstanceStore, LauncherPaths,
    mod_catalog::{
        BrowseCompatibility, BrowseType, CatalogApi, DownloadControl, Provider,
        modpack::{self, LocalModpack},
    },
};
use std::{path::Path, sync::Arc};

async fn download(url: &str, path: &Path) {
    let bytes = reqwest::get(url)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    std::fs::write(path, &bytes).unwrap();
}

fn mods(store: &InstanceStore, name: &str) -> usize {
    std::fs::read_dir(store.directory(name).unwrap().join("mods"))
        .map(|dir| dir.count())
        .unwrap_or(0)
}

#[tokio::test]
#[ignore = "Downloads Fabulously Optimized (.mrpack and CurseForge ZIP) into temporary folders"]
async fn live_local_mrpack_and_curseforge_zip() {
    let api = CatalogApi::new(&LauncherPaths::discover().unwrap());
    let filter = BrowseCompatibility {
        minecraft: Some("1.21.1".into()),
        loader: Some("fabric".into()),
    };
    for (provider, project) in [
        (Provider::Modrinth, "1KVo5zza"),
        (Provider::CurseForge, "396246"),
    ] {
        let details = api
            .browse_filtered_details(provider, BrowseType::Modpack, project, Some(&filter))
            .await
            .unwrap();
        let release = details.versions.iter().find(|v| v.file.is_some()).unwrap();
        let file = release.file.clone().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let path = downloads.path().join(&file.name);
        download(&file.url, &path).await;
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let kind = modpack::local_modpack(&path);
        println!(
            "{} {}: {} → {kind:?}",
            provider.label(),
            release.name,
            file.name
        );
        match provider {
            Provider::Modrinth => {
                assert_eq!(kind, Some(LocalModpack::Modrinth));
                let instance = modpack::install_local(
                    store.clone(),
                    path,
                    DownloadControl::default(),
                    Arc::new(|_| {}),
                )
                .await
                .unwrap();
                println!(
                    "  instance {} / {} {:?} {:?} / {} files in mods",
                    instance.name,
                    instance.version,
                    instance.loader,
                    instance.loader_version,
                    mods(&store, &instance.name)
                );
                assert_eq!(instance.version, "1.21.1");
                assert!(mods(&store, &instance.name) > 10);
            }
            Provider::CurseForge => {
                assert_eq!(kind, Some(LocalModpack::CurseForge));
                let pack = modpack::prepare_local_curseforge(
                    api.clone(),
                    store.clone(),
                    path,
                    DownloadControl::default(),
                    Arc::new(|_| {}),
                )
                .await
                .unwrap();
                let manual = pack.missing_files();
                println!("  {} manual («Navegador») files:", manual.len());
                for file in manual {
                    println!("    {} / {} bytes / {}", file.name, file.size, file.url);
                }
                if manual.is_empty() {
                    let instance = pack
                        .install(DownloadControl::default(), Arc::new(|_| {}))
                        .await
                        .unwrap();
                    println!(
                        "  instance {} / {} files in mods",
                        instance.name,
                        mods(&store, &instance.name)
                    );
                } else {
                    // Nothing is published until the manual files arrive.
                    drop(pack);
                    let instances = LauncherPaths::new(root.path()).instances();
                    assert!(
                        std::fs::read_dir(instances)
                            .map(|mut dir| dir.next().is_none())
                            .unwrap_or(true)
                    );
                }
            }
        }
    }
}
