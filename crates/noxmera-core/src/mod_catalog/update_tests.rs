//! Every case of «Download and update», with a local catalog and made-up JARs. The files
//! wait in the content cache, so nothing is downloaded from a CDN.
use super::tests::Server;
use super::*;
use crate::{
    Instance, InstanceStore,
    game::GameLauncher,
    mods::{ModStore, review::Problem},
};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, io::Write, path::PathBuf};

/// A Fabric JAR; `rest` is extra metadata such as `"depends":{…}`.
fn jar(id: &str, version: &str, rest: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(",{rest}")
    };
    write!(
        zip,
        r#"{{"schemaVersion":1,"id":"{id}","name":"{id}","version":"{version}"{rest}}}"#
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}

/// Published versions are named `{project}-{number}`, on day `number` of the month.
struct Catalog {
    _root: tempfile::TempDir,
    store: InstanceStore,
    versions: HashMap<String, Vec<Value>>,
    jars: HashMap<String, Vec<u8>>,
    server: Option<Server>,
    api: Option<CatalogApi>,
}
impl Catalog {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("test".into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        store.create(&instance).unwrap();
        std::fs::create_dir_all(store.directory("test").unwrap().join("mods")).unwrap();
        Self {
            _root: root,
            store,
            versions: HashMap::new(),
            jars: HashMap::new(),
            server: None,
            api: None,
        }
    }
    /// `needs`: (project, version ID it names).
    fn publish(
        mut self,
        project: &str,
        number: u32,
        rest: &str,
        needs: &[(&str, Option<&str>)],
    ) -> Self {
        let id = format!("{project}-{number}");
        let bytes = jar(project, &format!("{number}.0.0"), rest);
        let sha1 = hex::encode(Sha1::digest(&bytes));
        let cached = self
            .store
            .paths()
            .root()
            .join("cache/content")
            .join(&sha1[..2]);
        std::fs::create_dir_all(&cached).unwrap();
        std::fs::write(cached.join(&sha1), &bytes).unwrap();
        let needs: Vec<_> = needs
            .iter()
            .map(|(project, version)| {
                json!({"project_id":project,"version_id":version,"dependency_type":"required"})
            })
            .collect();
        let version = json!({
            "id": id, "project_id": project, "name": id, "version_number": id,
            "version_type": "release", "date_published": format!("2026-01-{number:02}"),
            "game_versions": ["1.21.1"], "loaders": ["fabric"], "dependencies": needs,
            "files": [{"filename": format!("{id}.jar"), "size": bytes.len(), "primary": true,
                "url": format!("https://cdn.modrinth.com/{project}/{id}.jar"),
                "hashes": {"sha1": sha1}}],
        });
        self.versions
            .entry(project.into())
            .or_default()
            .insert(0, version);
        self.jars.insert(id, bytes);
        self
    }
    fn mods(&self) -> PathBuf {
        self.store.directory("test").unwrap().join("mods")
    }
    fn list(&self) -> ModStore {
        ModStore::new(self.store.clone(), "test".into())
    }
    fn put(&self, file: &str, id: &str) {
        std::fs::write(self.mods().join(file), &self.jars[id]).unwrap();
    }
    /// Puts published versions in the instance, as downloaded.
    fn with(self, installed: &[&str]) -> Self {
        for id in installed {
            self.put(&format!("{id}.jar"), id);
        }
        self
    }
    fn files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(self.mods())
            .unwrap()
            .flatten()
            .map(|entry| {
                let name = entry.file_name().into_string().unwrap();
                (name, std::fs::read(entry.path()).unwrap())
            })
            .collect();
        files.sort();
        files
    }
    fn names(&self) -> Vec<String> {
        self.files().into_iter().map(|(name, _)| name).collect()
    }
    fn api(&mut self) -> CatalogApi {
        if self.api.is_none() {
            let mut routes = HashMap::new();
            let mut by_hash = serde_json::Map::new();
            for (project, versions) in &self.versions {
                routes.insert(format!("/project/{project}/version"), json!(versions));
                routes.insert(
                    format!("/project/{project}"),
                    json!({"title": project, "description": "", "body": ""}),
                );
                for version in versions {
                    let id = version["id"].as_str().unwrap();
                    routes.insert(format!("/version/{id}"), version.clone());
                    let sha1 = version["files"][0]["hashes"]["sha1"].as_str().unwrap();
                    by_hash.insert(sha1.into(), version.clone());
                }
            }
            routes.insert("/version_files".into(), Value::Object(by_hash));
            let hits = self.versions.keys().map(|project| {
                json!({"project_id": project, "title": project, "description": "",
                    "author": "", "versions": ["1.21.1"], "project_type": "mod"})
            });
            let hits: Vec<_> = hits.collect();
            routes.insert(
                "/search".into(),
                json!({"total_hits": hits.len(), "hits": hits}),
            );
            let server = Server::new(routes);
            self.api = Some(server.api());
            self.server = Some(server);
        }
        self.api.clone().unwrap()
    }
    async fn plan(&mut self, wanted: &[&str]) -> Result<InstallPlan, String> {
        let choices = wanted
            .iter()
            .map(|id| {
                let project = id.rsplit_once('-').unwrap().0;
                ChosenMod {
                    provider: Provider::Modrinth,
                    project: project.into(),
                    version: (*id).into(),
                    title: project.into(),
                    icon: None,
                }
            })
            .collect();
        let compatibility = Compatibility {
            kind: ContentKind::Mod,
            minecraft: "1.21.1".into(),
            loader: "fabric".into(),
        };
        self.api()
            .plan(self.store.clone(), "test".into(), compatibility, choices)
            .await
    }
    async fn install(&mut self, plan: InstallPlan) -> Result<Outcome, String> {
        self.install_with(plan, GameLauncher::default()).await
    }
    async fn install_with(
        &mut self,
        plan: InstallPlan,
        game: GameLauncher,
    ) -> Result<Outcome, String> {
        install_reviewed(
            self.api(),
            plan,
            self.store.clone(),
            game,
            DownloadControl::default(),
            Arc::new(|_| {}),
        )
        .await
    }
    /// Installs what needs no answer.
    async fn installs(&mut self, plan: InstallPlan) -> usize {
        match self.install(plan).await.unwrap() {
            Outcome::Installed(count, _) => count,
            Outcome::Decide(decision) => panic!("asked about {:?}", decision.problems),
        }
    }
    /// The question, after checking that asking changed nothing.
    async fn asks(&mut self, plan: InstallPlan) -> Decision {
        let before = self.files();
        let Outcome::Decide(decision) = self.install(plan).await.unwrap() else {
            panic!("installed without asking");
        };
        assert_eq!(self.files(), before, "asking must not change the instance");
        *decision
    }
    async fn repair(&mut self, files: &[&str]) -> Repair {
        plan_repair(
            self.api(),
            "test".into(),
            files.iter().map(|file| (*file).to_owned()).collect(),
            self.store.clone(),
            GameLauncher::default(),
            DownloadControl::default(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap()
    }
    fn undo(&self) {
        let change = self.list().last_change().unwrap().unwrap();
        self.list().undo_change(change.id).unwrap();
    }
}
fn row<'a>(plan: &'a InstallPlan, project: &str) -> &'a PlannedMod {
    let mut files = plan.files.iter();
    files.find(|item| item.choice.project == project).unwrap()
}
fn versions(plan: &InstallPlan) -> Vec<&str> {
    let mut found: Vec<_> = plan
        .files
        .iter()
        .map(|item| item.choice.version.as_str())
        .collect();
    found.sort_unstable();
    found
}
fn problems_text(problems: &[Problem]) -> Vec<String> {
    problems.iter().map(|problem| problem.to_string()).collect()
}
fn problems(decision: &Decision) -> Vec<String> {
    decision.problems.iter().map(ToString::to_string).collect()
}

