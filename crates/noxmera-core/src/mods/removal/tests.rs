use super::*;
use crate::{Instance, InstanceStore, LauncherPaths, mods::Leaving};
use std::{fs, io::Write};

const LIBRARY: &str = r#""custom":{"modmenu":{"badges":["library"]}}"#;

struct Fixture {
    _root: tempfile::TempDir,
    downloads: tempfile::TempDir,
    instances: InstanceStore,
    store: ModStore,
    mods: PathBuf,
}
impl Fixture {
    fn new(loader: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut instance = Instance::new("Play".into(), "1.21.1".into());
        instance.loader = Some(loader.into());
        instances.create(&instance).unwrap();
        let mods = instances.directory("Play").unwrap().join("mods");
        fs::create_dir_all(&mods).unwrap();
        Self {
            store: ModStore::new(instances.clone(), "Play".into()),
            downloads: tempfile::tempdir().unwrap(),
            _root: root,
            instances,
            mods,
        }
    }
    /// A Fabric mod put in the folder by hand; `rest` is extra metadata.
    fn put(&self, id: &str, rest: &str) -> &Self {
        jar(
            &self.mods.join(format!("{id}.jar")),
            &fabric(id, "1.0.0", rest),
        );
        self
    }
    /// Installs a version of each mod, as the catalog does.
    fn install(&self, mods: &[(&str, &str, &str)], brought: &[&str], replaced: &[&str]) {
        let sources: Vec<_> = mods
            .iter()
            .map(|(id, version, rest)| {
                let path = self.downloads.path().join(format!("{id}-{version}.jar"));
                jar(&path, &fabric(id, version, rest));
                path
            })
            .collect();
        let own = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let brought: Vec<String> = own(brought);
        let document = self.instances.load("Play").unwrap();
        self.store
            .apply_change(Incoming {
                sources: &sources,
                revision: document.revision(),
                existing: &[],
                snapshot: None,
                leaving: &Leaving {
                    replaced: own(replaced),
                    disabled: vec![],
                },
                needs: true,
                brought: &brought,
                known: false,
            })
            .unwrap();
    }
    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.mods).unwrap().flatten();
        let mut names: Vec<_> = entries
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
    /// Unused dependencies when these mods are deleted, with a mark on the chosen ones.
    fn unused(&self, files: &[&str]) -> Vec<String> {
        let after = self.store.after_removing(&own(files)).unwrap();
        let mark = |item: &Unused| if item.chosen { "+" } else { "" };
        after
            .unused
            .iter()
            .map(|item| format!("{}{}", mark(item), item.file))
            .collect()
    }
}
fn own(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}
fn fabric(id: &str, version: &str, rest: &str) -> (&'static str, String) {
    let comma = if rest.is_empty() { "" } else { "," };
    let text = format!(r#"{{"schemaVersion":1,"id":"{id}","version":"{version}"{comma}{rest}}}"#);
    ("fabric.mod.json", text)
}
fn bytes((name, text): &(&str, String), inner: Option<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(*name, options).unwrap();
    zip.write_all(text.as_bytes()).unwrap();
    if let Some((name, bytes)) = inner {
        zip.start_file(name, options).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn jar(path: &Path, metadata: &(&str, String)) {
    fs::write(path, bytes(metadata, None)).unwrap();
}

#[test]
fn a_library_is_offered_only_when_nobody_else_uses_it() {
    let it = Fixture::new("fabric");
    it.put(
        "minimap",
        r#""depends":{"config":"*","sounds":"*","maths":"*","fabricloader":"*"}"#,
    )
    .put("config", &format!(r#""depends":{{"maths":"*"}},{LIBRARY}"#))
    .put("maths", LIBRARY)
    // Not a library, and nobody knows who put it there.
    .put("sounds", "");
    assert_eq!(it.unused(&["minimap.jar"]), ["config.jar", "maths.jar"]);
    // An optional use counts, and so does a mod that is turned off.
    it.put("menu", r#""suggests":{"maths":"*"}"#);
    assert_eq!(it.unused(&["minimap.jar"]), ["config.jar"]);
    it.put("off", r#""depends":{"config":"*"}"#);
    fs::rename(it.mods.join("off.jar"), it.mods.join("off.jar.disabled")).unwrap();
    assert!(it.unused(&["minimap.jar"]).is_empty());
    assert_eq!(
        it.unused(&["minimap.jar", "menu.jar", "off.jar.disabled"]),
        ["config.jar", "maths.jar"]
    );
    // A mod that leaves without having used it says nothing about it.
    assert!(it.unused(&["menu.jar"]).is_empty());
    assert!(
        it.store
            .after_disabling(&own(&["minimap.jar"]))
            .unwrap()
            .is_empty()
    );
}

/// What a bundled mod needs is needed too, and a mod can be needed for one it bundles.
#[test]
fn bundled_mods_count_on_both_sides() {
    let it = Fixture::new("fabric");
    it.put("minimap", r#""depends":{"api-events":"*"}"#);
    let nested = |outer: &str, rest: &str, inner: (&'static str, String)| {
        let metadata = fabric(
            outer,
            "1.0.0",
            &format!(r#""jars":[{{"file":"in.jar"}}]{rest}"#),
        );
        let inner = ("in.jar", bytes(&inner, None));
        fs::write(
            it.mods.join(format!("{outer}.jar")),
            bytes(&metadata, Some(inner)),
        )
        .unwrap();
    };
    nested(
        "api",
        &format!(",{LIBRARY}"),
        fabric("api-events", "1.0.0", ""),
    );
    assert_eq!(it.unused(&["minimap.jar"]), ["api.jar"]);
    nested(
        "map",
        "",
        fabric("map-core", "1.0.0", r#""depends":{"api":"*"}"#),
    );
    assert!(it.unused(&["minimap.jar"]).is_empty());

    // Mod Menu carries the library that its page asks for, and does not declare it.
    let it = Fixture::new("fabric");
    let nested = |outer: &str| {
        let metadata = fabric(outer, "1.0.0", r#""jars":[{"file":"in.jar"}]"#);
        let inner = ("in.jar", bytes(&fabric("placeholders", "1.0.0", ""), None));
        let path = it.mods.join(format!("{outer}.jar"));
        fs::write(path, bytes(&metadata, Some(inner))).unwrap();
    };
    nested("menu");
    it.install(
        &[("placeholders", "2.0.0", "")],
        &["placeholders-2.0.0.jar"],
        &[],
    );
    assert_eq!(it.unused(&["menu.jar"]), ["+placeholders-2.0.0.jar"]);
    nested("other");
    assert!(
        it.unused(&["menu.jar"]).is_empty(),
        "another one uses it too"
    );
}

#[test]
fn forge_metadata_tells_required_from_optional() {
    let it = Fixture::new("neoforge");
    let put = |id: &str, kind: Option<&str>| {
        let dependency = kind.map_or_else(String::new, |kind| {
            format!("[[dependencies.{id}]]\nmodId=\"config\"\ntype=\"{kind}\"\n")
        });
        let text = format!("[[mods]]\nmodId=\"{id}\"\nversion=\"1.0\"\n{dependency}");
        jar(
            &it.mods.join(format!("{id}.jar")),
            &("META-INF/neoforge.mods.toml", text),
        );
    };
    put("config", None);
    put("minimap", Some("required"));
    let broken = |file: &str| {
        it.store
            .after_disabling(&own(&[file]))
            .unwrap()
            .broken_files()
    };
    assert_eq!(broken("config.jar"), ["minimap.jar"]);
    put("minimap", Some("optional"));
    assert!(broken("config.jar").is_empty());
}

#[test]
fn what_needs_a_deleted_mod_is_told_to_the_end_of_the_chain() {
    let it = Fixture::new("fabric");
    it.put("base", "")
        .put("lib", r#""depends":{"base":"*"}"#)
        .put("addon", r#""depends":{"lib":"*"}"#)
        .put("other", "");
    let after = it.store.after_disabling(&own(&["base.jar"])).unwrap();
    assert_eq!(after.broken_files(), ["lib.jar", "addon.jar"]);
    let told: Vec<_> = after
        .broken
        .iter()
        .map(|problem| problem.to_string())
        .collect();
    assert_eq!(
        told,
        ["lib se quedaría sin base", "addon se quedaría sin lib"]
    );
    assert_eq!(it.store.after_removing(&own(&["base.jar"])).unwrap(), after);
    assert!(
        it.store
            .after_removing(&own(&["other.jar"]))
            .unwrap()
            .is_empty()
    );

    it.store
        .remove_and_disable(&own(&["base.jar"]), &after.broken_files())
        .unwrap();
    assert_eq!(
        it.names(),
        ["addon.jar.disabled", "lib.jar.disabled", "other.jar"]
    );
    // Nothing is left half done.
    let failed = it
        .store
        .remove_and_disable(&own(&["gone.jar"]), &own(&["other.jar"]));
    assert!(failed.is_err());
    assert_eq!(
        it.names(),
        ["addon.jar.disabled", "lib.jar.disabled", "other.jar"]
    );
}

/// The launcher remembers what it brought, by its contents.
#[test]
fn a_dependency_that_came_with_a_mod_leaves_with_it() {
    let it = Fixture::new("fabric");
    let needs = r#""depends":{"config":"*"}"#;
    it.install(
        &[("minimap", "1.0.0", needs), ("config", "1.0.0", "")],
        &["config-1.0.0.jar"],
        &[],
    );
    let minimap = ["minimap-1.0.0.jar"];
    assert_eq!(it.unused(&minimap), ["+config-1.0.0.jar"]);
    // Its update is still a dependency, and so is the old one after undoing.
    it.install(&[("config", "2.0.0", "")], &[], &["config-1.0.0.jar"]);
    assert_eq!(it.unused(&minimap), ["+config-2.0.0.jar"]);
    let change = it.store.last_change().unwrap().unwrap();
    it.store.undo_change(change.id).unwrap();
    assert_eq!(it.unused(&minimap), ["+config-1.0.0.jar"]);
    // Another version put there by hand is the player's.
    jar(
        &it.mods.join("config-1.0.0.jar"),
        &fabric("config", "1.5.0", ""),
    );
    assert!(it.unused(&minimap).is_empty());
}

#[test]
fn a_mod_that_the_player_picked_is_not_offered() {
    let it = Fixture::new("fabric");
    let needs = r#""depends":{"config":"*"}"#;
    it.install(&[("config", "1.0.0", "")], &[], &[]);
    it.install(&[("minimap", "1.0.0", needs)], &[], &[]);
    assert!(it.unused(&["minimap-1.0.0.jar"]).is_empty());
    // It came as a dependency, was deleted, and then the player asked for it.
    let it = Fixture::new("fabric");
    it.install(&[("config", "1.0.0", "")], &["config-1.0.0.jar"], &[]);
    it.store.remove(&own(&["config-1.0.0.jar"])).unwrap();
    it.install(&[("config", "1.0.0", "")], &[], &[]);
    it.install(&[("minimap", "1.0.0", needs)], &[], &[]);
    assert!(it.unused(&["minimap-1.0.0.jar"]).is_empty());
}

#[test]
fn choosing_what_leaves_never_leaves_a_library_without_its_own() {
    let it = Fixture::new("fabric");
    let maths = r#""depends":{"maths":"*"}"#;
    it.put("minimap", r#""depends":{"config":"*"}"#)
        .put("config", &format!("{maths},{LIBRARY}"));
    // Brought by the launcher, but the one that needs it stays unless it is chosen.
    it.install(&[("maths", "1.0.0", "")], &["maths-1.0.0.jar"], &[]);
    assert_eq!(
        it.unused(&["minimap.jar"]),
        ["config.jar", "maths-1.0.0.jar"]
    );
    let mut unused = it
        .store
        .after_removing(&own(&["minimap.jar"]))
        .unwrap()
        .unused;
    let chosen = |unused: &[Unused]| unused.iter().map(|i| i.chosen).collect::<Vec<_>>();
    toggle_unused(&mut unused, 1);
    assert_eq!(
        chosen(&unused),
        [true, true],
        "maths alone would break config"
    );
    toggle_unused(&mut unused, 0);
    assert_eq!(chosen(&unused), [false, false]);
    toggle_unused(&mut unused, 0);
    assert_eq!(chosen(&unused), [true, false]);
}

/// Read-only: what deleting each mod of a real folder would say, and how long it takes.
/// `NOXMERA_REMOVAL_ROOT` is a library folder and `NOXMERA_REMOVAL_NAME` its instance.
#[test]
#[ignore = "reads a real instance"]
fn real_instance_probe() {
    let root = std::env::var("NOXMERA_REMOVAL_ROOT").unwrap();
    let name = std::env::var("NOXMERA_REMOVAL_NAME").unwrap();
    let store = ModStore::new(
        InstanceStore::new(LauncherPaths::new(Path::new(&root))),
        name,
    );
    let folder = store.folder(false).unwrap();
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".jar"))
        .collect();
    files.sort();
    for file in &files[..2] {
        let start = std::time::Instant::now();
        store.after_disabling(std::slice::from_ref(file)).unwrap();
        let disabling = start.elapsed();
        let start = std::time::Instant::now();
        store.after_removing(std::slice::from_ref(file)).unwrap();
        println!(
            "{file}: disabling {disabling:.0?}, removing {:.0?}",
            start.elapsed()
        );
    }
    let limit = std::env::var("NOXMERA_REMOVAL_COUNT").map_or(40, |count| count.parse().unwrap());
    for file in files.iter().take(limit) {
        let after = store.after_removing(std::slice::from_ref(file)).unwrap();
        if !after.is_empty() {
            let unused: Vec<_> = after.unused.iter().map(|item| &item.name).collect();
            println!(
                "{file}: breaks {:?}, unused {unused:?}",
                after.broken_files().len()
            );
        }
    }
}
