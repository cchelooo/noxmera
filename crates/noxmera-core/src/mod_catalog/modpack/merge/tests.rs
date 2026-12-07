use super::*;
use crate::LauncherPaths;
use std::io::Write;

fn jar(root: &Path, name: &str, id: &str, version: &str, deps: serde_json::Value) {
    fs::create_dir_all(root.join("mods")).unwrap();
    let file = fs::File::create(root.join("mods").join(name)).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        serde_json::to_string(
            &serde_json::json!({"schemaVersion":1,"id":id,"version":version,"depends":deps}),
        )
        .unwrap()
        .as_bytes(),
    )
    .unwrap();
    zip.finish().unwrap();
}
fn fixture() -> (
    tempfile::TempDir,
    InstanceStore,
    Instance,
    Workspace,
    Instance,
) {
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    let mut base = Instance::new("Base".into(), "1.21.1".into());
    base.loader = Some("fabric".into());
    base.loader_version = Some("0.16.10".into());
    base.icon = Some("custom".into());
    store.create(&base).unwrap();
    let workspace = Workspace::new(&store, "Base".into()).unwrap();
    let mut incoming = base.clone();
    incoming.name = "Pack".into();
    incoming.modpack_provider = Some("modrinth".into());
    incoming.modpack_id = Some("project".into());
    incoming.modpack_version = Some("release".into());
    workspace.store.create(&incoming).unwrap();
    (temp, store, base, workspace, incoming)
}
#[test]
fn resolver_keeps_compatible_existing_and_downgrades_only_to_satisfy_all_requirements() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(
        &root,
        "library-new.jar",
        "library",
        "3.0.0",
        serde_json::json!({}),
    );
    jar(
        &source,
        "library-old.jar",
        "library",
        "2.0.0",
        serde_json::json!({}),
    );
    jar(
        &source,
        "feature.jar",
        "feature",
        "1.0.0",
        serde_json::json!({"library":">=2 <3","minecraft":"1.21.1","fabricloader":">=0.16","java":">=21"}),
    );
    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(root.join("config/settings.json"), "original").unwrap();
    fs::create_dir_all(source.join("config")).unwrap();
    fs::write(source.join("config/settings.json"), "pack").unwrap();
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    let review = plan.review.as_ref().unwrap();
    assert_eq!(review.kept_files, ["config/settings.json"]);
    assert!(review.issue.is_none(), "{:?}", review.issue);
    assert!(matches!(
        review
            .mods
            .iter()
            .find(|m| m.pack.path == "mods/library-old.jar")
            .unwrap()
            .status,
        ModStatus::Choice { use_pack: true, .. }
    ));
    let result = plan.apply(&store, &DownloadControl::default()).unwrap();
    assert_eq!(result.icon, base.icon);
    assert!(!root.join("mods/library-new.jar").exists());
    assert!(root.join("mods/library-old.jar").exists());
    assert_eq!(
        fs::read_to_string(root.join("config/settings.json")).unwrap(),
        "original"
    );
    assert_eq!(store.list_summaries().unwrap().instances.len(), 1);
    assert!(!store.paths().root().join(transaction::JOURNAL).exists());
}
#[test]
fn incompatible_dependencies_warn_and_changed_files_never_mutate_the_destination() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(
        &root,
        "a.jar",
        "a",
        "1",
        serde_json::json!({"library":">=3"}),
    );
    jar(
        &source,
        "b.jar",
        "b",
        "1",
        serde_json::json!({"library":"<3"}),
    );
    jar(&source, "lib.jar", "library", "3", serde_json::json!({}));
    let original = fs::read(root.join("mods/a.jar")).unwrap();
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    // A dependency problem is a warning: the user may still combine.
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    assert!(matches!(
        &plan.review.as_ref().unwrap().issue,
        Some(solver::Issue::Requires { id, .. }) if id == "library"
    ));
    drop(plan);
    assert_eq!(fs::read(root.join("mods/a.jar")).unwrap(), original);
    let workspace = Workspace::new(&store, base.name.clone()).unwrap();
    workspace.store.create(&incoming).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(&source, "lib.jar", "library", "3", serde_json::json!({}));
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty());
    jar(&root, "extra.jar", "extra", "1", serde_json::json!({}));
    assert!(
        plan.apply(&store, &DownloadControl::default())
            .unwrap_err()
            .contains("cambiaron")
    );
    assert!(!root.join("mods/lib.jar").exists());
}
#[test]
fn ranges_respect_or_and_prereleases_and_maven_bounds() {
    use ranges::Range;
    for (range, version, want) in [
        ("^0.2.0", "0.3.0", true),
        ("~1.2", "1.3", false),
        (">=2-", "2.0.0-beta.1", true),
        ("<2-", "2.0.0-beta.1", false),
        ("2-", "2", false),
        (">=1.0.0-beta <2", "1.0.0-rc.1", true),
        ("1.21.x", "1.21.1", true),
        ("1.21.x", "1.21.1-pre.1", true),
    ] {
        assert_eq!(
            Range {
                alternatives: vec![range.into()],
                maven: false
            }
            .matches(version)
            .unwrap(),
            want,
            "{range}: {version}"
        );
    }
    assert!(
        Range {
            alternatives: vec![">=3".into(), "1.*".into()],
            maven: false
        }
        .matches("1.2")
        .unwrap()
    );
    let range = Range {
        alternatives: vec!["(,1.0],[1.2,2.0)".into()],
        maven: true,
    };
    assert!(range.matches("1.2").unwrap());
    assert!(!range.matches("1.1").unwrap());
    assert!(!range.matches("2.0").unwrap());
}

