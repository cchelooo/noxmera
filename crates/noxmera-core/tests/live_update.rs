//! Optional: «Download and update» with real Modrinth files in a temporary library. Iris
//! names the exact Sodium versions it works with, so updating Sodium alone stops it.
#![cfg(feature = "network")]
use noxmera_core::{
    Instance, InstanceStore, LauncherPaths,
    game::GameLauncher,
    mod_catalog::{
        CatalogApi, Change, ChosenMod, Compatibility, Decision, DownloadControl, InstallPlan,
        Outcome, Provider, Release, install_reviewed, plan_repair,
    },
    mods::ModStore,
};
use std::{sync::Arc, time::Instant};

const SODIUM: &str = "AANobbMI";
const IRIS: &str = "YL57xq9U";
const LITHIUM: &str = "gvQqBUqZ";
const MOD_MENU: &str = "mOgUt4GM";

struct Live {
    _root: tempfile::TempDir,
    store: InstanceStore,
    compatibility: Compatibility,
    api: CatalogApi,
}
impl Live {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("Live".into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        instance.loader_version = Some("0.16.14".into());
        store.create(&instance).unwrap();
        Self {
            _root: root,
            compatibility: Compatibility::from_instance(&instance),
            api: CatalogApi::new(store.paths()),
            store,
        }
    }
    fn mods(&self) -> ModStore {
        ModStore::new(self.store.clone(), "Live".into())
    }
    fn files(&self) -> Vec<String> {
        let mut files: Vec<_> = self
            .mods()
            .installed_mod_ids()
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        files.sort();
        files
    }
    async fn releases(&self, project: &str) -> Vec<Release> {
        let releases = self
            .api
            .mod_releases(project, &self.compatibility)
            .await
            .unwrap();
        let releases = releases.iter();
        releases
            .filter(|r| r.channel == "release")
            .cloned()
            .collect()
    }
    async fn plan(&self, release: &Release) -> InstallPlan {
        let choice = ChosenMod {
            provider: Provider::Modrinth,
            project: release.project.clone(),
            version: release.id.clone(),
            title: release.name.clone(),
            icon: None,
        };
        let plan = self
            .api
            .plan(
                self.store.clone(),
                "Live".into(),
                self.compatibility.clone(),
                vec![choice],
            )
            .await
            .unwrap();
        for item in &plan.files {
            println!(
                "  plan: {} {} | {:?} | dependency {} | installed {}",
                item.choice.title,
                item.version_name,
                item.change(),
                item.dependency,
                item.installed.is_some()
            );
        }
        plan
    }
    async fn install(&self, plan: InstallPlan) -> Result<usize, Box<Decision>> {
        let start = Instant::now();
        let outcome = install_reviewed(
            self.api.clone(),
            plan,
            self.store.clone(),
            GameLauncher::default(),
            DownloadControl::default(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
        println!("  took {:.1?}", start.elapsed());
        match outcome {
            Outcome::Installed(count, _) => Ok(count),
            Outcome::Decide(decision) => {
                for problem in &decision.problems {
                    println!("  problem: {problem}");
                }
                for item in &decision.also {
                    println!("  also: {} {}", item.choice.title, item.version_name);
                }
                Err(decision)
            }
        }
    }
}

#[tokio::test]
#[ignore = "downloads real mods from Modrinth into a temporary library"]
async fn live_updating_sodium_takes_iris_with_it_and_can_be_undone() {
    let live = Live::new();
    let iris = live.releases(IRIS).await;
    println!("oldest Iris with its dependencies");
    let plan = live.plan(iris.last().unwrap()).await;
    if let Err(decision) = live.install(plan).await {
        // Its author names no version of Sodium: the one of its time is found.
        let together = decision.together.expect("a Sodium of its time");
        live.install(together)
            .await
            .ok()
            .expect("nothing left to ask");
    }
    let before = live.files();
    println!("{before:#?}");

    let undo = || {
        let mods = live.mods();
        let change = mods.last_change().unwrap().unwrap();
        mods.undo_change(change.id).unwrap();
        assert_eq!(live.files(), before);
    };

    println!("newest Iris: its author names a newer Sodium, which is updated too");
    let plan = live.plan(&iris[0]).await;
    assert!(
        plan.files
            .iter()
            .all(|item| item.change() == Some(Change::Update))
    );
    let named = plan.files.iter().find(|item| item.dependency).unwrap();
    let named = named.choice.version.clone();
    live.install(plan).await.ok().expect("nothing to ask");
    println!("{:#?}", live.files());
    undo();

    println!("that Sodium alone: Iris has to follow");
    let sodium = live.releases(SODIUM).await;
    let all = live.api.mod_releases(SODIUM, &live.compatibility).await;
    let all = all.unwrap();
    let plan = live
        .plan(all.iter().find(|release| release.id == named).unwrap())
        .await;
    let decision = live.install(plan).await.expect_err("Iris must stop it");
    assert_eq!(live.files(), before, "asking changes nothing");
    assert!(
        decision
            .problems
            .iter()
            .any(|problem| problem.name == "Iris")
    );
    assert!(decision.without.is_none());
    let together = decision.together.expect("a newer Iris works with it");
    live.install(together)
        .await
        .ok()
        .expect("nothing left to ask");
    println!("{:#?}", live.files());
    assert_eq!(live.files().len(), before.len());
    undo();

    // In December 2026 no Iris for 1.21.1 accepted it; this may change.
    println!("newest Sodium");
    let plan = live.plan(&sodium[0]).await;
    match live.install(plan).await {
        Ok(count) => println!("installed {count}"),
        Err(decision) => println!("solution: {}", decision.together.is_some()),
    }
}

/// What a mod brought leaves with it, unless another one uses it.
#[tokio::test]
#[ignore = "downloads real mods from Modrinth into a temporary library"]
async fn live_deleting_a_mod_offers_the_dependencies_it_brought() {
    let live = Live::new();
    let offered = |file: &str| {
        let start = Instant::now();
        let after = live.mods().after_removing(&[file.to_owned()]).unwrap();
        println!("  asked in {:.0?}: {after:#?}", start.elapsed());
        after
    };
    let menu = live.releases(MOD_MENU).await;
    let plan = live.plan(&menu[0]).await;
    let chosen = plan.files.iter().find(|item| !item.dependency).unwrap();
    let chosen = chosen.file.name.clone();
    let brought = plan.files.len() - 1;
    assert!(brought > 0, "it brought nothing");
    live.install(plan).await.ok().expect("nothing to ask");
    let after = offered(&chosen);
    assert!(after.broken.is_empty());
    assert_eq!(after.unused.len(), brought);
    assert!(after.unused.iter().all(|item| item.brought && item.chosen));

    println!("Lithium needs none of them; Iris brings its own");
    for project in [LITHIUM, IRIS] {
        let plan = live.plan(&live.releases(project).await[0]).await;
        if let Err(decision) = live.install(plan).await {
            let together = decision.together.expect("versions that work together");
            live.install(together).await.ok().expect("nothing to ask");
        }
    }
    let files = live.files();
    println!("{files:#?}");
    offered(&chosen);
    let sodium = files
        .iter()
        .find(|name| name.starts_with("sodium"))
        .unwrap();
    let after = offered(sodium);
    assert_eq!(after.broken_files().len(), 1, "Iris needs it");
    // In December 2026 these mods carried the parts of Fabric API they use, so nothing
    // broke without it: checked against their metadata.
    if let Some(api) = files.iter().find(|name| name.starts_with("fabric-api")) {
        offered(api);
    }
}

/// Prints why a search gives up.
struct Printed;
impl log::Log for Printed {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("noxmera_core::mod_catalog")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            println!("    log: {}", record.args());
        }
    }
    fn flush(&self) {}
}