/// Case 1, and undoing (case 11).
#[tokio::test]
async fn an_older_version_is_updated_its_dependency_stays_and_undo_restores_both() {
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("mod", 1, "", &[("base", None)])
        .publish(
            "mod",
            2,
            r#""depends":{"base":">=1.0.0"}"#,
            &[("base", None)],
        )
        .with(&["base-1", "mod-1"]);
    let before = it.files();
    let plan = it.plan(&["mod-2"]).await.unwrap();
    let new = row(&plan, "mod");
    assert_eq!(new.change(), Some(Change::Update));
    assert_eq!(new.replaces[0].version, "mod-1");
    assert!(!new.stays_disabled());
    let base = row(&plan, "base");
    assert!(base.dependency && base.installed.is_some() && base.replaces.is_empty());
    assert_eq!(it.installs(plan).await, 1);
    assert_eq!(it.names(), ["base-1.jar", "mod-2.jar"]);
    it.undo();
    assert_eq!(it.files(), before);
}

/// Case 2, when the author names the version.
#[tokio::test]
async fn a_dependency_is_updated_when_a_newer_one_is_named_and_kept_when_it_is_older() {
    let catalog = || {
        Catalog::new()
            .publish("base", 1, "", &[])
            .publish("base", 2, "", &[])
            .publish("base", 3, "", &[])
            .publish("mod", 2, "", &[("base", Some("base-2"))])
    };
    let mut it = catalog().with(&["base-1"]);
    let plan = it.plan(&["mod-2"]).await.unwrap();
    assert_eq!(row(&plan, "base").change(), Some(Change::Update));
    assert_eq!(it.installs(plan).await, 2);
    assert_eq!(it.names(), ["base-2.jar", "mod-2.jar"]);

    let mut it = catalog().with(&["base-3"]);
    let plan = it.plan(&["mod-2"]).await.unwrap();
    assert!(
        row(&plan, "base").installed.is_some(),
        "a newer copy is never lowered"
    );
    assert_eq!(it.installs(plan).await, 1);
    assert_eq!(it.names(), ["base-3.jar", "mod-2.jar"]);
}