#[test]
fn compatible_existing_library_is_preferred_and_the_user_can_take_the_pack_version() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(&root, "old.jar", "library", "1.5", serde_json::json!({}));
    jar(&source, "new.jar", "library", "2.5", serde_json::json!({}));
    jar(
        &source,
        "feature.jar",
        "feature",
        "1",
        serde_json::json!({"library":">=1 <3"}),
    );
    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(root.join("config/a.txt"), "old").unwrap();
    fs::create_dir_all(source.join("config")).unwrap();
    fs::write(source.join("config/a.txt"), "pack").unwrap();
    fs::create_dir_all(root.join("saves/world")).unwrap();
    fs::write(root.join("saves/world/level.dat"), "world").unwrap();
    let mut plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty());
    let review = plan.review.as_ref().unwrap();
    let index = review
        .mods
        .iter()
        .position(|m| m.pack.path == "mods/new.jar")
        .unwrap();
    let ModStatus::Choice { mine, use_pack } = &review.mods[index].status else {
        panic!("{:?}", review.mods[index].status);
    };
    assert!(!use_pack);
    assert_eq!(
        (
            mine[0].version.as_str(),
            review.mods[index].pack.version.as_str()
        ),
        ("1.5", "2.5")
    );
    plan.choose(index, true);
    assert!(plan.review.as_ref().unwrap().issue.is_none());
    plan.apply(&store, &DownloadControl::default()).unwrap();
    assert!(!root.join("mods/old.jar").exists());
    assert!(root.join("mods/new.jar").exists());
    assert!(root.join("mods/feature.jar").exists());
    // The instance already had this file: its own copy stays.
    assert_eq!(
        fs::read_to_string(root.join("config/a.txt")).unwrap(),
        "old"
    );
    assert_eq!(
        fs::read_to_string(root.join("saves/world/level.dat")).unwrap(),
        "world"
    );
}

#[test]
fn missing_dependency_warns_and_mismatched_game_is_blocked() {
    let (_temp, store, _base, workspace, incoming) = fixture();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(
        &source,
        "missing.jar",
        "feature",
        "1",
        serde_json::json!({"not_here":">=2"}),
    );
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty());
    assert_eq!(
        plan.review.as_ref().unwrap().issue,
        Some(solver::Issue::Missing {
            id: "not_here".into()
        })
    );
    let workspace = Workspace::new(&store, "Base".into()).unwrap();
    let mut other = incoming;
    other.version = "1.20.1".into();
    workspace.store.create(&other).unwrap();
    assert!(
        matches!(workspace.review(&store,&other,17,&DownloadControl::default()),Err(e) if e.contains("requiere Minecraft"))
    );
}

#[test]
fn forge_metadata_checks_loader_and_required_optional_ranges_without_panicking_on_bad_toml() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("forge.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file(
        "META-INF/mods.toml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(
        br#"modLoader="javafml"
loaderVersion="[47,48)"
[[mods]]
modId="feature"
version="1.0.0"
[[dependencies.feature]]
modId="minecraft"
mandatory=true
versionRange="[1.20.1,1.21)"
side="BOTH"
[[dependencies.feature]]
modId="optional_library"
mandatory=false
versionRange="[2,)"
side="CLIENT"
"#,
    )
    .unwrap();
    zip.finish().unwrap();
    let mods = metadata::read(&path, "forge", &DownloadControl::default()).unwrap();
    let candidate = solver::Candidate {
        path: "mods/forge.jar".into(),
        pack: true,
        mods,
    };
    let mut instance = Instance::new("Forge".into(), "1.20.1".into());
    instance.loader = Some("forge".into());
    instance.loader_version = Some("47.3.12".into());
    assert!(solver::solve(&[candidate], &instance, &instance, 17).is_ok());
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file(
        "META-INF/mods.toml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"invalid = true").unwrap();
    zip.finish().unwrap();
    assert!(metadata::read(&path, "forge", &DownloadControl::default()).is_err());
}

