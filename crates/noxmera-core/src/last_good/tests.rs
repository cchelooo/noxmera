use super::*;
use crate::{InstanceSettings, LauncherPaths};

struct Play {
    _root: tempfile::TempDir,
    store: InstanceStore,
    folder: PathBuf,
}
fn jar_bytes(id: &str, version: &str, rest: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    let text = format!(
        r#"{{"schemaVersion":1,"id":"{id}","name":"{} mod","version":"{version}"{rest}}}"#,
        id.to_uppercase()
    );
    zip.write_all(text.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}
impl Play {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("Play".into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        instance.loader_version = Some("0.16.0".into());
        store.create(&instance).unwrap();
        let folder = store.directory("Play").unwrap();
        fs::create_dir_all(folder.join("mods")).unwrap();
        Self {
            _root: root,
            store,
            folder,
        }
    }
    fn write(&self, path: &str, bytes: &[u8]) {
        let target = self.folder.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        // As the launcher does: a new file takes the name.
        let _ = fs::remove_file(&target);
        fs::write(target, bytes).unwrap();
    }
    fn jar(&self, file: &str, id: &str, version: &str) {
        self.write(&format!("mods/{file}"), &jar_bytes(id, version, ""));
    }
    fn remove(&self, file: &str) {
        fs::remove_file(self.folder.join("mods").join(file)).unwrap();
    }
    fn turn(&self, file: &str, on: bool) {
        ModStore::new(self.store.clone(), "Play".into())
            .set_enabled(&[file.into()], on)
            .unwrap();
    }
    fn session(&self, well: bool) {
        session_started(&self.store, "Play").unwrap();
        session_ended(&self.store, "Play", well).unwrap();
    }
    fn compare(&self) -> Comparison {
        compare(&self.store, "Play").unwrap().unwrap()
    }
    fn told(&self) -> Vec<(Kind, String)> {
        let told = |item: &ModDifference| (item.kind, item.name().to_owned());
        self.compare().mods.iter().map(told).collect()
    }
    fn restore(&self, choice: &Choice) -> Result<Restored, String> {
        restore(&self.store, "Play", choice)
    }
    /// Every file that matters, by path.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut found = settings_files(&self.folder);
        for entry in fs::read_dir(self.folder.join("mods")).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            found.insert(format!("mods/{name}"), fs::read(entry.path()).unwrap());
        }
        found
    }
    fn kept(&self) -> usize {
        let jars = fs::read_dir(self.folder.join(FOLDER).join("jars"));
        jars.map_or(0, |entries| entries.flatten().count())
    }
    fn loader(&self, version: &str) {
        let document = self.store.load("Play").unwrap();
        let mut settings = InstanceSettings::from(&document.instance);
        settings.loader_version = Some(version.into());
        settings.max_memory = Some(3000);
        self.store.save_settings("Play", &settings, None).unwrap();
    }
}

#[test]
fn nothing_to_compare_until_a_session_ends_well() {
    let play = Play::new();
    play.jar("a.jar", "a", "1.0");
    assert!(compare(&play.store, "Play").unwrap().is_none());
    play.session(false);
    assert!(compare(&play.store, "Play").unwrap().is_none());
    assert_eq!(play.kept(), 0);
    play.session(true);
    assert!(play.compare().is_empty());
    assert_eq!(play.kept(), 1);
}

#[test]
fn everything_that_changed_is_told_and_returns_in_one_go() {
    let play = Play::new();
    for (file, id) in [
        ("up", "up"),
        ("gone", "gone"),
        ("off", "off"),
        ("same", "same"),
    ] {
        play.jar(&format!("{file}-1.jar"), id, "1.0");
    }
    play.jar("late.jar.disabled", "late", "1.0");
    play.write("config/a.toml", b"value = 1\n");
    play.write("config/deep/b.json", b"{\"a\":1,\"b\":2}");
    play.session(true);
    let good = play.files();

    play.remove("up-1.jar");
    play.jar("up-2.jar", "up", "2.0");
    play.remove("gone-1.jar");
    play.turn("off-1.jar", false);
    play.turn("late.jar.disabled", true);
    play.jar("new.jar", "new", "1.0");
    play.write("config/a.toml", b"value = 2\n");
    fs::remove_file(play.folder.join("config/deep/b.json")).unwrap();
    play.loader("0.17.0");
    play.session(false);
    let broken = play.files();
    let settings = InstanceSettings::from(&play.store.load("Play").unwrap().instance);

    assert_eq!(
        play.told(),
        [
            (Kind::Updated, "UP mod".to_owned()),
            (Kind::Added, "NEW mod".into()),
            (Kind::Enabled, "LATE mod".into()),
            (Kind::Removed, "GONE mod".into()),
            (Kind::Disabled, "OFF mod".into()),
        ]
    );
    let found = play.compare();
    let up = &found.mods[0];
    let version = |side: &Option<Side>| side.as_ref().unwrap().entry.version.clone();
    assert_eq!(
        (version(&up.before), version(&up.after)),
        ("1.0".into(), "2.0".into())
    );
    assert_eq!(found.files, ["config/a.toml", "config/deep/b.json"]);
    assert_eq!(
        found.settings,
        [
            SettingDifference::LoaderVersion {
                before: "0.16.0".into(),
                after: "0.17.0".into()
            },
            SettingDifference::Memory {
                before: None,
                after: Some(3000)
            },
        ]
    );
    assert!(found.mods.iter().all(ModDifference::can_return));

    let restored = play.restore(&Choice::Everything).unwrap();
    assert_eq!(
        (restored.mods, restored.files, restored.settings),
        (5, 2, true)
    );
    assert!(play.compare().is_empty(), "{:?}", play.compare());
    // What came later is disabled, not deleted.
    let mut expected = good;
    expected.insert("mods/new.jar.disabled".into(), jar_bytes("new", "1.0", ""));
    assert_eq!(play.files(), expected);

    undo(&play.store, "Play").unwrap();
    assert_eq!(play.files(), broken);
    let now = InstanceSettings::from(&play.store.load("Play").unwrap().instance);
    assert_eq!(now, settings);
    assert!(undo(&play.store, "Play").is_err());
}

