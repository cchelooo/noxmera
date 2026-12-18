use super::*;
#[path = "live_transfer.rs"]
mod live_transfer;
use crate::{
    Instance, InstanceStore, LauncherPaths,
    accounts::{AccountStore, MinecraftProfile},
    game::GameLauncher,
    mod_catalog::DownloadControl,
};
use serde::Deserialize;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
};

#[derive(Deserialize)]
pub(crate) struct Fixture {
    pub(crate) endpoint: String,
    sessions: Vec<FixtureSession>,
}
#[derive(Deserialize)]
struct FixtureSession {
    identity: Identity,
    token: String,
}
pub(crate) struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn server() -> (Server, Fixture) {
    server_storage(false)
}
pub(crate) fn server_storage(r2: bool) -> (Server, Fixture) {
    let node = std::env::var_os("NOXMERA_GLOBAL_TEST_NODE")
        .expect("Set NOXMERA_GLOBAL_TEST_NODE to Node 24+ for the isolated Worker fixture");
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../services/global/tests/http-fixture.mjs");
    let mut command = Command::new(node);
    if r2 {
        command.env("NOXMERA_GLOBAL_FIXTURE_R2", "1");
    }
    command
        .arg(script)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut server = Server(command.spawn().unwrap());
    let mut line = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let fixture =
        serde_json::from_str(&line).expect("Worker fixture must announce its loopback endpoint");
    (server, fixture)
}
pub(crate) async fn store(
    fixture: &Fixture,
    index: usize,
) -> (tempfile::TempDir, InstanceStore, Client) {
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    ServiceSettings {
        endpoint: fixture.endpoint.clone(),
    }
    .save(&store)
    .unwrap();
    let actor = &fixture.sessions[index];
    let accounts = AccountStore::new(store.paths().clone());
    accounts
        .save(
            &MinecraftProfile {
                name: actor.identity.name.clone(),
                uuid: actor.identity.uuid.clone(),
                skin_url: String::new(),
                access_token: "fixture-only-no-Minecraft-token-used".into(),
                refresh_token: None,
            },
            &accounts.load().unwrap().revision,
        )
        .unwrap();
    Client::fixture(
        &fixture.endpoint,
        actor.identity.clone(),
        actor.token.clone(),
    )
    .await;
    let client = Client::connect(&store).await.unwrap();
    (temp, store, client)
}
fn jar(path: &Path, id: &str, version: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    write!(zip, "{{\"id\":\"{id}\",\"version\":\"{version}\"}}").unwrap();
    zip.finish().unwrap();
}
fn progress() -> operations::Progress {
    Arc::new(|_| {})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language R2 fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_private_r2_publishes_installs_updates_and_retires() {
    let (_server, fixture) = server_storage(true);
    let (_owner_root, owner, client) = store(&fixture, 0).await;
    let (_friend_root, friend, friend_client) = store(&fixture, 1).await;
    owner
        .create(&Instance::new("R2 fixture".into(), "1.21.1".into()))
        .unwrap();
    let source = owner.directory("R2 fixture").unwrap();
    jar(&source.join("mods/shared.jar"), "shared", "1");
    fs::create_dir_all(source.join("config")).unwrap();
    fs::write(source.join("config/shared.json"), b"default v1").unwrap();
    let first = publish_instance(&owner, "R2 fixture").await;
    let id = first.manifest.instance_id.clone();
    // Explorer duplicates the receipt too; publishing/deleting that copy must
    // allocate its own remote identity and leave the original publication alone.
    let copied = owner.paths().instances().join("R2 copy");
    local::copy_tree(&source, &copied, &DownloadControl::default()).unwrap();
    assert!(binding(&owner, "R2 copy").unwrap().is_none());
    let independent = publish_instance(&owner, "R2 copy").await;
    assert_ne!(independent.manifest.instance_id, id);
    unpublish(owner.clone(), "R2 copy".into()).await.unwrap();
    assert_eq!(client.details(&id).await.unwrap().manifest.revision, 1);
    assert!(binding(&owner, "R2 fixture").unwrap().is_some());
    let installed = install(
        friend.clone(),
        id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let local = friend.directory(&installed.name).unwrap();
    assert_eq!(
        fs::read(local.join("mods/shared.jar")).unwrap(),
        fs::read(source.join("mods/shared.jar")).unwrap()
    );
    assert_eq!(
        fs::read(local.join("config/shared.json")).unwrap(),
        b"default v1"
    );
    assert!(
        friend_client
            .chunk_location(&id, &first.manifest.mods[0].chunks[0])
            .await
            .unwrap()
            .authenticated
    );
    jar(&source.join("mods/shared.jar"), "shared", "2");
    fs::write(source.join("config/shared.json"), b"default v2").unwrap();
    publish_instance(&owner, "R2 fixture").await;
    assert!(update_instance(&friend, &installed.name).await.unwrap());
    assert_eq!(
        fs::read(local.join("config/shared.json")).unwrap(),
        b"default v2"
    );
    client.unpublish(&id).await.unwrap();
    assert!(client.details(&id).await.is_err());
    assert!(!update_instance(&friend, &installed.name).await.unwrap());
    assert!(binding(&friend, &installed.name).unwrap().is_none());
    assert!(refresh(&owner, "R2 fixture").await.unwrap().is_none());
    assert!(binding(&owner, "R2 fixture").unwrap().is_none());
    assert_eq!(
        fs::read(local.join("config/shared.json")).unwrap(),
        b"default v2"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_curseforge_catalog_works_without_a_local_api_key() {
    use crate::{
        content::ContentKind,
        mod_catalog::{CatalogApi, Compatibility, Provider, SortOrder},
    };
    let (_server, fixture) = server();
    let (_temp, store, _) = store(&fixture, 1).await;
    assert!(!store.paths().root().join("curseforge-api-key").exists());
    let api = CatalogApi::fixture_service(store.paths());
    let filter = Compatibility {
        minecraft: "1.20.1".into(),
        loader: "forge".into(),
        kind: ContentKind::Mod,
    };
    let page = api
        .search(
            Provider::CurseForge,
            &filter,
            "conquest",
            0,
            SortOrder::Relevance,
        )
        .await
        .unwrap();
    assert_eq!(page.projects.len(), 1);
    let mut instance = Instance::new("CF fixture".into(), "1.20.1".into());
    instance.loader = Some("forge".into());
    instance.loader_version = Some("47.4.0".into());
    store.create(&instance).unwrap();
    let plan = api
        .plan_roots(
            store.clone(),
            instance.name.clone(),
            filter,
            vec![crate::mod_catalog::ChosenMod {
                provider: Provider::CurseForge,
                project: "1665946".into(),
                version: "8883362".into(),
                title: "Conquest fixture".into(),
                icon: None,
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        plan.files[0].file.url,
        "https://mediafilez.forgecdn.net/files/8883/362/COW.jar"
    );
    jar(
        &store
            .directory(&instance.name)
            .unwrap()
            .join("mods/fingerprint.jar"),
        "fingerprint",
        "1",
    );
    assert!(
        api.installed_projects(
            Provider::CurseForge,
            crate::mods::ModStore::new(store.clone(), instance.name)
        )
        .await
        .unwrap()
        .is_empty()
    );
    assert!(!store.paths().root().join("curseforge-api-key").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_administrator_can_retire_another_publishers_pack_without_changing_local_copies() {
    let (_server, fixture) = server();
    let (_admin_root, admin, admin_client) = store(&fixture, 0).await;
    let (_friend_root, friend, friend_client) = store(&fixture, 1).await;
    assert!(admin_client.can_retire().await.unwrap());
    assert!(!friend_client.can_retire().await.unwrap());
    admin_client
        .set_publisher(&friend_client.identity.uuid, true)
        .await
        .unwrap();
    friend
        .create(&Instance::new("Friend pack".into(), "1.20.1".into()))
        .unwrap();
    let first = publish_instance(&friend, "Friend pack").await;
    let id = first.manifest.instance_id;
    let installed = install(
        admin.clone(),
        id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let receipt = fs::read(
        admin
            .directory(&installed.name)
            .unwrap()
            .join(".noxmera-global.json"),
    )
    .unwrap();
    assert!(admin_client.unpublish(&id).await.is_err());
    assert!(friend_client.admin_retire(&id, 1).await.is_err());
    friend.rename("Friend pack", "Friend renamed").unwrap();
    let updated = publish_instance(&friend, "Friend renamed").await;
    assert_eq!(updated.manifest.revision, 2);
    assert!(
        admin_client
            .admin_retire(&id, 1)
            .await
            .unwrap_err()
            .contains("refresh")
    );
    admin_client.admin_retire(&id, 2).await.unwrap();
    assert!(admin_client.catalog().await.unwrap().is_empty());
    assert!(friend_client.details(&id).await.is_err());
    assert!(friend.load("Friend renamed").is_ok());
    assert_eq!(
        fs::read(
            admin
                .directory(&installed.name)
                .unwrap()
                .join(".noxmera-global.json")
        )
        .unwrap(),
        receipt
    );
    assert!(refresh(&admin, &installed.name).await.unwrap().is_none());
    assert!(refresh(&friend, "Friend renamed").await.unwrap().is_none());
    assert!(binding(&admin, &installed.name).unwrap().is_none());
    assert!(binding(&friend, "Friend renamed").unwrap().is_none());
    assert!(friend.load("Friend renamed").is_ok());
    assert!(admin.load(&installed.name).is_ok());
}
async fn publish_instance(store: &InstanceStore, name: &str) -> Details {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let events = seen.clone();
    let result = publish(
        store.clone(),
        name.into(),
        GameLauncher::default(),
        DownloadControl::default(),
        Arc::new(move |update| {
            if let Some(bytes) = update.bytes {
                events.lock().unwrap().push(bytes);
            }
        }),
    )
    .await
    .unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|(done, total)| *done <= *total));
    assert!(
        seen.windows(2)
            .all(|pair| pair[0].1 == pair[1].1 && pair[0].0 <= pair[1].0)
    );
    if let Some((done, total)) = seen.last() {
        assert_eq!(done, total);
    }
    result
}
async fn update_instance(store: &InstanceStore, name: &str) -> Result<bool, String> {
    update(
        store.clone(),
        name.into(),
        GameLauncher::default(),
        DownloadControl::default(),
        progress(),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_large_zip64_modpack_with_extra_mods_publishes_installs_and_updates() {
    let (_server, fixture) = server();
    let (_owner_root, owner, _owner_client) = store(&fixture, 0).await;
    let (_friend_root, friend, _friend_client) = store(&fixture, 1).await;
    owner
        .create(&Instance::new("Large pack".into(), "1.21.1".into()))
        .unwrap();
    let source = owner.directory("Large pack").unwrap();
    let mods = source.join("mods");
    fs::create_dir_all(&mods).unwrap();
    let large = mods.join("asset-heavy.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&large).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"{\"id\":\"assetheavy\",\"version\":\"1\",\"description\":\"first\nsecond\"}")
        .unwrap();
    for index in 0..65_535 {
        zip.start_file(format!("assets/example/a_long_asset_directory_for_a_large_modpack_regression/another_directory/{index}.json"), zip::write::SimpleFileOptions::default()).unwrap();
    }
    zip.finish().unwrap();
    jar(&mods.join("extra.jar"), "extra", "1");
    for (name, bytes) in [
        ("config/shared.json", "shared v1"),
        ("config/personalizable.json", "default"),
        ("config/remove.json", "remove later"),
        ("kubejs/server_scripts/main.js", "// script v1"),
        ("defaultconfigs/game.toml", "setting = true"),
        ("scripts/recipes.zs", "// recipes"),
        ("datapacks/example/data/pack.json", "{}"),
        ("config/empty.txt", ""),
        ("config/accounts.json", "must stay private"),
        ("saves/world/level.dat", "private world"),
    ] {
        let path = source.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let first = publish_instance(&owner, "Large pack").await;
    assert_eq!(first.manifest.content.pack_files.len(), 8);
    let large_file = first
        .manifest
        .mods
        .iter()
        .find(|file| file.name == "asset-heavy.jar")
        .unwrap();
    assert!(
        large_file.chunks.len() > 1,
        "Exercise actual chunk boundaries"
    );
    let installed = install(
        friend.clone(),
        first.manifest.instance_id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let local = friend.directory(&installed.name).unwrap();
    assert_eq!(
        fs::read(local.join("kubejs/server_scripts/main.js")).unwrap(),
        b"// script v1"
    );
    assert_eq!(fs::read(local.join("config/empty.txt")).unwrap(), b"");
    assert!(!local.join("config/accounts.json").exists());
    assert!(!local.join("saves/world/level.dat").exists());
    fs::write(
        local.join("config/personalizable.json"),
        b"personal preference",
    )
    .unwrap();
    fs::write(local.join("config/friend-only.json"), b"friend only").unwrap();
    assert_eq!(
        fs::read(local.join("mods/asset-heavy.jar")).unwrap(),
        fs::read(&large).unwrap()
    );
    assert_eq!(
        binding(&friend, &installed.name)
            .unwrap()
            .unwrap()
            .mods
            .len(),
        2
    );
    let stats: serde_json::Value = reqwest::get(format!("{}test/stats", fixture.endpoint))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    jar(&mods.join("extra.jar"), "extra", "2");
    let second = publish_instance(&owner, "Large pack").await;
    assert_eq!(second.manifest.revision, 2);
    let after: serde_json::Value = reqwest::get(format!("{}test/stats", fixture.endpoint))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        after["uploads"].as_u64().unwrap(),
        stats["uploads"].as_u64().unwrap() + 1,
        "Unchanged large JAR is reused"
    );
    assert!(update_instance(&friend, &installed.name).await.unwrap());
    assert_eq!(
        fs::read(local.join("mods/extra.jar")).unwrap(),
        fs::read(mods.join("extra.jar")).unwrap()
    );
    assert_eq!(
        binding(&friend, &installed.name).unwrap().unwrap().revision,
        2
    );
    assert_eq!(
        fs::read(local.join("config/personalizable.json")).unwrap(),
        b"personal preference"
    );
    assert_eq!(
        fs::read(local.join("config/friend-only.json")).unwrap(),
        b"friend only"
    );
    fs::write(source.join("config/shared.json"), b"shared v3").unwrap();
    fs::remove_file(source.join("config/remove.json")).unwrap();
    let third = publish_instance(&owner, "Large pack").await;
    assert_eq!(third.manifest.revision, 3);
    fs::write(
        local.join("config/shared.json"),
        b"local conflicting change",
    )
    .unwrap();
    assert!(
        update_instance(&friend, &installed.name)
            .await
            .unwrap_err()
            .contains("Local modpack file changed")
    );
    assert_eq!(
        binding(&friend, &installed.name).unwrap().unwrap().revision,
        2
    );
    assert!(local.join("config/remove.json").exists());
    assert_eq!(
        fs::read(local.join("config/shared.json")).unwrap(),
        b"local conflicting change"
    );
    fs::write(local.join("config/shared.json"), b"shared v1").unwrap();
    let cancel = DownloadControl::default();
    cancel.abort();
    assert!(
        update(
            friend.clone(),
            installed.name.clone(),
            GameLauncher::default(),
            cancel,
            progress()
        )
        .await
        .is_err()
    );
    assert_eq!(
        binding(&friend, &installed.name).unwrap().unwrap().revision,
        2
    );
    assert!(update_instance(&friend, &installed.name).await.unwrap());
    assert_eq!(
        fs::read(local.join("config/shared.json")).unwrap(),
        b"shared v3"
    );
    assert!(!local.join("config/remove.json").exists());
    assert_eq!(
        fs::read(local.join("config/personalizable.json")).unwrap(),
        b"personal preference"
    );
    assert_eq!(
        fs::read(local.join("config/friend-only.json")).unwrap(),
        b"friend only"
    );
    fs::write(source.join("config/Üser.json"), b"new remote file").unwrap();
    fs::write(
        local.join("config/üser.json"),
        b"local file with Unicode casing",
    )
    .unwrap();
    assert_eq!(
        publish_instance(&owner, "Large pack")
            .await
            .manifest
            .revision,
        4
    );
    assert!(
        update_instance(&friend, &installed.name)
            .await
            .unwrap_err()
            .contains("conflicts with Global")
    );
    assert_eq!(
        fs::read(local.join("config/üser.json")).unwrap(),
        b"local file with Unicode casing"
    );
    assert_eq!(
        binding(&friend, &installed.name).unwrap().unwrap().revision,
        3
    );
    #[cfg(windows)]
    {
        fs::remove_file(local.join("config/üser.json")).unwrap();
        assert!(update_instance(&friend, &installed.name).await.unwrap());
        // Global's manifest scan accepts lowercase suffixes; an unmanaged uppercase
        // JAR must still never be truncated through a Windows path alias.
        jar(&local.join("mods/UPPER.JAR"), "personal_upper", "1");
        let personal = fs::read(local.join("mods/UPPER.JAR")).unwrap();
        jar(&mods.join("upper.jar"), "remote_upper", "1");
        assert_eq!(
            publish_instance(&owner, "Large pack")
                .await
                .manifest
                .revision,
            5
        );
        assert!(update_instance(&friend, &installed.name).await.is_err());
        assert_eq!(fs::read(local.join("mods/UPPER.JAR")).unwrap(), personal);
        assert_eq!(
            binding(&friend, &installed.name).unwrap().unwrap().revision,
            4
        );
    }
}

// Runs production Rust client/operations against the actual Worker module and
// SQL schema over loopback. Only Minecraft/GitHub upstreams are mocked in Node.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires isolated Node Worker fixture"]
async fn worker_selected_changes_share_servers_pack_order_and_preserve_personal_content() {
    use crate::servers::{Change, ServerStore};
    use sha2::Digest;
    use std::collections::BTreeSet;
    let (_server, fixture) = server();
    let (_owner_root, owner, _) = store(&fixture, 0).await;
    let (_friend_root, friend, _) = store(&fixture, 1).await;
    owner
        .create(&Instance::new("Friends".into(), "1.21.1".into()))
        .unwrap();
    let root = owner.directory("Friends").unwrap();
    jar(&root.join("mods/shared.jar"), "shared", "1");
    jar(&root.join("mods/client.jar"), "client", "1");
    jar(&root.join("resourcepacks/a.zip"), "pack_a", "1");
    jar(&root.join("resourcepacks/b.zip"), "pack_b", "1");
    fs::write(root.join("options.txt"),b"resourcePacks:[\"vanilla\",\"file/b.zip\",\"file/a.zip\"]\nkey_key.forward:key.keyboard.x\n").unwrap();
    let servers = ServerStore::new(owner.clone(), "Friends".into());
    let doc = servers
        .apply(
            &servers.load().unwrap(),
            Change::Add {
                name: "Our server".into(),
                address: "play.example.test:25565".into(),
            },
        )
        .unwrap();
    servers
        .apply(
            &doc,
            Change::Add {
                name: "Private".into(),
                address: "private.test".into(),
            },
        )
        .unwrap();
    let excluded = BTreeSet::from(["mods/client.jar".into(), "servers/private.test".into()]);
    let first = publish_selected(
        owner.clone(),
        "Friends".into(),
        GameLauncher::default(),
        DownloadControl::default(),
        progress(),
        Some(snapshot(&owner, "Friends", &DownloadControl::default()).unwrap()),
        Some(PublishReview {
            baseline: None,
            excluded: excluded.clone(),
            default_server: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(first.manifest.mods.len(), 1);
    assert_eq!(first.manifest.content.servers.len(), 1);
    assert_eq!(first.manifest.content.resource_packs.len(), 2);
    assert_eq!(
        read_publish_exclusions(&owner, "Friends").unwrap(),
        excluded
    );
    let mut personal = crate::minecraft_settings::SharedSettings::default();
    personal.values.insert("renderDistance".into(), "22".into());
    crate::minecraft_settings::SettingsStore::new(friend.paths().clone())
        .save(&personal)
        .unwrap();
    let installed = install(
        friend.clone(),
        first.manifest.instance_id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let local = friend.directory(&installed.name).unwrap();
    assert!(local.join("resourcepacks/a.zip").exists());
    assert!(!local.join("mods/client.jar").exists());
    let options = fs::read_to_string(local.join("options.txt")).unwrap();
    assert!(options.contains("renderDistance:22"));
    assert!(options.contains("resourcePacks:[\"vanilla\",\"file/b.zip\",\"file/a.zip\"]"));
    // The author's own key (forward on X) is not shared; Sync writes vanilla
    // defaults, where X is saveToolbarActivator.
    assert!(
        !options.contains("key_key.forward:key.keyboard.x"),
        "{options}"
    );
    // Sync runs before the pack order is merged: options.txt is new, so it gets
    // the current schema instead of a version-less file Minecraft would migrate
    // from 0 on first launch (resetting personal values).
    assert!(options.contains("version:3955\n"), "{options}");
    assert!(!local.join(".noxmera-minecraft-settings.json").exists());
    let personal_servers = ServerStore::new(friend.clone(), installed.name.clone());
    assert_eq!(personal_servers.load().unwrap().entries().len(), 1);
    personal_servers
        .apply(
            &personal_servers.load().unwrap(),
            Change::Add {
                name: "Personal".into(),
                address: "personal.test".into(),
            },
        )
        .unwrap();
    jar(
        &local.join("resourcepacks/personal.zip"),
        "personal_pack",
        "1",
    );
    fs::write(local.join("options.txt"),b"key_key.forward:key.keyboard.r\nresourcePacks:[\"vanilla\",\"file/personal.zip\",\"file/b.zip\",\"file/a.zip\"]\n").unwrap();
    jar(&root.join("mods/shared.jar"), "shared", "2");
    fs::remove_file(root.join("resourcepacks/a.zip")).unwrap();
    jar(&root.join("resourcepacks/b.zip"), "pack_b", "2");
    fs::write(
        root.join("options.txt"),
        b"resourcePacks:[\"vanilla\",\"file/b.zip\"]\n",
    )
    .unwrap();
    let doc = servers.load().unwrap();
    let index = doc
        .entries()
        .iter()
        .find(|s| s.address.starts_with("play."))
        .unwrap()
        .index;
    servers
        .apply(
            &doc,
            Change::Edit {
                index,
                name: "Our renamed server".into(),
                address: "play.example.test:25565".into(),
            },
        )
        .unwrap();
    let mut selected = excluded.clone();
    selected.extend(["mods/shared.jar".into(), "resourcepacks/a.zip".into()]);
    let second = publish_selected(
        owner.clone(),
        "Friends".into(),
        GameLauncher::default(),
        DownloadControl::default(),
        progress(),
        Some(snapshot(&owner, "Friends", &DownloadControl::default()).unwrap()),
        Some(PublishReview {
            baseline: Some(first.manifest.clone()),
            excluded: selected,
            default_server: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        second.manifest.mods, first.manifest.mods,
        "An unchecked modification keeps the published bytes"
    );
    assert_eq!(
        second.manifest.content.resource_packs.len(),
        2,
        "An unchecked removal keeps the published file"
    );
    assert!(update_instance(&friend, &installed.name).await.unwrap());
    assert_eq!(
        hex::encode(sha2::Sha256::digest(
            fs::read(local.join("mods/shared.jar")).unwrap()
        )),
        first.manifest.mods[0].sha256
    );
    let options = fs::read_to_string(local.join("options.txt")).unwrap();
    assert!(options.contains("key_key.forward:key.keyboard.r"));
    assert!(options.contains("resourcePacks:[\"vanilla\",\"file/personal.zip\",\"file/b.zip\"]"));
    assert_eq!(
        personal_servers
            .load()
            .unwrap()
            .entries()
            .iter()
            .find(|s| s.address.starts_with("play."))
            .unwrap()
            .name,
        "Our renamed server"
    );
    assert!(local.join("resourcepacks/personal.zip").exists());
    let doc = servers.load().unwrap();
    let index = doc
        .entries()
        .iter()
        .find(|s| s.address.starts_with("play."))
        .unwrap()
        .index;
    servers.apply(&doc, Change::Remove(index)).unwrap();
    let third = publish_selected(
        owner.clone(),
        "Friends".into(),
        GameLauncher::default(),
        DownloadControl::default(),
        progress(),
        None,
        Some(PublishReview {
            baseline: Some(second.manifest.clone()),
            excluded,
            default_server: None,
        }),
    )
    .await
    .unwrap();
    let original = fs::read(local.join("resourcepacks/b.zip")).unwrap();
    jar(
        &local.join("resourcepacks/b.zip"),
        "pack_b",
        "personal_edit",
    );
    // A remote resource-pack removal must conflict with this local edit.
    fs::remove_file(root.join("resourcepacks/b.zip")).unwrap();
    fs::write(root.join("options.txt"), b"resourcePacks:[\"vanilla\"]\n").unwrap();
    let fourth = publish_instance(&owner, "Friends").await;
    assert!(
        update_instance(&friend, &installed.name)
            .await
            .unwrap_err()
            .contains("Local resource pack changed")
    );
    assert_eq!(
        binding(&friend, &installed.name).unwrap().unwrap().revision,
        2
    );
    assert!(
        local.join("resourcepacks/a.zip").exists(),
        "No partially committed removal"
    );
    assert_eq!(
        personal_servers.load().unwrap().entries().len(),
        2,
        "No partially committed server removal"
    );
    fs::write(local.join("resourcepacks/b.zip"), original).unwrap();
    assert!(update_instance(&friend, &installed.name).await.unwrap());
    assert!(!local.join("resourcepacks/a.zip").exists());
    assert!(!local.join("resourcepacks/b.zip").exists());
    assert!(local.join("resourcepacks/personal.zip").exists());
    assert_eq!(personal_servers.load().unwrap().entries().len(), 1);
    assert_eq!(
        personal_servers.load().unwrap().entries()[0].address,
        "personal.test"
    );
    assert!(
        fs::read_to_string(local.join("options.txt"))
            .unwrap()
            .contains("resourcePacks:[\"vanilla\",\"file/personal.zip\"]")
    );
    let stale = publish_selected(
        owner.clone(),
        "Friends".into(),
        GameLauncher::default(),
        DownloadControl::default(),
        progress(),
        None,
        Some(PublishReview {
            baseline: Some(third.manifest),
            excluded: Default::default(),
            default_server: None,
        }),
    )
    .await
    .unwrap_err();
    assert!(stale.contains("refresh the change list"));
    assert_eq!(fourth.manifest.revision, 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_editor_publication_leaves_owner_receipt_outdated_until_owner_updates() {
    let (_server, fixture) = server();
    let (_owner_root, owner, owner_client) = store(&fixture, 0).await;
    let (_editor_root, editor, editor_client) = store(&fixture, 1).await;
    owner
        .create(&Instance::new("Summer".into(), "1.21.1".into()))
        .unwrap();
    let source = owner.directory("Summer").unwrap();
    jar(&source.join("mods/base.jar"), "base", "1");
    fs::write(source.join("options.txt"), b"owner controls").unwrap();
    let first = publish_instance(&owner, "Summer").await;
    let id = first.manifest.instance_id.clone();
    owner_client
        .set_role(
            &id,
            &editor_client.identity,
            Role::Editor,
            first.access.revision,
        )
        .await
        .unwrap();
    let installed = install(
        editor.clone(),
        id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    jar(
        &editor
            .directory(&installed.name)
            .unwrap()
            .join("mods/added.jar"),
        "added",
        "1",
    );
    let published = publish_instance(&editor, &installed.name).await;
    assert_eq!(published.manifest.revision, 2);
    assert_eq!(published.access.owner, owner_client.identity);
    assert_eq!(
        binding(&editor, &installed.name).unwrap().unwrap().revision,
        2
    );
    // Restart/reload the owner's local store: publishing by an editor must not
    // advance another computer's receipt or replace its controls.
    let restarted = InstanceStore::new(owner.paths().clone());
    let bound = binding(&restarted, "Summer").unwrap().unwrap();
    let rows = owner_client.catalog().await.unwrap();
    let row = rows.iter().find(|row| row.instance_id == id).unwrap();
    assert_eq!(bound.revision, 1);
    assert_eq!(bound.owner, row.owner);
    assert!(row.revision > bound.revision);
    assert!(!source.join("mods/added.jar").exists());
    assert!(update_instance(&restarted, "Summer").await.unwrap());
    assert!(source.join("mods/added.jar").is_file());
    assert_eq!(binding(&restarted, "Summer").unwrap().unwrap().revision, 2);
    assert_eq!(
        fs::read(source.join("options.txt")).unwrap(),
        b"owner controls"
    );
    assert!(!update_instance(&restarted, "Summer").await.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_publish_install_update_integrity_conflicts_and_per_instance_block() {
    let (_server, fixture) = server();
    let (_owner_root, owner, owner_client) = store(&fixture, 0).await;
    let (_friend_root, friend, friend_client) = store(&fixture, 1).await;
    let mut personal = crate::minecraft_settings::SharedSettings::default();
    personal.values.insert("renderDistance".into(), "22".into());
    personal
        .values
        .insert("key_key.forward".into(), "key.keyboard.r".into());
    crate::minecraft_settings::SettingsStore::new(friend.paths().clone())
        .save(&personal)
        .unwrap();
    owner
        .create(&Instance::new("Summer".into(), "1.21.1".into()))
        .unwrap();
    let source = owner.directory("Summer").unwrap();
    jar(&source.join("mods/old.jar"), "shared", "1");
    jar(&source.join("mods/base.jar"), "base", "1");
    fs::write(source.join("options.txt"), b"author controls").unwrap();
    let first = publish_instance(&owner, "Summer").await;
    assert_eq!(first.manifest.revision, 1);
    assert!(
        !serde_json::to_string(&first)
            .unwrap()
            .contains("author controls")
    );
    let id = first.manifest.instance_id.clone();
    let installed = install(
        friend.clone(),
        id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let name = installed.name;
    let local = friend.directory(&name).unwrap();
    let options = fs::read_to_string(local.join("options.txt")).unwrap();
    assert!(options.contains("renderDistance:22\n"));
    assert!(options.contains("key_key.forward:key.keyboard.r\n"));
    assert!(!options.contains("author controls"));
    fs::write(local.join("options.txt"), b"friend controls").unwrap();
    fs::create_dir_all(local.join("config")).unwrap();
    fs::create_dir_all(local.join("saves/world")).unwrap();
    fs::write(local.join("config/client.json"), b"friend config").unwrap();
    fs::write(local.join("saves/world/level.dat"), b"friend world").unwrap();
    fs::write(local.join("mods/readme.txt"), b"local notes").unwrap();
    jar(&local.join("mods/cosmetic.jar"), "cosmetic", "1");
    fs::remove_file(source.join("mods/old.jar")).unwrap();
    jar(&source.join("mods/new.jar"), "shared", "2");
    assert_eq!(
        publish_instance(&owner, "Summer").await.manifest.revision,
        2
    );
    let stats: serde_json::Value = reqwest::get(format!("{}test/stats", fixture.endpoint))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        stats["uploads"], 2,
        "The unchanged base mod must not be uploaded again"
    );
    assert!(update_instance(&friend, &name).await.unwrap());
    assert!(!local.join("mods/old.jar").exists());
    assert!(local.join("mods/new.jar").exists());
    assert!(local.join("mods/cosmetic.jar").exists());
    assert_eq!(
        owner_client
            .members(&id)
            .await
            .unwrap()
            .iter()
            .find(|member| member.uuid == friend_client.identity.uuid)
            .unwrap()
            .installed_revision,
        2
    );
    let version2 = fs::read(local.join("mods/new.jar")).unwrap();
    // An up-to-date launch does not hash/read the complete mod collection.
    fs::write(local.join("mods/new.jar"), b"temporary unavailable file").unwrap();
    assert!(!update_instance(&friend, &name).await.unwrap());
    fs::write(local.join("mods/new.jar"), &version2).unwrap();
    jar(&source.join("mods/new.jar"), "shared", "3");
    let third = publish_instance(&owner, "Summer").await;
    jar(&local.join("mods/new.jar"), "shared", "local-edit");
    assert!(
        update_instance(&friend, &name)
            .await
            .unwrap_err()
            .contains("Local mod changed")
    );
    fs::write(local.join("mods/new.jar"), &version2).unwrap();
    let cancel = DownloadControl::default();
    cancel.abort();
    assert!(
        update(
            friend.clone(),
            name.clone(),
            GameLauncher::default(),
            cancel,
            progress()
        )
        .await
        .is_err()
    );
    let hash = &third
        .manifest
        .mods
        .iter()
        .find(|file| file.name == "new.jar")
        .unwrap()
        .chunks[0]
        .sha256;
    reqwest::get(format!("{}test/corrupt?hash={hash}", fixture.endpoint))
        .await
        .unwrap();
    assert!(
        update_instance(&friend, &name)
            .await
            .unwrap_err()
            .contains("integrity")
    );
    assert_eq!(fs::read(local.join("mods/new.jar")).unwrap(), version2);
    assert_eq!(binding(&friend, &name).unwrap().unwrap().revision, 2);
    // The same author has a second pack. Blocking the first must not affect it.
    owner
        .create(&Instance::new("Winter".into(), "1.21.1".into()))
        .unwrap();
    let winter = publish_instance(&owner, "Winter").await;
    let second = install(
        friend.clone(),
        winter.manifest.instance_id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    owner_client
        .set_role(
            &id,
            &friend_client.identity,
            Role::Blocked,
            third.access.revision,
        )
        .await
        .unwrap();
    assert!(
        update_instance(&friend, &name)
            .await
            .unwrap_err()
            .contains("blocked for this Global instance")
    );
    assert!(!update_instance(&friend, &second.name).await.unwrap());
    assert_eq!(
        fs::read(local.join("options.txt")).unwrap(),
        b"friend controls"
    );
    assert_eq!(
        fs::read(local.join("config/client.json")).unwrap(),
        b"friend config"
    );
    assert_eq!(
        fs::read(local.join("saves/world/level.dat")).unwrap(),
        b"friend world"
    );
    assert_eq!(
        fs::read(local.join("mods/readme.txt")).unwrap(),
        b"local notes"
    );
    unpublish(owner.clone(), "Summer".into()).await.unwrap();
    assert!(binding(&owner, "Summer").unwrap().is_none());
    assert!(binding(&friend, &name).unwrap().is_some());
    friend_client.unfollow(&id).await.unwrap();
    stop_following(&friend, &name).unwrap();
    assert!(binding(&friend, &name).unwrap().is_none());
    assert_eq!(fs::read(local.join("mods/new.jar")).unwrap(), version2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_personal_sync_artwork_and_approved_publishers() {
    let (_server, fixture) = server();
    // Generate genuine standalone assets, as the deployed old service did.
    reqwest::get(format!("{}test/transfer?enabled=0", fixture.endpoint))
        .await
        .unwrap();
    let (_owner_root, owner, owner_client) = store(&fixture, 0).await;
    owner
        .create(&Instance::new("Personal Sync".into(), "1.20.1".into()))
        .unwrap();
    let source = owner.directory("Personal Sync").unwrap();
    jar(&source.join("mods/sodium.jar"), "sodium", "0.5.13+mc1.20.1");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(128, 128, image::Rgba([30, 90, 150, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let icon = crate::icons::IconStore::new(owner.clone())
        .import_png("Pack", png.get_ref())
        .unwrap();
    owner.set_icon("Personal Sync", Some(&icon.id)).unwrap();
    let details = publish_instance(&owner, "Personal Sync").await;
    let id = details.manifest.instance_id.clone();
    for enabled in [true, false] {
        let (_temp, friend, client) = store(&fixture, 1).await;
        let mut minecraft = crate::minecraft_settings::SharedSettings {
            enabled,
            ..Default::default()
        };
        minecraft
            .values
            .insert("renderDistance".into(), "19".into());
        minecraft
            .values
            .insert("key_key.forward".into(), "key.keyboard.x".into());
        crate::minecraft_settings::SettingsStore::new(friend.paths().clone())
            .save(&minecraft)
            .unwrap();
        let mut sodium = crate::sodium_settings::Profile {
            enabled,
            ..Default::default()
        };
        sodium
            .values
            .insert("performance.chunk_builder_threads".into(), "3".into());
        crate::sodium_settings::SettingsStore::new(friend.paths().clone())
            .save(&sodium)
            .unwrap();
        let installed = install(
            friend.clone(),
            id.clone(),
            DownloadControl::default(),
            progress(),
        )
        .await
        .unwrap();
        assert_eq!(installed.icon.as_deref(), Some(icon.id.as_str()));
        let path = friend.directory(&installed.name).unwrap();
        if enabled {
            let options = fs::read_to_string(path.join("options.txt")).unwrap();
            assert!(options.contains("renderDistance:19\n"));
            assert!(options.contains("key_key.forward:key.keyboard.x\n"));
            let sodium: serde_json::Value =
                serde_json::from_slice(&fs::read(path.join("config/sodium-options.json")).unwrap())
                    .unwrap();
            assert_eq!(sodium["performance"]["chunk_builder_threads"], 3);
            fs::write(
                path.join("options.txt"),
                "renderDistance:2\nprivateOption:keep\n",
            )
            .unwrap();
            reapply_personal_sync(&friend, &installed.name, &GameLauncher::default()).unwrap();
            let repaired = fs::read_to_string(path.join("options.txt")).unwrap();
            assert!(repaired.contains("renderDistance:19\n"));
            assert!(repaired.contains("privateOption:keep\n"));
        } else {
            assert!(!path.join("options.txt").exists());
            assert!(!path.join("config/sodium-options.json").exists());
            assert!(
                reapply_personal_sync(&friend, &installed.name, &GameLauncher::default())
                    .unwrap_err()
                    .contains("enable inheritance")
            );
        }
        assert!(!client.capabilities().await.unwrap().can_publish);
        owner_client
            .set_publisher(&client.identity.uuid, true)
            .await
            .unwrap();
        assert!(client.capabilities().await.unwrap().can_publish);
        friend
            .create(&Instance::new("Friend pack".into(), "1.20.1".into()))
            .unwrap();
        assert_eq!(
            publish_instance(&friend, "Friend pack").await.access.owner,
            client.identity
        );
        owner_client
            .set_publisher(&client.identity.uuid, false)
            .await
            .unwrap();
        assert!(!client.capabilities().await.unwrap().can_publish);
    }
    // An icon-only edit is publishable and keeps v1 manifests readable.
    owner
        .set_icon("Personal Sync", Some("builtin:fabric"))
        .unwrap();
    assert_eq!(
        publish_instance(&owner, "Personal Sync")
            .await
            .manifest
            .revision,
        2
    );
    assert_eq!(
        owner_client
            .artwork(&id)
            .await
            .unwrap()
            .unwrap()
            .reference
            .as_deref(),
        Some("builtin:fabric")
    );
    // Simulate the deployed 0.1.8 service: new optional routes do not exist.
    reqwest::get(format!("{}test/legacy?enabled=1", fixture.endpoint))
        .await
        .unwrap();
    let caps = owner_client.capabilities().await.unwrap();
    assert!(caps.legacy && caps.can_publish);
    assert!(!caps.is_admin);
    jar(&source.join("mods/extra.jar"), "extra", "1");
    assert_eq!(
        publish_instance(&owner, "Personal Sync")
            .await
            .manifest
            .revision,
        3
    );
    let (_legacy_root, legacy_friend, _) = store(&fixture, 1).await;
    let installed = install(
        legacy_friend.clone(),
        id,
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    assert!(
        legacy_friend
            .directory(&installed.name)
            .unwrap()
            .join("mods/extra.jar")
            .is_file()
    );
}

#[test]
fn catalog_artwork_lists_identity_only_and_requires_a_complete_custom_icon() {
    let hash = "a".repeat(64);
    let custom = |sha256: Option<String>, size: Option<u64>| CatalogArtwork {
        reference: Some(format!("custom:{hash}")),
        sha256,
        size,
    };
    assert!(custom(Some(hash.clone()), Some(1024)).validate().is_ok());
    assert!(custom(None, Some(1024)).validate().is_err());
    assert!(custom(Some(hash.clone()), None).validate().is_err());
    assert!(custom(Some("b".repeat(64)), Some(1024)).validate().is_err());
    assert!(
        custom(Some(hash.clone()), Some(256 * 1024 + 1))
            .validate()
            .is_err()
    );
    let builtin = CatalogArtwork {
        reference: Some("builtin:fabric".into()),
        sha256: None,
        size: None,
    };
    assert!(builtin.validate().is_ok());
    assert!(
        CatalogArtwork {
            sha256: Some(hash),
            ..builtin
        }
        .validate()
        .is_err()
    );
    let entry: Summary = serde_json::from_value(serde_json::json!({
        "instance_id": "c".repeat(32), "revision": 1, "name": "Pack", "minecraft": "1.21.1",
        "loader": null, "loader_version": null,
        "owner": {"uuid": "d".repeat(32), "name": "Owner"}, "mod_count": 0, "artwork": null
    }))
    .unwrap();
    assert!(entry.artwork.is_none());
}

/// Iris-style `.properties` rewritten with the date on every start: neither the
/// author sees it as a change nor does it block a friend's update. Indexes are
/// deleted to cover copies from before the comparison existed (the published
/// bytes are downloaded once to compare).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language Worker fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_redated_properties_are_not_changes_and_do_not_block_updates() {
    let (_server, fixture) = server();
    let (_owner_root, owner, client) = store(&fixture, 0).await;
    let (_friend_root, friend, _friend_client) = store(&fixture, 1).await;
    owner
        .create(&Instance::new("Dated".into(), "1.21.1".into()))
        .unwrap();
    let source = owner.directory("Dated").unwrap();
    jar(&source.join("mods/shared.jar"), "shared", "1");
    let iris = |date: &str, pack: &str| format!("#Iris\n#{date}\nshaderPack={pack}\n");
    fs::create_dir_all(source.join("config")).unwrap();
    fs::write(
        source.join("config/iris.properties"),
        iris("Fri Nov 13 18:30:02 CLST 2026", "a"),
    )
    .unwrap();
    let first = publish_instance(&owner, "Dated").await;
    let id = first.manifest.instance_id.clone();
    let installed = install(
        friend.clone(),
        id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let local = friend.directory(&installed.name).unwrap();

    // Both games start and re-date the file; nobody's index knows the
    // published bytes any more.
    std::thread::sleep(std::time::Duration::from_millis(20));
    for root in [&source, &local] {
        fs::write(
            root.join("config/iris.properties"),
            iris("Sat Nov 21 01:03:19 CLST 2026", "a"),
        )
        .unwrap();
        fs::remove_file(root.join(".noxmera-global-index.json")).unwrap();
    }
    let played = snapshot(&owner, "Dated", &DownloadControl::default()).unwrap();
    let settled = settle_noise(&client, &owner, "Dated", played)
        .await
        .unwrap();
    let changes: Vec<_> = publish_changes(&settled.manifest, Some(&first.manifest))
        .into_iter()
        .map(|c| c.key)
        .collect();
    assert!(
        changes.is_empty(),
        "the author sees no change after playing: {changes:?}"
    );

    // A real change by the author still reaches the friend.
    fs::write(
        source.join("config/iris.properties"),
        iris("Sat Nov 21 02:00:00 CLST 2026", "b"),
    )
    .unwrap();
    publish_instance(&owner, "Dated").await;
    assert!(update_instance(&friend, &installed.name).await.unwrap());
    assert!(
        fs::read_to_string(local.join("config/iris.properties"))
            .unwrap()
            .contains("shaderPack=b")
    );
}

// The default server chosen at publication tops a new copy's server list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires isolated Node Worker fixture"]
async fn worker_default_server_goes_first_in_new_copies() {
    use crate::servers::{Change, ServerStore};
    let (_server, fixture) = server();
    let (_owner_root, owner, _) = store(&fixture, 0).await;
    let (_friend_root, friend, _) = store(&fixture, 1).await;
    owner
        .create(&Instance::new("Servers".into(), "1.21.1".into()))
        .unwrap();
    let root = owner.directory("Servers").unwrap();
    jar(&root.join("mods/shared.jar"), "shared", "1");
    let servers = ServerStore::new(owner.clone(), "Servers".into());
    servers
        .apply(
            &servers.load().unwrap(),
            Change::Add {
                name: "Other".into(),
                address: "other.example.test".into(),
            },
        )
        .unwrap();
    let game = GameLauncher::default();
    let address =
        add_default_server(&owner, "Servers", &game, "Our server", "play.example.test").unwrap();
    let published = publish_selected(
        owner.clone(),
        "Servers".into(),
        game,
        DownloadControl::default(),
        progress(),
        Some(snapshot(&owner, "Servers", &DownloadControl::default()).unwrap()),
        Some(PublishReview {
            baseline: None,
            excluded: Default::default(),
            default_server: Some(address),
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        published.manifest.content.default_server.as_deref(),
        Some("play.example.test")
    );
    let installed = install(
        friend.clone(),
        published.manifest.instance_id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap();
    let names: Vec<_> = ServerStore::new(friend.clone(), installed.name.clone())
        .load()
        .unwrap()
        .entries()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["Our server", "Other"]);
}

fn set_loader(store: &InstanceStore, name: &str, version: &str) {
    let _lock = store.lock_mutations().unwrap();
    store
        .set_loader_version_locked(name, Some(version))
        .unwrap();
}
fn loader_of(store: &InstanceStore, name: &str) -> Option<String> {
    store.load(name).unwrap().instance.loader_version
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated cross-language fixture; requires NOXMERA_GLOBAL_TEST_NODE"]
async fn worker_loader_version_travels_with_a_revision_but_minecraft_and_loader_do_not() {
    let (_server, fixture) = server();
    let (_owner_root, owner, owner_client) = store(&fixture, 0).await;
    let (_friend_root, friend, friend_client) = store(&fixture, 1).await;
    let mut summer = Instance::new("Summer".into(), "1.21.1".into());
    summer.loader = Some("fabric".into());
    summer.loader_version = Some("0.19.5".into());
    owner.create(&summer).unwrap();
    let source = owner.directory("Summer").unwrap();
    jar(&source.join("mods/base.jar"), "base", "1");
    let first = publish_instance(&owner, "Summer").await;
    let id = first.manifest.instance_id.clone();
    let name = install(
        friend.clone(),
        id.clone(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap()
    .name;
    assert_eq!(loader_of(&friend, &name).as_deref(), Some("0.19.5"));

    // The loader alone is a change, and it reaches the follower.
    set_loader(&owner, "Summer", "0.20.1");
    let second = publish_instance(&owner, "Summer").await;
    assert_eq!(second.manifest.loader_version.as_deref(), Some("0.20.1"));
    assert!(update_instance(&friend, &name).await.unwrap());
    assert_eq!(loader_of(&friend, &name).as_deref(), Some("0.20.1"));
    assert_eq!(binding(&friend, &name).unwrap().unwrap().revision, 2);
    assert!(!update_instance(&friend, &name).await.unwrap());

    // Back down together with a mod change.
    set_loader(&owner, "Summer", "0.19.5");
    jar(&source.join("mods/extra.jar"), "extra", "1");
    publish_instance(&owner, "Summer").await;
    assert!(update_instance(&friend, &name).await.unwrap());
    assert_eq!(loader_of(&friend, &name).as_deref(), Some("0.19.5"));

    // The friend's own newer loader survives an update that does not touch it.
    set_loader(&friend, &name, "0.21.0");
    jar(&source.join("mods/extra.jar"), "extra", "2");
    publish_instance(&owner, "Summer").await;
    assert!(update_instance(&friend, &name).await.unwrap());
    assert_eq!(loader_of(&friend, &name).as_deref(), Some("0.21.0"));

    // An editor who is behind cannot take the pack back to the old loader.
    owner_client
        .set_role(
            &id,
            &friend_client.identity,
            Role::Editor,
            owner_client.details(&id).await.unwrap().access.revision,
        )
        .await
        .unwrap();
    set_loader(&friend, &name, "0.19.5");
    set_loader(&owner, "Summer", "0.20.1");
    publish_instance(&owner, "Summer").await;
    let publish_behind = |excluded: &[&str]| {
        let (friend, name) = (friend.clone(), name.clone());
        let excluded = excluded.iter().map(|key| key.to_string()).collect();
        let client = &owner_client;
        let id = id.clone();
        async move {
            let baseline = Some(client.details(&id).await.unwrap().manifest);
            publish_selected(
                friend,
                name,
                GameLauncher::default(),
                DownloadControl::default(),
                progress(),
                None,
                Some(PublishReview {
                    baseline,
                    excluded,
                    default_server: None,
                }),
            )
            .await
        }
    };
    jar(
        &friend.directory(&name).unwrap().join("mods/mine.jar"),
        "mine",
        "1",
    );
    let error = publish_behind(&[]).await.unwrap_err();
    assert!(error.contains("another loader version"), "{error}");
    let kept = publish_behind(&[LOADER]).await.unwrap();
    assert_eq!(kept.manifest.loader_version.as_deref(), Some("0.20.1"));

    // Another loader still needs a new Global instance.
    let mut document = owner.load("Summer").unwrap().instance;
    document.loader = Some("quilt".into());
    fs::write(
        source.join("instance.json"),
        serde_json::to_vec(&document).unwrap(),
    )
    .unwrap();
    let error = publish(
        owner.clone(),
        "Summer".into(),
        GameLauncher::default(),
        DownloadControl::default(),
        progress(),
    )
    .await
    .unwrap_err();
    assert!(error.contains("Create a new Global instance"), "{error}");
}