#[test]
fn nested_optional_modules_are_not_forced_but_required_modules_check_their_dependencies() {
    let temp = tempfile::tempdir().unwrap();
    jar(
        temp.path(),
        "nested.jar",
        "native_module",
        "1",
        serde_json::json!({"java":">=22"}),
    );
    let embedded = fs::read(temp.path().join("mods/nested.jar")).unwrap();
    let path = temp.path().join("outer.jar");
    for required in [false, true] {
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let deps = if required {
            serde_json::json!({"native_module":"*"})
        } else {
            serde_json::json!({})
        };
        zip.write_all(serde_json::to_string(&serde_json::json!({"schemaVersion":1,"id":"outer","version":"1","depends":deps,"jars":[{"file":"nested/native.jar"}]})).unwrap().as_bytes()).unwrap();
        zip.start_file(
            "nested/native.jar",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&embedded).unwrap();
        zip.finish().unwrap();
        let mods = metadata::read(&path, "fabric", &DownloadControl::default()).unwrap();
        let mut base = Instance::new("Base".into(), "1.21.1".into());
        base.loader = Some("fabric".into());
        base.loader_version = Some("0.16.10".into());
        let candidate = solver::Candidate {
            path: "mods/outer.jar".into(),
            pack: true,
            mods,
        };
        assert_eq!(
            solver::solve(&[candidate], &base, &base, 21).is_ok(),
            !required
        );
    }
}

#[test]
fn hundreds_of_duplicates_use_one_assignment_trail_and_propagate_library_constraints() {
    let mut candidates = vec![];
    for pack in [false, true] {
        for index in 0..200 {
            let dependencies = if index == 199 {
                vec![metadata::Dependency {
                    id: "mod0000".into(),
                    range: ranges::Range {
                        alternatives: vec![">=2".into()],
                        maven: false,
                    },
                    optional: false,
                    incompatible: false,
                }]
            } else {
                vec![]
            };
            candidates.push(solver::Candidate {
                path: format!("mods/{index}-{pack}.jar"),
                pack,
                mods: vec![metadata::Mod {
                    root: true,
                    id: format!("mod{index:04}"),
                    version: if pack { "2" } else { "1" }.into(),
                    dependencies,
                    provides: vec![],
                }],
            });
        }
    }
    let mut base = Instance::new("Base".into(), "1.21.1".into());
    base.loader = Some("fabric".into());
    base.loader_version = Some("0.16.10".into());
    let solution = solver::solve(&candidates, &base, &base, 21).unwrap();
    assert_eq!(solution.selected.len(), 200);
    assert!(solution.selected.contains(&200));
    assert!(!solution.selected.contains(&0));
    assert!(solution.selected.contains(&1));
}