/// Case 2, when only the JAR says it.
#[tokio::test]
async fn a_dependency_too_old_for_the_new_version_is_asked_about() {
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("mod", 1, "", &[("base", None)])
        .publish(
            "mod",
            2,
            r#""depends":{"base":">=2.0.0"}"#,
            &[("base", None)],
        )
        .publish("other", 1, "", &[])
        .with(&["base-1", "mod-1"]);
    let plan = it.plan(&["mod-2", "other-1"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert_eq!(problems(&decision), ["mod no admite base 1.0.0"]);
    let also: Vec<_> = decision
        .also
        .iter()
        .map(|item| item.choice.version.as_str())
        .collect();
    assert_eq!(also, ["base-2"]);
    let left: Vec<_> = decision
        .left_out
        .iter()
        .map(|item| item.choice.version.as_str())
        .collect();
    assert_eq!(left, ["mod-2"]);
    // Leaving the update out keeps the rest of the list.
    assert_eq!(versions(decision.without.as_ref().unwrap()), ["other-1"]);
    let together = decision.together.unwrap();
    assert_eq!(row(&together, "base").change(), Some(Change::Update));
    assert_eq!(it.installs(together).await, 3);
    assert_eq!(it.names(), ["base-2.jar", "mod-2.jar", "other-1.jar"]);
}

/// Case 3.
#[tokio::test]
async fn a_mod_that_the_update_breaks_is_updated_too_or_the_update_is_left_out() {
    let mut it = Catalog::new()
        .publish("sodium", 1, "", &[])
        .publish("sodium", 2, "", &[])
        .publish(
            "extra",
            1,
            r#""depends":{"sodium":"1.0.0"}"#,
            &[("sodium", None)],
        )
        .publish(
            "extra",
            2,
            r#""depends":{"sodium":">=2.0.0"}"#,
            &[("sodium", None)],
        )
        .with(&["sodium-1", "extra-1"]);
    let before = it.files();
    let plan = it.plan(&["sodium-2"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert_eq!(problems(&decision), ["extra no admite sodium 2.0.0"]);
    assert!(decision.without.is_none(), "nothing else was selected");
    let together = decision.together.unwrap();
    assert_eq!(versions(&together), ["extra-2", "sodium-2"]);
    assert_eq!(row(&together, "extra").replaces[0].version, "extra-1");
    assert_eq!(it.installs(together).await, 2);
    assert_eq!(it.names(), ["extra-2.jar", "sodium-2.jar"]);
    // One change, one undo.
    it.undo();
    assert_eq!(it.files(), before);
}

#[tokio::test]
async fn without_a_version_that_works_only_leaving_it_out_is_offered() {
    let mut it = Catalog::new()
        .publish("sodium", 1, "", &[])
        .publish("sodium", 2, "", &[])
        .publish(
            "extra",
            1,
            r#""depends":{"sodium":"1.0.0"}"#,
            &[("sodium", None)],
        )
        // Newer, and it does not work with the new Sodium either.
        .publish(
            "extra",
            2,
            r#""breaks":{"sodium":">=2.0.0"}"#,
            &[("sodium", None)],
        )
        .publish("lib", 1, "", &[])
        .publish("sodium", 3, "", &[("lib", None)])
        .publish("other", 1, "", &[])
        .with(&["sodium-1", "extra-1"]);
    let plan = it.plan(&["sodium-3", "other-1"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert!(decision.together.is_none());
    // The dependency that only the update needed goes with it.
    let without = decision.without.unwrap();
    assert_eq!(versions(&without), ["other-1"]);
    assert_eq!(it.installs(without).await, 1);
    assert_eq!(it.names(), ["extra-1.jar", "other-1.jar", "sodium-1.jar"]);
}

/// Case 4.
#[tokio::test]
async fn going_back_to_an_older_version_says_so_and_takes_its_partner_back() {
    let mut it = Catalog::new()
        .publish("sodium", 1, "", &[])
        .publish("sodium", 2, "", &[])
        .publish(
            "extra",
            1,
            r#""depends":{"sodium":"1.0.0"}"#,
            &[("sodium", None)],
        )
        .publish(
            "extra",
            2,
            r#""depends":{"sodium":">=2.0.0"}"#,
            &[("sodium", None)],
        )
        .with(&["sodium-2", "extra-2"]);
    let plan = it.plan(&["sodium-1"]).await.unwrap();
    assert_eq!(row(&plan, "sodium").change(), Some(Change::Downgrade));
    let together = it.asks(plan).await.together.unwrap();
    assert_eq!(row(&together, "extra").change(), Some(Change::Downgrade));
    it.installs(together).await;
    assert_eq!(it.names(), ["extra-1.jar", "sodium-1.jar"]);
}

/// Case 5.
#[tokio::test]
async fn a_disabled_mod_is_updated_and_stays_disabled() {
    let mut it = Catalog::new()
        .publish("mod", 1, "", &[])
        .publish("mod", 2, "", &[]);
    it.put("mod-1.jar.disabled", "mod-1");
    let before = it.files();
    let same = it.plan(&["mod-1"]).await.unwrap();
    assert_eq!(
        same.download_count(),
        0,
        "the same version is not downloaded again"
    );
    let plan = it.plan(&["mod-2"]).await.unwrap();
    assert!(row(&plan, "mod").stays_disabled());
    assert_eq!(it.installs(plan).await, 1);
    assert_eq!(it.names(), ["mod-2.jar.disabled"]);
    it.undo();
    assert_eq!(it.files(), before);
}

#[tokio::test]
async fn a_disabled_copy_does_not_count_for_a_mod_that_needs_it() {
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("mod", 1, "", &[("base", None)]);
    it.put("base-1.jar.disabled", "base-1");
    let plan = it.plan(&["mod-1"]).await.unwrap();
    assert!(row(&plan, "base").replaces.is_empty());
    assert_eq!(it.installs(plan).await, 2);
    assert_eq!(
        it.names(),
        ["base-1.jar.disabled", "base-2.jar", "mod-1.jar"]
    );
}

/// Case 6: the provider does not know the file, its mod ID does.
#[tokio::test]
async fn a_jar_put_by_hand_is_recognized_by_its_mod_id_and_asked_about() {
    for (own, change) in [("0.5.0", Change::Update), ("custom build", Change::Replace)] {
        let mut it = Catalog::new()
            .publish("mod", 2, "", &[])
            .publish("other", 1, "", &[]);
        std::fs::write(it.mods().join("mine.jar"), jar("mod", own, "")).unwrap();
        let before = it.files();
        let plan = it.plan(&["mod-2", "other-1"]).await.unwrap();
        assert!(row(&plan, "mod").replaces.is_empty());
        let decision = it.asks(plan).await;
        assert!(decision.problems.is_empty());
        let (title, copy) = &decision.copies[0];
        assert_eq!(
            (title.as_str(), copy.file_name.as_str()),
            ("mod", "mine.jar")
        );
        assert_eq!((copy.version.as_str(), copy.change), (own, change));
        assert_eq!(versions(decision.without.as_ref().unwrap()), ["other-1"]);
        it.installs(decision.together.unwrap()).await;
        assert_eq!(it.names(), ["mod-2.jar", "other-1.jar"]);
        it.undo();
        assert_eq!(it.files(), before);
    }
}

#[tokio::test]
async fn a_disabled_jar_put_by_hand_stays_disabled_unless_another_copy_is_active() {
    let mut it = Catalog::new()
        .publish("mod", 1, "", &[])
        .publish("mod", 2, "", &[]);
    std::fs::write(it.mods().join("mine.jar.disabled"), jar("mod", "0.5.0", "")).unwrap();
    let plan = it.plan(&["mod-2"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert!(!decision.copies[0].1.enabled);
    it.installs(decision.together.unwrap()).await;
    assert_eq!(it.names(), ["mod-2.jar.disabled"]);

    // The catalog knows the disabled copy, but the one that loads was put by hand.
    let mut it = Catalog::new()
        .publish("mod", 1, "", &[])
        .publish("mod", 2, "", &[]);
    it.put("mod-1.jar.disabled", "mod-1");
    std::fs::write(it.mods().join("mine.jar"), jar("mod", "0.5.0", "")).unwrap();
    let plan = it.plan(&["mod-2"]).await.unwrap();
    let together = it.asks(plan).await.together.unwrap();
    it.installs(together).await;
    assert_eq!(it.names(), ["mod-1.jar.disabled", "mod-2.jar"]);
}

/// Case 8.
#[tokio::test]
async fn a_chain_of_updates_is_followed_to_the_end() {
    let mut it = Catalog::new()
        .publish("a", 1, "", &[])
        .publish("a", 2, "", &[])
        .publish("b", 1, r#""depends":{"a":"1.0.0"}"#, &[])
        .publish("b", 2, r#""depends":{"a":"2.0.0"}"#, &[])
        .publish("c", 1, r#""depends":{"b":"1.0.0"}"#, &[])
        // It also brings a library that was not there.
        .publish("lib", 1, "", &[])
        .publish(
            "c",
            2,
            r#""depends":{"b":"2.0.0","lib":"*"}"#,
            &[("lib", None)],
        )
        .with(&["a-1", "b-1", "c-1"]);
    let plan = it.plan(&["a-2"]).await.unwrap();
    let decision = it.asks(plan).await;
    let together = decision.together.unwrap();
    assert_eq!(versions(&together), ["a-2", "b-2", "c-2", "lib-1"]);
    assert_eq!(decision.also.len(), 3);
    assert_eq!(it.installs(together).await, 4);
    assert_eq!(it.names(), ["a-2.jar", "b-2.jar", "c-2.jar", "lib-1.jar"]);
}

/// Case 9.
#[tokio::test]
async fn two_mods_naming_different_versions_of_a_dependency_get_one_that_fits_both() {
    let catalog = |first: &str, second: &str| {
        Catalog::new()
            .publish("base", 1, "", &[])
            .publish("base", 2, "", &[])
            .publish("base", 3, "", &[])
            .publish("one", 1, first, &[("base", Some("base-1"))])
            .publish("two", 1, second, &[("base", Some("base-3"))])
    };
    // The newest named one works for both.
    let mut it = catalog("", "");
    let plan = it.plan(&["one-1", "two-1"]).await.unwrap();
    assert_eq!(versions(&plan), ["base-3", "one-1", "two-1"]);
    it.installs(plan).await;
    // Only the one in the middle does.
    let mut it = catalog(
        r#""depends":{"base":"<3.0.0"}"#,
        r#""depends":{"base":">=2.0.0"}"#,
    );
    let plan = it.plan(&["one-1", "two-1"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert_eq!(problems(&decision), ["one no admite base 3.0.0"]);
    let together = decision.together.unwrap();
    assert_eq!(versions(&together), ["base-2", "one-1", "two-1"]);
    it.installs(together).await;
    // No version fits both.
    let mut it = catalog(
        r#""depends":{"base":"1.0.0"}"#,
        r#""depends":{"base":"3.0.0"}"#,
    );
    let plan = it.plan(&["one-1", "two-1"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert!(decision.together.is_none());
    assert_eq!(
        versions(decision.without.as_ref().unwrap()),
        ["base-3", "two-1"]
    );
}

/// Case 10.
#[tokio::test]
async fn a_mod_that_stands_in_for_another_is_not_replaced_by_it() {
    let mut it = Catalog::new()
        .publish("embeddium", 1, r#""provides":["sodium"]"#, &[])
        .publish("sodium", 2, "", &[])
        .with(&["embeddium-1"]);
    let plan = it.plan(&["sodium-2"]).await.unwrap();
    assert!(row(&plan, "sodium").replaces.is_empty());
    it.installs(plan).await;
    assert_eq!(it.names(), ["embeddium-1.jar", "sodium-2.jar"]);
}

/// Case 12: new mods can be added while playing; loaded ones cannot be replaced.
#[tokio::test]
async fn a_mod_is_not_replaced_while_minecraft_runs() {
    let mut it = Catalog::new()
        .publish("mod", 1, "", &[])
        .publish("mod", 2, "", &[])
        .publish("other", 1, "", &[])
        .with(&["mod-1"]);
    let game = GameLauncher::default();
    game.mark_running("test");
    let plan = it.plan(&["mod-2"]).await.unwrap();
    let error = it.install_with(plan, game.clone()).await.err().unwrap();
    assert!(error.contains("Cierra Minecraft"), "{error}");
    assert_eq!(it.names(), ["mod-1.jar"]);
    let plan = it.plan(&["other-1"]).await.unwrap();
    assert!(it.install_with(plan, game).await.is_ok());
}

#[tokio::test]
async fn installing_without_dependencies_does_not_ask_about_them() {
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish(
            "mod",
            2,
            r#""depends":{"base":">=2.0.0"}"#,
            &[("base", None)],
        )
        .publish("addon", 1, r#""depends":{"mod":"1.0.0"}"#, &[])
        .publish("mod", 1, "", &[])
        .with(&["base-1", "addon-1", "mod-1"]);
    let plan = it.plan(&["mod-2"]).await.unwrap();
    // What it would break in others still counts.
    let decision = it
        .asks(plan.with_selection(false, &Default::default()))
        .await;
    assert_eq!(problems(&decision), ["addon no admite mod 2.0.0"]);
    std::fs::remove_file(it.mods().join("addon-1.jar")).unwrap();
    let plan = it.plan(&["mod-2"]).await.unwrap();
    it.installs(plan.with_selection(false, &Default::default()))
        .await;
    assert_eq!(it.names(), ["base-1.jar", "mod-2.jar"]);
}

/// The version that fits an old mod is far from the newest ones, but from the same days.
#[tokio::test]
async fn an_old_version_finds_the_dependency_of_its_time() {
    let mut it = Catalog::new();
    for number in 1..=20 {
        it = it.publish("base", number, "", &[]);
    }
    let mut it = it.publish("mod", 6, r#""depends":{"base":"5.0.0"}"#, &[("base", None)]);
    let plan = it.plan(&["mod-6"]).await.unwrap();
    let together = it.asks(plan).await.together.unwrap();
    assert_eq!(versions(&together), ["base-5", "mod-6"]);
}

/// Sodium takes Iceberg with it, and the newest Iceberg would break a third mod: the
/// version offered is one that all of them accept, or none is.
#[tokio::test]
async fn what_changes_along_with_an_update_does_not_break_a_third_mod() {
    let catalog = |accepted: &str| {
        Catalog::new()
            .publish("sodium", 1, "", &[])
            .publish("sodium", 2, r#""breaks":{"iceberg":"<2.0.0"}"#, &[])
            .publish("iceberg", 1, "", &[])
            .publish("iceberg", 2, "", &[])
            .publish("iceberg", 3, "", &[])
            .publish(
                "plaques",
                1,
                &format!(r#""depends":{{"iceberg":"{accepted}"}}"#),
                &[],
            )
            .with(&["sodium-1", "iceberg-1", "plaques-1"])
    };
    let mut it = catalog("<3.0.0");
    let plan = it.plan(&["sodium-2"]).await.unwrap();
    let decision = it.asks(plan).await;
    let together = decision.together.unwrap();
    assert_eq!(versions(&together), ["iceberg-2", "sodium-2"]);
    assert_eq!(it.installs(together).await, 2);
    assert_eq!(
        it.names(),
        ["iceberg-2.jar", "plaques-1.jar", "sodium-2.jar"]
    );

    let mut it = catalog("1.0.0");
    let plan = it.plan(&["sodium-2"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert!(decision.together.is_none() && decision.without.is_none());
}

/// Its page does not name the library; without it the game would refuse to open.
#[tokio::test]
async fn a_library_that_only_the_jar_names_is_asked_about() {
    let mut it = Catalog::new()
        .publish("mod", 1, "", &[])
        .publish("mod", 2, r#""depends":{"lib":"*"}"#, &[])
        .with(&["mod-1"]);
    let plan = it.plan(&["mod-2"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert_eq!(
        problems(&decision),
        ["mod necesita lib, que no está instalado"]
    );
    assert!(decision.together.is_none());
}

/// What was already broken is told, and neither blamed on the change nor in its way.
#[tokio::test]
async fn mods_that_did_not_work_before_are_told_apart() {
    let mut it = Catalog::new()
        .publish("api", 1, "", &[])
        .publish("old", 1, r#""depends":{"api":">=2.0.0","gone":"*"}"#, &[])
        .publish("rival", 1, r#""breaks":{"api":"*"}"#, &[])
        .publish("sodium", 1, "", &[])
        .publish("sodium", 2, "", &[])
        .publish("sodium", 3, r#""breaks":{"extra":"*"}"#, &[])
        .publish("extra", 1, "", &[])
        .with(&["api-1", "old-1", "rival-1", "sodium-1", "extra-1"]);
    let told = [
        "old no admite api 1.0.0",
        "old necesita gone, que no está instalado",
        "rival declara que no funciona con api 1.0.0",
    ];
    let plan = it.plan(&["sodium-3"]).await.unwrap();
    let decision = it.asks(plan).await;
    assert_eq!(
        problems(&decision),
        ["sodium declara que no funciona con extra 1.0.0"]
    );
    assert_eq!(problems_text(&decision.already), told);
    let plan = it.plan(&["sodium-2"]).await.unwrap();
    let Outcome::Installed(1, already) = it.install(plan).await.unwrap() else {
        panic!("not installed");
    };
    assert_eq!(problems_text(&already), told);
}

/// The player unticked the dependency: that is an answer already.
#[tokio::test]
async fn a_dependency_taken_out_of_the_list_is_not_asked_about_again() {
    let mut it = Catalog::new()
        .publish("mod", 1, "", &[])
        .publish("mod", 2, r#""depends":{"lib":"*"}"#, &[("lib", None)])
        .publish("lib", 1, "", &[])
        .with(&["mod-1"]);
    let plan = it.plan(&["mod-2"]).await.unwrap();
    let lib = (Provider::Modrinth, "lib".to_owned());
    let plan = plan.with_selection(true, &[lib].into());
    assert_eq!(it.installs(plan).await, 1);
    assert_eq!(it.names(), ["mod-2.jar"]);
}

/// Conflicts that were already there. The mods that ask are fine: what is behind is the
/// base they share, and another mod has to follow it.
#[tokio::test]
async fn a_repair_updates_the_mod_that_is_behind_and_those_that_follow_it() {
    let needs_two = r#""depends":{"base":">=2.0.0"}"#;
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("one", 1, needs_two, &[])
        .publish("two", 1, needs_two, &[])
        .publish("follower", 1, r#""depends":{"base":"1.0.0"}"#, &[])
        .publish("follower", 2, r#""depends":{"base":"2.0.0"}"#, &[])
        .publish("hopeless", 1, r#""depends":{"base":">=9.0.0"}"#, &[])
        .with(&["base-1", "one-1", "two-1", "follower-1", "hopeless-1"]);
    let before = it.files();
    let repair = it
        .repair(&["one-1.jar", "two-1.jar", "hopeless-1.jar"])
        .await;
    assert_eq!(it.files(), before, "looking must not change the instance");
    let unsolved: Vec<_> = repair.unsolved.iter().map(|p| p.file.as_str()).collect();
    assert_eq!(unsolved, ["hopeless-1.jar"]);
    let plan = repair.plan.unwrap();
    assert_eq!(versions(&plan), ["base-2", "follower-2"]);
    let count = install(
        plan,
        it.store.clone(),
        GameLauncher::default(),
        Arc::new(|_| {}),
    );
    assert_eq!(count.await.unwrap(), 2);
    assert_eq!(
        it.names(),
        [
            "base-2.jar",
            "follower-2.jar",
            "hopeless-1.jar",
            "one-1.jar",
            "two-1.jar"
        ]
    );
    it.undo();
    assert_eq!(it.files(), before);
}

/// Solving one would break a mod that works: that one stays, and the others are solved.
/// Turning it off is offered apart.
#[tokio::test]
async fn a_repair_does_not_touch_a_mod_that_works_without_saying_so() {
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("lib", 1, "", &[])
        .publish("lib", 2, "", &[])
        .publish("keeper", 1, r#""depends":{"base":"1.0.0"}"#, &[])
        .publish("addon", 1, r#""depends":{"keeper":"*"}"#, &[])
        .publish("one", 1, r#""depends":{"base":"2.0.0"}"#, &[])
        .publish("two", 1, r#""depends":{"lib":"2.0.0"}"#, &[])
        .with(&["base-1", "lib-1", "keeper-1", "addon-1", "one-1", "two-1"]);
    let before = it.files();
    let alone = it.repair(&["one-1.jar"]).await;
    assert!(alone.plan.is_none());
    assert_eq!(alone.unsolved.len(), 1);
    let repair = it.repair(&["one-1.jar", "two-1.jar"]).await;
    assert_eq!(versions(&repair.plan.unwrap()), ["lib-2"]);
    assert_eq!(
        problems_text(&repair.unsolved),
        ["one no admite base 1.0.0"]
    );
    // What needs the one in the way goes with it.
    assert_eq!(
        problems_text(&repair.blockers),
        [
            "keeper no admite base 2.0.0",
            "addon se quedaría sin keeper"
        ]
    );
    assert!(repair.hopeless.is_empty());
    let full = repair.full.unwrap();
    assert_eq!(versions(&full), ["base-2", "lib-2"]);
    let count = install(
        full,
        it.store.clone(),
        GameLauncher::default(),
        Arc::new(|_| {}),
    );
    assert_eq!(count.await.unwrap(), 2);
    assert_eq!(
        it.names(),
        [
            "addon-1.jar.disabled",
            "base-2.jar",
            "keeper-1.jar.disabled",
            "lib-2.jar",
            "one-1.jar",
            "two-1.jar"
        ]
    );
    it.undo();
    assert_eq!(it.files(), before);
}

/// The crash notice downloads what is missing only when that is all it takes.
#[tokio::test]
async fn a_missing_mod_is_installed_only_if_it_suits_everyone_who_needs_it() {
    let catalog = || {
        Catalog::new()
            .publish("base", 1, "", &[])
            .publish("base", 2, r#""breaks":{"old":"1.0.0"}"#, &[])
            .publish("any", 1, r#""depends":{"base":"*"}"#, &[])
            .publish("exact", 1, r#""depends":{"base":"1.0.0"}"#, &[])
            .publish("exact", 2, r#""depends":{"base":"2.0.0"}"#, &[])
            .publish("old", 1, "", &[])
    };
    async fn missing(it: &mut Catalog, id: &str) -> Option<usize> {
        let plan = it.plan(&[id]).await.unwrap();
        let (api, store) = (it.api(), it.store.clone());
        let game = GameLauncher::default();
        let control = DownloadControl::default();
        install_missing(api, plan, store, game, control, Arc::new(|_| {}))
            .await
            .unwrap()
    }
    let mut it = catalog().with(&["any-1", "exact-1"]);
    let before = it.files();
    // It was broken before too, but would be left without a version that it takes.
    assert_eq!(missing(&mut it, "base-2").await, None);
    assert_eq!(it.files(), before);
    // The search counts everyone who needs it, whoever was told.
    let plan = it.repair(&["any-1.jar"]).await.plan.unwrap();
    assert_eq!(versions(&plan), ["base-2", "exact-2"]);
    assert_eq!(missing(&mut it, "base-1").await, Some(1));
    assert_eq!(it.names(), ["any-1.jar", "base-1.jar", "exact-1.jar"]);

    // A copy that is off neither stops the download nor leaves it off.
    let mut it = catalog().with(&["any-1"]);
    it.put("mine.jar.disabled", "base-1");
    assert_eq!(missing(&mut it, "base-2").await, Some(1));
    assert_eq!(it.names(), ["any-1.jar", "base-2.jar", "mine.jar.disabled"]);

    let mut it = catalog().with(&["any-1", "old-1"]);
    let before = it.files();
    assert_eq!(missing(&mut it, "base-2").await, None);
    assert_eq!(it.files(), before);
}

/// What is there but turned off is turned on: nothing is downloaded, and it can be undone.
#[tokio::test]
async fn a_repair_turns_on_what_is_already_there() {
    let on = |plan: &InstallPlan| -> Vec<String> {
        let files = plan.enables.iter().map(|copy| copy.file.clone());
        files.collect()
    };
    let catalog = || {
        Catalog::new()
            .publish("base", 1, "", &[])
            .publish("base", 2, "", &[])
            .publish("any", 1, r#""depends":{"base":"*"}"#, &[])
            .publish("exact", 1, r#""depends":{"base":"1.0.0"}"#, &[])
            .publish("exact", 2, r#""depends":{"base":"2.0.0"}"#, &[])
            .publish("lone", 1, r#""depends":{"nowhere":"*"}"#, &[])
    };
    async fn apply(it: &Catalog, plan: InstallPlan) -> usize {
        let game = GameLauncher::default();
        let done = install(plan, it.store.clone(), game, Arc::new(|_| {}));
        done.await.unwrap()
    }

    // The newest version, which is the one the catalog would give.
    let mut it = catalog().with(&["any-1"]);
    it.put("base-2.jar.disabled", "base-2");
    let before = it.files();
    let repair = it.repair(&["any-1.jar"]).await;
    assert_eq!(it.files(), before, "looking must not change the instance");
    assert!(repair.unsolved.is_empty() && repair.full.is_none());
    let plan = repair.plan.unwrap();
    assert_eq!(on(&plan), ["base-2.jar.disabled"]);
    assert_eq!(plan.download_count(), 0);
    assert_eq!(apply(&it, plan).await, 1);
    assert_eq!(it.names(), ["any-1.jar", "base-2.jar"]);
    it.undo();
    assert_eq!(it.files(), before);

    // It breaks one of those that need it, which has another version.
    let mut it = catalog().with(&["any-1", "exact-1"]);
    it.put("base-2.jar.disabled", "base-2");
    let before = it.files();
    let repair = it.repair(&["any-1.jar"]).await;
    assert!(repair.unsolved.is_empty() && repair.full.is_none());
    let plan = repair.plan.unwrap();
    assert_eq!(on(&plan), ["base-2.jar.disabled"]);
    assert_eq!(plan.download_count(), 1);
    assert_eq!(apply(&it, plan).await, 2);
    assert_eq!(it.names(), ["any-1.jar", "base-2.jar", "exact-2.jar"]);
    it.undo();
    assert_eq!(it.files(), before);

    // Of two copies, the newest that suits everyone.
    let mut it = catalog().with(&["any-1", "exact-1"]);
    it.put("base-1.jar.disabled", "base-1");
    it.put("base-2.jar.disabled", "base-2");
    let plan = it.repair(&["any-1.jar"]).await.plan.unwrap();
    assert_eq!(
        (on(&plan), plan.download_count()),
        (vec!["base-1.jar.disabled".into()], 0)
    );

    // It takes along another one that is off, and no catalog has to know them.
    let mut it = catalog().with(&["any-1", "lone-1"]);
    for (id, rest) in [("nowhere", r#""depends":{"deeper":"*"}"#), ("deeper", "")] {
        let file = it.mods().join(format!("{id}.jar.disabled"));
        std::fs::write(file, jar(id, "1.0.0", rest)).unwrap();
    }
    let plan = it.repair(&["lone-1.jar"]).await.plan.unwrap();
    assert_eq!(on(&plan), ["nowhere.jar.disabled", "deeper.jar.disabled"]);
    // Together with one to download.
    let repair = it.repair(&["any-1.jar", "lone-1.jar"]).await;
    assert!(repair.unsolved.is_empty());
    let plan = repair.plan.unwrap();
    assert_eq!((plan.enables.len(), plan.download_count()), (2, 1));
    assert_eq!(apply(&it, plan).await, 3);
    assert_eq!(
        it.names(),
        [
            "any-1.jar",
            "base-2.jar",
            "deeper.jar",
            "lone-1.jar",
            "nowhere.jar"
        ]
    );
}

/// The catalog names what is turned on as a dependency of what is updated: it is not also
/// downloaded. A version that has to be another one is, and then the copy stays off.
#[tokio::test]
async fn a_repair_does_not_turn_on_and_download_the_same_mod() {
    let needs = |version| [("base", Some(version))];
    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("any", 1, r#""depends":{"base":"*"}"#, &[])
        .publish("exact", 1, r#""depends":{"base":"1.0.0"}"#, &[])
        .publish(
            "exact",
            2,
            r#""depends":{"base":"2.0.0"}"#,
            &needs("base-2"),
        )
        .with(&["any-1", "exact-1"]);
    it.put("base-2.jar.disabled", "base-2");
    let before = it.files();
    let repair = it.repair(&["any-1.jar"]).await;
    assert!(repair.unsolved.is_empty() && repair.full.is_none());
    let plan = repair.plan.unwrap();
    assert_eq!((plan.enables.len(), plan.download_count()), (1, 1));
    let game = GameLauncher::default();
    let count = install(plan, it.store.clone(), game, Arc::new(|_| {})).await;
    assert_eq!(count.unwrap(), 2);
    assert_eq!(it.names(), ["any-1.jar", "base-2.jar", "exact-2.jar"]);
    it.undo();
    assert_eq!(it.files(), before);

    let mut it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("base", 2, "", &[])
        .publish("any", 1, r#""depends":{"base":"*"}"#, &[])
        .publish("tool", 1, "", &[])
        .publish("tool", 2, r#""depends":{"base":"2.0.0"}"#, &needs("base-2"))
        .publish("user", 1, r#""depends":{"tool":"2.0.0"}"#, &[])
        .with(&["any-1", "tool-1", "user-1"]);
    // The same name says nothing: what it is, is inside.
    it.put("base-2.jar.disabled", "base-1");
    let plan = it.repair(&["any-1.jar"]).await.plan.unwrap();
    assert_eq!((plan.enables.len(), plan.download_count()), (1, 0));
    let repair = it.repair(&["any-1.jar", "user-1.jar"]).await;
    assert!(repair.unsolved.is_empty());
    let plan = repair.plan.unwrap();
    assert_eq!((plan.enables.len(), plan.download_count()), (0, 2));
    let game = GameLauncher::default();
    let count = install(plan, it.store.clone(), game, Arc::new(|_| {})).await;
    assert_eq!(count.unwrap(), 2);
    assert_eq!(
        it.names(),
        [
            "any-1.jar",
            "base-2.jar",
            "base-2.jar.disabled",
            "tool-2.jar",
            "user-1.jar"
        ]
    );
}

/// With nothing to change there is no plan to accept.
#[tokio::test]
async fn a_repair_without_an_answer_offers_no_plan() {
    let mut it = Catalog::new()
        .publish("lone", 1, r#""depends":{"nowhere":"*"}"#, &[])
        .publish("other", 1, r#""depends":{"gone":"*"}"#, &[])
        .with(&["lone-1", "other-1"]);
    for files in [&["lone-1.jar"][..], &["lone-1.jar", "other-1.jar"]] {
        let repair = it.repair(files).await;
        assert!(repair.plan.is_none() && repair.full.is_none());
        assert_eq!(repair.unsolved.len(), files.len());
    }
}

/// Turning a library off takes with it what needs it, and can be undone.
#[tokio::test]
async fn disabling_takes_along_what_would_not_load_without_it() {
    let it = Catalog::new()
        .publish("base", 1, "", &[])
        .publish("lib", 1, r#""depends":{"base":"2.0.0"}"#, &[])
        .publish("addon", 1, r#""depends":{"lib":"*"}"#, &[])
        .publish("other", 1, r#""depends":{"gone":"*"}"#, &[])
        .with(&["base-1", "lib-1", "addon-1", "other-1"]);
    let list = it.list();
    let lib = ["lib-1.jar".to_owned()];
    assert_eq!(
        list.to_disable(&lib, false).unwrap(),
        ["lib-1.jar", "addon-1.jar"]
    );
    let mut all = list.to_disable(&[], true).unwrap();
    all.sort();
    assert_eq!(all, ["addon-1.jar", "lib-1.jar", "other-1.jar"]);
    let before = it.files();
    assert_eq!(list.disable_change(all).unwrap(), 3);
    assert_eq!(
        it.names(),
        [
            "addon-1.jar.disabled",
            "base-1.jar",
            "lib-1.jar.disabled",
            "other-1.jar.disabled"
        ]
    );
    assert!(list.to_disable(&[], true).unwrap().is_empty());
    it.undo();
    assert_eq!(it.files(), before);
}

/// Taking back a mod that was missing leaves it missing, by both roads that download it.
#[tokio::test]
async fn a_download_that_replaces_nothing_is_undone() {
    let missing = || {
        Catalog::new()
            .publish("base", 1, "", &[])
            .publish("any", 1, r#""depends":{"base":"*"}"#, &[])
            .with(&["any-1"])
    };
    let mut it = missing();
    let before = it.files();
    let plan = it.repair(&["any-1.jar"]).await.plan.unwrap();
    assert_eq!(it.installs(plan).await, 1);
    it.undo();
    assert_eq!(it.files(), before);

    // From the notice of a crash.
    let mut it = missing();
    let plan = it.plan(&["base-1"]).await.unwrap();
    let done = install_missing(
        it.api(),
        plan,
        it.store.clone(),
        GameLauncher::default(),
        DownloadControl::default(),
        Arc::new(|_| {}),
    );
    assert_eq!(done.await, Ok(Some(1)));
    it.undo();
    assert_eq!(it.files(), before);
}

/// Conflicts window: a missing mod that cannot be installed does not stop the others.
#[tokio::test]
async fn a_missing_mod_that_cannot_be_installed_does_not_stop_the_others() {
    let mut it = Catalog::new()
        .publish("good", 1, "", &[])
        .publish("dead", 1, "", &[])
        .publish("bad", 1, "", &[("dead", None)])
        .publish("lib", 1, "", &[])
        .publish("lib", 2, "", &[])
        .publish("a", 1, r#""depends":{"good":"*"}"#, &[])
        .publish("b", 1, r#""depends":{"bad":"*"}"#, &[])
        .publish("c", 1, r#""depends":{"lib":">=2.0.0"}"#, &[]);
    // What `bad` needs is only for another Minecraft.
    it.versions.get_mut("dead").unwrap()[0]["game_versions"] = json!(["1.20.1"]);
    let mut it = it.with(&["a-1", "b-1", "c-1", "lib-1"]);
    let before = it.files();

    let repair = it.repair(&["b-1.jar", "a-1.jar", "c-1.jar"]).await;
    assert_eq!(
        problems_text(&repair.unsolved),
        ["b necesita bad, que no está instalado"]
    );
    let plan = repair.plan.unwrap();
    assert_eq!(versions(&plan), ["good-1", "lib-2"]);
    assert_eq!(it.installs(plan).await, 2);
    it.undo();
    assert_eq!(it.files(), before);

    // Alone, the reason is told.
    let alone = plan_repair(
        it.api(),
        "test".into(),
        vec!["b-1.jar".into()],
        it.store.clone(),
        GameLauncher::default(),
        DownloadControl::default(),
        Arc::new(|_| {}),
    );
    let error = alone.await.err().unwrap();
    assert!(error.contains("dependencia requerida"), "{error}");
}
