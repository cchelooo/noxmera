//! Optional: real Modrinth files in a temporary library. Sodium 0.9.3 refuses More
//! Culling 1.9.1 and More Culling 1.9.2 refuses Sodium 0.9.2, so only updating both
//! at once works; undoing brings back the same files.
#![cfg(feature = "network")]
use noxmera_core::{
    Instance, InstanceStore, LauncherPaths,
    game::GameLauncher,
    mod_catalog::{self, CatalogApi, ChosenMod, Compatibility, Provider, Release},
    mods::{Leaving, ModStore},
};
use std::sync::Arc;

const SODIUM: &str = "AANobbMI";
const CULLING: &str = "moreculling";

fn choice(release: &Release) -> ChosenMod {
    ChosenMod {
        provider: Provider::Modrinth,
        project: release.project.clone(),
        version: release.id.clone(),
        title: release.name.clone(),
        icon: None,
    }
}

#[tokio::test]
#[ignore = "downloads real mods from Modrinth into a temporary library"]
async fn live_sodium_and_more_culling_only_update_together_and_can_be_undone() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mut instance = Instance::new("Live".into(), "26.3".into());
    instance.loader = Some("fabric".into());
    instance.loader_version = Some("0.20.1".into());
    store.create(&instance).unwrap();
    let compatibility = Compatibility::from_instance(&instance);
    let api = CatalogApi::new(store.paths());
    let mods = ModStore::new(store.clone(), "Live".into());
    let install = async |choices: Vec<ChosenMod>, leaving: Leaving| {
        let plan = api
            .plan_optimization(
                store.clone(),
                "Live".into(),
                compatibility.clone(),
                choices,
                leaving,
            )
            .await?;
        mod_catalog::install(
            plan,
            store.clone(),
            GameLauncher::default(),
            Arc::new(|_| {}),
        )
        .await
    };
    let files = || -> Vec<(String, String)> {
        let mut files: Vec<_> = mods
            .installed_mod_ids()
            .unwrap()
            .into_iter()
            .map(|(name, _)| {
                let sha1 = mods.sha1(&name).unwrap();
                (name, sha1)
            })
            .collect();
        files.sort();
        files
    };
    let exact = async |project: &str, version: &str| {
        api.exact_mod_release(project, version, &compatibility)
            .await
            .unwrap()
            .unwrap()
    };
    let old = [
        exact(SODIUM, "bAZQdGpg").await,
        exact(CULLING, "5jIORlSK").await,
    ];
    install(old.iter().map(choice).collect(), Leaving::default())
        .await
        .unwrap();
    let start = files();
    println!("installed: {start:#?}");
    let mut names = Vec::new();
    let mut newer = Vec::new();
    for (release, project) in old.iter().zip([SODIUM, CULLING]) {
        let file = release.file.as_ref().unwrap();
        names.push(file.name.clone());
        newer.push(
            api.newer_stable_release(project, &compatibility, &file.sha1)
                .await
                .unwrap()
                .expect("a newer stable release"),
        );
    }
    for index in 0..2 {
        let leaving = Leaving {
            replaced: vec![names[index].clone()],
            ..Default::default()
        };
        let alone = install(vec![choice(&newer[index])], leaving).await;
        println!("{} alone: {alone:?}", newer[index].name);
        assert!(alone.is_err());
        assert_eq!(
            files(),
            start,
            "a refused change leaves the files as they were"
        );
    }
    let leaving = Leaving {
        replaced: names,
        ..Default::default()
    };
    install(newer.iter().map(choice).collect(), leaving)
        .await
        .unwrap();
    println!("updated: {:#?}", files());
    assert_ne!(files(), start);
    let change = mods.last_optimization().unwrap().unwrap();
    mods.undo_optimization(change.id).unwrap();
    assert_eq!(files(), start);
}