#[test]
fn fabric_overrides_use_replace_precedence_and_the_reviewed_destination_rules() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(
        &root,
        "feature.jar",
        "feature",
        "1",
        serde_json::json!({"missing":"*"}),
    );
    let rules = serde_json::json!({"version":1,"overrides":{"feature":{"depends":{},"+depends":{"ignored":"*"},"-depends":{"missing":"*"}}}});
    for directory in [&root, &source] {
        fs::create_dir_all(directory.join("config")).unwrap();
    }
    fs::write(
        root.join("config/fabric_loader_dependencies.json"),
        serde_json::to_vec(&rules).unwrap(),
    )
    .unwrap();
    fs::write(
        source.join("config/fabric_loader_dependencies.json"),
        br#"{"version":1,"overrides":{"feature":{"+depends":{"break_this":"*"}}}}"#,
    )
    .unwrap();
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    assert_eq!(
        plan.review.as_ref().unwrap().kept_files,
        ["config/fabric_loader_dependencies.json"]
    );
    plan.apply(&store, &DownloadControl::default()).unwrap();
    let effective: serde_json::Value = serde_json::from_slice(
        &fs::read(root.join("config/fabric_loader_dependencies.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(effective, rules);
}

#[test]
fn builtin_overrides_enforce_loader_self_requirements_and_game_dependencies() {
    let mut base = Instance::new("Base".into(), "1.21.4".into());
    base.loader = Some("fabric".into());
    base.loader_version = Some("0.16.10".into());
    let mut pack = base.clone();
    pack.loader_version = Some("0.19.3".into());
    let overrides = serde_json::json!({"version":1,"overrides":{"fabricloader":{"+depends":{"fabricloader":">=0.19.3"}},"minecraft":{"+depends":{"library":">=2"}}}});
    let candidates: Vec<_> = [false, true]
        .into_iter()
        .map(|pack| solver::Candidate {
            path: format!("mods/lib-{pack}.jar"),
            pack,
            mods: vec![metadata::Mod {
                root: true,
                id: "library".into(),
                version: if pack { "2" } else { "1" }.into(),
                dependencies: vec![],
                provides: vec![],
            }],
        })
        .collect();
    let solution =
        solver::solve_with_overrides(&candidates, &base, &pack, 21, Some(&overrides)).unwrap();
    assert_eq!(solution.loader_version.as_deref(), Some("0.19.3"));
    assert_eq!(solution.selected, BTreeSet::from([1]));
    let conflict =
        serde_json::json!({"version":1,"overrides":{"minecraft":{"+breaks":{"library":"*"}}}});
    assert!(solver::solve_with_overrides(&candidates, &base, &pack, 21, Some(&conflict)).is_err());
}

fn raw_jar(path: &Path, entries: &[(&str, &[u8])]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn server_only_and_unreadable_mods_are_added_and_caches_and_disabled_copies_are_respected() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    raw_jar(
        &source.join("mods/voxy.jar"),
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"voxy","version":"0.2.20","environment":"server"}"#,
        )],
    );
    raw_jar(
        &source.join("mods/odd.jar"),
        &[("readme.txt", b"no metadata")],
    );
    jar(&source, "same.jar", "same", "1", serde_json::json!({}));
    jar(&root, "same-local.jar", "same", "1", serde_json::json!({}));
    jar(&source, "off.jar", "off", "2", serde_json::json!({}));
    jar(&root, "off.jar.disabled", "off", "1", serde_json::json!({}));
    fs::create_dir_all(source.join("config/.puzzle_cache")).unwrap();
    fs::write(source.join("config/.puzzle_cache/logo.png"), "cache").unwrap();
    fs::write(source.join("config/new.json"), "pack").unwrap();
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty(), "{:?}", plan.errors);
    let review = plan.review.as_ref().unwrap();
    let find = |path: &str| review.mods.iter().find(|m| m.pack.path == path).unwrap();
    let voxy = find("mods/voxy.jar");
    assert!(voxy.server_only && !voxy.unchecked);
    assert!(matches!(voxy.status, ModStatus::New));
    let odd = find("mods/odd.jar");
    assert!(odd.unchecked && matches!(odd.status, ModStatus::New));
    assert!(matches!(
        find("mods/same.jar").status,
        ModStatus::Installed { disabled: false }
    ));
    assert!(matches!(
        find("mods/off.jar").status,
        ModStatus::Installed { disabled: true }
    ));
    assert_eq!(review.added_files, ["config/new.json"]);
    plan.apply(&store, &DownloadControl::default()).unwrap();
    assert!(root.join("mods/voxy.jar").exists() && root.join("mods/odd.jar").exists());
    assert!(!root.join("mods/same.jar").exists() && !root.join("mods/off.jar").exists());
    assert!(!root.join("config/.puzzle_cache").exists());
}