/// A library with a copy of a real instance: `NOXMERA_REPAIR_ROOT` and its name in
/// `NOXMERA_REPAIR_NAME`. Its mods folder is changed and undone.
#[tokio::test]
#[ignore = "repairs a copy of a real instance with mods from Modrinth"]
async fn live_repairing_the_conflicts_of_a_copied_instance() {
    let root = std::env::var("NOXMERA_REPAIR_ROOT").expect("NOXMERA_REPAIR_ROOT");
    let name = std::env::var("NOXMERA_REPAIR_NAME").expect("NOXMERA_REPAIR_NAME");
    let store = InstanceStore::new(LauncherPaths::new(std::path::Path::new(&root)));
    let folder = store.directory(&name).unwrap().join("mods");
    let review = || noxmera_core::mods::review::review(&folder, "fabric", "1.21.1");
    let _ = log::set_logger(&Printed).map(|()| log::set_max_level(log::LevelFilter::Info));
    let findings = review();
    let mut files: Vec<String> = findings.iter().flat_map(|f| f.files().to_vec()).collect();
    files.sort();
    files.dedup();
    println!("{} conflicts in {files:?}", findings.len());
    let start = Instant::now();
    let last = std::sync::Mutex::new(String::new());
    let repair = plan_repair(
        CatalogApi::new(store.paths()),
        name.clone(),
        files,
        store.clone(),
        GameLauncher::default(),
        DownloadControl::default(),
        Arc::new(move |value| {
            let mut last = last.lock().unwrap();
            if *last != value.file {
                println!(
                    "    {:.1?} {:?} {}",
                    start.elapsed(),
                    value.phase,
                    value.file
                );
                *last = value.file;
            }
        }),
    )
    .await
    .unwrap();
    println!("looked for {:.1?}", start.elapsed());
    for problem in &repair.unsolved {
        println!("  unsolved: {problem}");
    }
    for problem in &repair.blockers {
        println!("  in the way: {problem}");
    }
    for (label, plan) in [("careful", &repair.plan), ("full", &repair.full)] {
        for item in plan.iter().flat_map(|plan| &plan.files) {
            let old: Vec<_> = item.replaces.iter().map(|old| &old.version).collect();
            println!(
                "  {label}: {} {old:?} -> {}",
                item.choice.title, item.version_name
            );
        }
    }
    let Some(plan) = repair.full.or(repair.plan) else {
        return;
    };
    let progress = Arc::new(|_: &str| {});
    let game = GameLauncher::default();
    let count = noxmera_core::mod_catalog::install(plan, store.clone(), game, progress);
    println!("installed {}", count.await.unwrap());
    let left = review();
    println!("left: {left:?}");
    assert_eq!(left.is_empty(), repair.hopeless.is_empty());
}