#[test]
fn one_mod_returns_alone_unless_another_would_stop_loading() {
    let play = Play::new();
    play.jar("library.jar", "library", "1.0");
    play.session(true);
    play.jar("library.jar", "library", "2.0.0");
    let user = jar_bytes("user", "1.0", r#","depends":{"library":">=2"}"#);
    play.write("mods/user.jar", &user);
    play.write("config/a.toml", b"value = 2\n");
    let mods = play.compare().mods;
    let library = mods.iter().find(|item| item.kind == Kind::Updated).unwrap();
    let refused = play
        .restore(&Choice::Mods(vec![library.clone()]))
        .unwrap_err();
    assert!(refused.contains("USER mod no admite"), "{refused}");
    assert_eq!(play.told().len(), 2);

    let added = mods.iter().find(|item| item.kind == Kind::Added).unwrap();
    play.restore(&Choice::Mods(vec![added.clone()])).unwrap();
    play.restore(&Choice::Mods(vec![library.clone()])).unwrap();
    assert!(play.compare().mods.is_empty());
    let kept = play.files();
    assert_eq!(kept["mods/user.jar.disabled"], user);
    assert_eq!(kept["mods/library.jar"], jar_bytes("library", "1.0", ""));
}

/// By hand it is easy to leave a mod twice; undoing returns even to that.
#[test]
fn a_mod_put_in_twice_is_told_and_undoing_brings_both_back() {
    let play = Play::new();
    play.jar("zoom-1.jar", "zoom", "1.0");
    play.session(true);
    play.jar("zoom-2.jar", "zoom", "2.0");
    let broken = play.files();
    assert_eq!(play.told(), [(Kind::Repeated, "ZOOM mod".to_owned())]);
    play.restore(&Choice::Everything).unwrap();
    assert!(play.compare().is_empty());
    undo(&play.store, "Play").unwrap();
    assert_eq!(play.files(), broken);
}

#[test]
fn a_file_written_over_cannot_return_and_the_rest_does() {
    let play = Play::new();
    play.jar("a.jar", "a", "1.0");
    play.jar("b.jar", "b", "1.0");
    play.session(true);
    // Written inside the same file, as Explorer does: the second name changes too.
    let newer = jar_bytes("a", "2.0-longer", "");
    fs::write(play.folder.join("mods/a.jar"), &newer).unwrap();
    play.remove("b.jar");
    let found = play.compare();
    let able: Vec<_> = found
        .mods
        .iter()
        .map(|m| (m.kind, m.can_return()))
        .collect();
    assert_eq!(able, [(Kind::Updated, false), (Kind::Removed, true)]);
    assert_eq!(play.restore(&Choice::Everything).unwrap().mods, 1);
    assert_eq!(play.files()["mods/a.jar"], newer);
    assert!(play.folder.join("mods/b.jar").is_file());
}

#[test]
fn the_same_content_is_not_a_change() {
    let play = Play::new();
    play.jar("a.jar", "a", "1.0");
    play.jar("b.jar", "b", "1.0");
    play.write(
        "config/a.properties",
        b"#Sat Dec 26 10:00:00 CET 2026\nkey=1\n",
    );
    play.write("config/b.json", b"{\"a\":1,\"b\":2}");
    play.write("config/image.png", b"\x89PNG\xff");
    play.session(true);
    // Copied again, renamed, and written again by the game.
    play.jar("a.jar", "a", "1.0");
    fs::rename(
        play.folder.join("mods/b.jar"),
        play.folder.join("mods/other.jar"),
    )
    .unwrap();
    play.write(
        "config/a.properties",
        b"#Sun Dec 27 11:30:00 CET 2026\nkey=1\n",
    );
    play.write("config/b.json", b"{ \"b\": 2, \"a\": 1 }");
    play.write("config/image.png", b"\x89PNG\xfe");
    let found = play.compare();
    assert!(found.is_empty(), "{found:?}");
}

/// A modpack that went back is on its previous version for everything: it can be updated
/// again, and the mods that the new one brought are not left disabled.
#[test]
fn a_modpack_returns_to_its_version_with_its_list_of_files() {
    let play = Play::new();
    let version = |name: &str, files: &str| {
        let path = play.folder.join("instance.json");
        let mut instance: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        instance["modpackId"] = "pack".into();
        instance["modpackVersion"] = format!("id-{name}").into();
        instance["noxmeraModpack"] = serde_json::json!({"packVersion": name});
        fs::write(&path, serde_json::to_vec(&instance).unwrap()).unwrap();
        play.write(INVENTORY, format!("{{\"files\":{{{files}}}}}").as_bytes());
    };
    let list = || fs::read_to_string(play.folder.join(INVENTORY)).unwrap();
    version("1.0", r#""mods/a.jar":"1""#);
    play.jar("a.jar", "a", "1.0");
    play.session(true);
    let old = list();
    version("2.0", r#""mods/a.jar":"2","mods/b.jar":"1""#);
    let new = list();
    play.jar("a.jar", "a", "2.0.0");
    play.jar("b.jar", "b", "1.0");
    play.jar("mine.jar", "mine", "1.0");
    let pack = PackDifference {
        before: "1.0".into(),
        after: "2.0".into(),
        can_return: true,
    };
    assert_eq!(play.compare().pack, Some(pack.clone()));

    play.restore(&Choice::Everything).unwrap();
    assert!(play.compare().is_empty(), "{:?}", play.compare());
    assert_eq!(list(), old);
    let names: Vec<_> = play.files().into_keys().collect();
    assert_eq!(names, ["mods/a.jar", "mods/mine.jar.disabled"]);
    let instance = play.store.load("Play").unwrap().instance;
    assert_eq!(instance.modpack_version.as_deref(), Some("id-1.0"));
    assert_eq!(instance.extra["noxmeraModpack"]["packVersion"], "1.0");

    undo(&play.store, "Play").unwrap();
    assert_eq!(list(), new);
    assert_eq!(play.compare().pack, Some(pack));
    let names: Vec<_> = play.files().into_keys().collect();
    assert_eq!(names, ["mods/a.jar", "mods/b.jar", "mods/mine.jar"]);
}

#[test]
fn another_minecraft_has_no_way_back() {
    let play = Play::new();
    play.jar("a.jar", "a", "1.0");
    play.session(true);
    let path = play.folder.join("instance.json");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("1.21.1", "26.3")).unwrap();
    play.remove("a.jar");
    let found = play.compare();
    assert_eq!(
        found.moved,
        Some(("1.21.1 Fabric".into(), "26.3 Fabric".into()))
    );
    assert!(play.restore(&Choice::Everything).is_err());
}

#[test]
fn a_session_that_nobody_saw_end_counts_when_minecraft_says_so() {
    let play = Play::new();
    play.jar("a.jar", "a", "1.0");
    session_started(&play.store, "Play").unwrap();
    play.write("noxmera-launch.log", b"[Render thread/INFO]: Loading\n");
    session_started(&play.store, "Play").unwrap();
    assert!(compare(&play.store, "Play").unwrap().is_none());
    play.write("noxmera-launch.log", b"[Render thread/INFO]: Stopping!\n");
    play.write("config/a.toml", b"value = 1\n");
    session_started(&play.store, "Play").unwrap();
    // Nobody kept its settings files, so nothing is said about them.
    assert!(play.compare().is_empty());
}

#[test]
fn the_second_names_are_not_counted_as_space() {
    let play = Play::new();
    let other = || crate::disk_usage::instances(&play.store).unwrap()[0].other;
    play.jar("a.jar", "a", "1.0");
    play.session(true);
    let kept = other();
    let size = fs::metadata(play.folder.join("mods/a.jar")).unwrap().len();
    play.turn("a.jar", false);
    assert_eq!(other(), kept);
    // Gone from the instance, it does take space.
    play.remove("a.jar.disabled");
    assert_eq!(other(), kept + size);
}

/// What it costs with a real instance: `NOXMERA_LAST_GOOD_ROOT` is a launcher folder and
/// `NOXMERA_LAST_GOOD_NAME` an instance. Use a copy: it writes in it.
#[test]
#[ignore]
fn real_instance_probe() {
    let root = std::env::var("NOXMERA_LAST_GOOD_ROOT").unwrap();
    let name = std::env::var("NOXMERA_LAST_GOOD_NAME").unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root));
    let time = |what: &str, run: &mut dyn FnMut()| {
        let start = std::time::Instant::now();
        run();
        println!("{what}: {} ms", start.elapsed().as_millis());
    };
    for _ in 0..2 {
        time("start", &mut || session_started(&store, &name).unwrap());
        time("end", &mut || session_ended(&store, &name, true).unwrap());
    }
    time("compare", &mut || {
        let found = compare(&store, &name).unwrap().unwrap();
        println!("{} mods, {:?}", found.mods.len(), found.files);
    });
}