#[test]
fn neoforge_metadata_reads_types_and_jarjar_mods_and_skips_plain_libraries() {
    let temp = tempfile::tempdir().unwrap();
    let inner = temp.path().join("inner.jar");
    raw_jar(
        &inner,
        &[(
            "META-INF/neoforge.mods.toml",
            b"modLoader=\"javafml\"\nloaderVersion=\"[4,)\"\n[[mods]]\nmodId=\"bundled\"\nversion=\"2.0\"\n",
        )],
    );
    let library = temp.path().join("library.jar");
    raw_jar(&library, &[("com/example/Lib.class", b"\xca\xfe")]);
    let path = temp.path().join("neo.jar");
    raw_jar(
        &path,
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"modLoader="javafml"
loaderVersion="[4,)"
[[mods]]
modId="feature"
version="1.0.0"
[[dependencies.feature]]
modId="neoforge"
type="required"
versionRange="[21.1.0,)"
[[dependencies.feature]]
modId="extra"
type="optional"
versionRange="[1,)"
[[dependencies.feature]]
modId="enemy"
type="incompatible"
versionRange="[1,)"
[[dependencies.feature]]
modId="maybe"
type="required"
versionRange="[1,)"
side="SERVER"
"#,
            ),
            (
                "META-INF/jarjar/metadata.json",
                br#"{"jars":[{"path":"META-INF/jarjar/inner.jar"},{"path":"META-INF/jarjar/library.jar"}]}"#,
            ),
            ("META-INF/jarjar/inner.jar", &fs::read(&inner).unwrap()),
            ("META-INF/jarjar/library.jar", &fs::read(&library).unwrap()),
        ],
    );
    let mods = metadata::read(&path, "neoforge", &DownloadControl::default()).unwrap();
    assert_eq!(
        mods.iter()
            .map(|m| (m.id.as_str(), m.root))
            .collect::<Vec<_>>(),
        [("feature", true), ("bundled", false)]
    );
    let deps = &mods[0].dependencies;
    assert_eq!(
        deps.iter()
            .map(|d| (d.id.as_str(), d.optional, d.incompatible))
            .collect::<Vec<_>>(),
        [
            ("neoforge", false, false),
            ("extra", true, false),
            ("enemy", false, true)
        ]
    );
    let mut instance = Instance::new("Neo".into(), "1.21.1".into());
    instance.loader = Some("neoforge".into());
    instance.loader_version = Some("21.1.77".into());
    let candidate = solver::Candidate {
        path: "mods/neo.jar".into(),
        pack: true,
        mods,
    };
    assert!(solver::solve(std::slice::from_ref(&candidate), &instance, &instance, 21).is_ok());
    instance.loader_version = Some("21.0.5".into());
    assert!(matches!(
        solver::solve(&[candidate], &instance, &instance, 21),
        Err(solver::Issue::Requires { id, .. }) if id == "neoforge"
    ));
}

#[test]
fn a_skipped_new_mod_is_not_added() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar(&source, "wanted.jar", "wanted", "1", serde_json::json!({}));
    jar(
        &source,
        "unwanted.jar",
        "unwanted",
        "1",
        serde_json::json!({}),
    );
    let mut plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    let index = plan
        .review
        .as_ref()
        .unwrap()
        .mods
        .iter()
        .position(|m| m.pack.path == "mods/unwanted.jar")
        .unwrap();
    plan.skip(index, true);
    plan.apply(&store, &DownloadControl::default()).unwrap();
    assert!(root.join("mods/wanted.jar").exists());
    assert!(!root.join("mods/unwanted.jar").exists());
}

/// A Fabric JAR with any fabric.mod.json fields (`breaks`, `depends`…).
fn jar_with(root: &Path, name: &str, metadata: serde_json::Value) {
    fs::create_dir_all(root.join("mods")).unwrap();
    let file = fs::File::create(root.join("mods").join(name)).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(serde_json::to_string(&metadata).unwrap().as_bytes())
        .unwrap();
    zip.finish().unwrap();
}
fn item(review: &Review, path: &str) -> usize {
    review
        .mods
        .iter()
        .position(|m| m.pack.path == path)
        .unwrap()
}

#[test]
fn build_metadata_never_counts_as_a_wildcard() {
    let range = ranges::Range {
        alternatives: vec![">=2.3.0+26.2.x".into()],
        maven: false,
    };
    assert!(range.matches("2.3.1+26.2.x").unwrap());
    assert!(!range.matches("2.2.0+26.2").unwrap());
}

#[test]
fn every_conflict_is_listed_with_fixes_that_were_checked() {
    // Like Sodium 0.9.2 in the instance, which breaks the pack's Iris 1.11.2, while the
    // pack brings Sodium 0.9.1. An old instance mod breaks the shader mod too.
    let (_temp, store, base, workspace, incoming) = fixture();
    let root = store.directory(&base.name).unwrap();
    let source = workspace.store.directory(&incoming.name).unwrap();
    jar_with(
        &root,
        "renderer-0.9.2.jar",
        serde_json::json!({"schemaVersion":1,"id":"renderer","version":"0.9.2","breaks":{"shader":"<=1.11.2"}}),
    );
    jar_with(
        &root,
        "old.jar",
        serde_json::json!({"schemaVersion":1,"id":"old","version":"1","breaks":{"shader":"*"}}),
    );
    jar_with(
        &source,
        "renderer-0.9.1.jar",
        serde_json::json!({"schemaVersion":1,"id":"renderer","version":"0.9.1"}),
    );
    jar_with(
        &source,
        "shader-1.11.2.jar",
        serde_json::json!({"schemaVersion":1,"id":"shader","version":"1.11.2","depends":{"renderer":"*"}}),
    );
    jar_with(
        &source,
        "needs.jar",
        serde_json::json!({"schemaVersion":1,"id":"needs","version":"1","depends":{"old":">=2","absent":"*"}}),
    );
    let mut plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    let review = plan.review.as_ref().unwrap();
    assert!(review.issue.is_some());
    let kinds: Vec<&str> = review
        .conflicts
        .iter()
        .map(|c| match c {
            Conflict::Breaks { by, .. } => by.id.as_str(),
            Conflict::Version { id, .. } => id.as_str(),
            Conflict::Missing { id, .. } => id.as_str(),
            Conflict::Duplicate { id, .. } => id.as_str(),
        })
        .collect();
    assert_eq!(kinds.len(), 4, "{:?}", review.conflicts);
    for wanted in ["renderer", "old", "absent"] {
        assert!(kinds.contains(&wanted), "{wanted} in {kinds:?}");
    }
    // Names come from the JARs; Minecraft, Java and the loader keep their id.
    let breaks = review
        .conflicts
        .iter()
        .position(|c| matches!(c, Conflict::Breaks { by, .. } if by.id == "renderer"))
        .unwrap();
    let shader = item(review, "mods/shader-1.11.2.jar");
    let renderer = item(review, "mods/renderer-0.9.1.jar");
    assert!(review.fixes[breaks].contains(&Fix::Choose {
        item: renderer,
        pack: true
    }));
    assert!(review.fixes[breaks].contains(&Fix::Skip { item: shader }));
    // Turning the old mod off removes its conflicts; nothing is deleted.
    let old = review
        .conflicts
        .iter()
        .position(|c| matches!(c, Conflict::Breaks { by, .. } if by.id == "old"))
        .unwrap();
    let disable = review.fixes[old]
        .iter()
        .find(|fix| matches!(fix, Fix::Disable { .. }))
        .cloned()
        .expect("disable the old mod");
    plan.fix(&disable);
    plan.fix(&Fix::Choose {
        item: renderer,
        pack: true,
    });
    plan.fix(&Fix::Skip {
        item: item(plan.review.as_ref().unwrap(), "mods/needs.jar"),
    });
    let review = plan.review.as_ref().unwrap();
    assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
    assert!(review.issue.is_none(), "{:?}", review.issue);
    assert_eq!(review.disabled().len(), 1);
    plan.apply(&store, &DownloadControl::default()).unwrap();
    assert!(root.join("mods/old.jar.disabled").exists());
    assert!(!root.join("mods/old.jar").exists());
    assert!(root.join("mods/shader-1.11.2.jar").exists());
    assert!(root.join("mods/renderer-0.9.1.jar").exists());
    assert!(!root.join("mods/renderer-0.9.2.jar").exists());
}

#[test]
fn a_newer_loader_requirement_is_searchable_and_a_picked_loader_clears_it() {
    let (_temp, store, base, workspace, incoming) = fixture();
    let source = workspace.store.directory(&incoming.name).unwrap();
    let _ = store.directory(&base.name).unwrap();
    jar_with(
        &source,
        "modern.jar",
        serde_json::json!({"schemaVersion":1,"id":"modern","version":"1","depends":{"fabricloader":">=0.17"}}),
    );
    let mut plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    let review = plan.review.as_ref().unwrap();
    assert!(matches!(
        &review.conflicts[..],
        [Conflict::Version { id, found, .. }] if id == "fabricloader" && found.candidate.is_none()
    ));
    // Leaving the mod out is a local fix; the loader itself is looked up online.
    assert_eq!(review.fixes[0], [Fix::Skip { item: 0 }]);
    assert!(plan.version_search(0).is_some());
    plan.review.as_mut().unwrap().loader_override = Some("0.17.2".into());
    plan.refresh();
    let review = plan.review.as_ref().unwrap();
    assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
    assert_eq!(
        review.loader,
        Some(("0.16.10".to_owned(), "0.17.2".to_owned()))
    );
    plan.remove_loader_override();
    assert_eq!(plan.review.as_ref().unwrap().conflicts.len(), 1);
}
