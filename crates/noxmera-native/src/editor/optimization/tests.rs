use super::*;

fn suggestion(id: &str) -> Suggestion {
    Suggestion {
        candidate: *CANDIDATES
            .iter()
            .find(|candidate| candidate.id == id)
            .unwrap(),
        release: Some(Release {
            id: "version".into(),
            project: "project".into(),
            name: "release".into(),
            channel: "release".into(),
            published: String::new(),
            game_versions: Vec::new(),
            loaders: Vec::new(),
            file: None,
            required: Vec::new(),
            incompatible: Vec::new(),
        }),
        update: None,
        blocked_by: None,
    }
}

#[test]
fn general_recommendations_work_without_hardware_and_hardware_changes_priorities() {
    let general = Priorities::from_hardware(Optimization::default().detected());
    let memory = suggestion("ferritecore");
    let renderer = suggestion("sodium");
    let installed = Vec::new();
    assert!(matches!(
        memory.status(&installed, &general),
        Some(Status::Available(_))
    ));
    assert!(renderer.status(&installed, &general).is_none());

    let mut hardware = Hardware {
        cores: Some(4),
        gpus: vec!["NVIDIA GeForce RTX 4060".into()],
        memory_bytes: Some(8 << 30),
        ..Default::default()
    };
    let tailored = Priorities::from_hardware(Some(&hardware));
    assert!(tailored.rank(Benefit::Memory) < tailored.rank(Benefit::Draw));
    assert!(tailored.rank(Benefit::Ticks) < tailored.rank(Benefit::Draw));
    assert!(matches!(
        renderer.status(&installed, &tailored),
        Some(Status::Available(_))
    ));
    // Integrated chips and virtual displays next to the card do not decide.
    for other in ["AMD Radeon(TM) Graphics", "Parsec Virtual Display Adapter"] {
        hardware.gpus.push(other.into());
        assert!(
            Priorities::from_hardware(Some(&hardware)).renderer,
            "{other}"
        );
    }
    hardware.gpus.push("NVIDIA GeForce 7300 GT".into());
    assert!(!Priorities::from_hardware(Some(&hardware)).renderer);
    hardware.gpus = vec!["Intel(R) HD Graphics 3000".into()];
    assert!(!Priorities::from_hardware(Some(&hardware)).renderer);
}

#[test]
fn existing_versions_and_conflicting_renderers_never_get_an_install_action() {
    let renderer = suggestion("sodium");
    let priorities = Priorities {
        renderer: true,
        ..Default::default()
    };
    let installed = vec![("renamed.jar.disabled".into(), vec!["sodium".into()])];
    assert!(matches!(
        renderer.status(&installed, &priorities),
        Some(Status::Installed("renamed.jar.disabled"))
    ));
    let installed = vec![("OptiFine_1.20.1_HD.jar".into(), Vec::new())];
    let Some(Status::Rival(files, _)) = renderer.status(&installed, &priorities) else {
        panic!("OptiFine can be disabled to use Sodium");
    };
    assert_eq!(files, ["OptiFine_1.20.1_HD.jar"]);
    // Without a recognized graphics adapter nothing offers to take OptiFine out.
    assert!(matches!(
        renderer.status(&installed, &Priorities::default()),
        Some(Status::Conflict("OptiFine_1.20.1_HD.jar"))
    ));
    // A maintained renderer is never swapped for another one, nor beside OptiFine.
    for working in ["embeddium", "vulkanmod"] {
        let installed = vec![
            ("OptiFine_1.20.1_HD.jar".into(), Vec::new()),
            (format!("{working}.jar"), vec![working.into()]),
        ];
        assert!(matches!(
            renderer.status(&installed, &priorities),
            Some(Status::Conflict(_))
        ));
    }
    assert!(!identifies(
        "sodium-extra.jar",
        &["sodium-extra".into()],
        "sodium"
    ));
}

#[test]
fn optimize_includes_regular_mods_and_keeps_graphics_tests_separate() {
    for id in ["moreculling", "dynamic_fps"] {
        assert!(suggestion(id).candidate.in_batch(), "{id}");
    }
    for id in ["nvidium", "vulkanmod"] {
        assert!(!suggestion(id).candidate.in_batch(), "{id}");
    }
    let vulkan = suggestion("vulkanmod");
    let compatibility = Compatibility {
        minecraft: "1.21.1".into(),
        loader: "fabric".into(),
        kind: noxmera_core::content::ContentKind::Mod,
    };
    // Any Fabric version: Modrinth says which have a build.
    assert!(vulkan.candidate.applies_to(&compatibility, Some("0.17.9")));
    let forge = Compatibility {
        loader: "forge".into(),
        ..compatibility.clone()
    };
    assert!(!vulkan.candidate.applies_to(&forge, Some("0.17.9")));
    let other_mod = vec![("renamed.jar".into(), vec!["iris".into()])];
    assert!(matches!(
        vulkan.status(&other_mod, &Priorities::default()),
        Some(Status::Conflict(_))
    ));
    let vulkan_installed = vec![("renamed.jar".into(), vec!["vulkanmod".into()])];
    assert!(matches!(
        suggestion("sodium").status(&vulkan_installed, &Priorities::default()),
        Some(Status::Conflict(_))
    ));
}

#[test]
fn more_culling_preserves_sodium_and_excludes_old_fabric_api() {
    assert!(matches!(
        MoreCullingSetup::for_versions(Some("0.9.3+mc26.3"), Some(("api.jar", "0.166.2+26.3"))),
        MoreCullingSetup::Latest
    ));
    for sodium in ["0.9.2+mc26.3", "0.9.3-beta.1+mc26.3"] {
        assert!(matches!(
            MoreCullingSetup::for_versions(Some(sodium), None),
            MoreCullingSetup::OlderSodium
        ));
    }
    assert!(matches!(
        MoreCullingSetup::for_versions(Some("0.9.3-beta.2+mc26.3"), None),
        MoreCullingSetup::Latest
    ));
    let MoreCullingSetup::Blocked(file) =
        MoreCullingSetup::for_versions(None, Some(("renamed.jar", "0.145.2+26.3")))
    else {
        panic!("Both audited More Culling versions conflict with this Fabric API");
    };
    let mut row = suggestion("moreculling");
    row.release = None;
    row.blocked_by = Some(file);
    assert!(matches!(
        row.status(&Vec::new(), &Priorities::default()),
        Some(Status::Conflict("renamed.jar"))
    ));
}

#[test]
fn nvidium_requires_opt_in_and_exact_sodium_pair_without_replacing_installed_file() {
    let nvidium = suggestion("nvidium");
    let empty = Vec::new();
    let mut hardware = Hardware {
        gpus: vec!["Intel Arc".into(), "NVIDIA GeForce GTX 1080".into()],
        ..Default::default()
    };
    assert!(nvidium.status(&empty, &Priorities::default()).is_none());
    assert!(
        nvidium
            .status(&empty, &Priorities::from_hardware(Some(&hardware)))
            .is_none()
    );
    hardware.gpus[1] = "NVIDIA GeForce RTX 4060 Laptop GPU".into();
    assert!(matches!(
        nvidium.status(&empty, &Priorities::from_hardware(Some(&hardware))),
        Some(Status::Available(_))
    ));

    let planned = |project: &str, version: &str, dependency| mod_catalog::PlannedMod {
        choice: ChosenMod {
            provider: Provider::Modrinth,
            project: project.into(),
            version: version.into(),
            title: project.into(),
            icon: None,
        },
        version_name: String::new(),
        dependency,
        file: mod_catalog::DownloadFile {
            name: String::new(),
            url: String::new(),
            sha1: String::new(),
            size: 0,
        },
        required: Vec::new(),
        installed: None,
        replaces: vec![],
    };
    let pin = |project: &str, version: &str| mod_catalog::Dependency {
        project: Some(project.into()),
        version: Some(version.into()),
    };
    let mut build = nvidium.release.clone().unwrap();
    build.id = "8mVK1zbk".into();
    build.required = vec![pin(SODIUM_PROJECT, "bAZQdGpg")];
    assert_eq!(pinned_sodium(&build), Some("bAZQdGpg"));
    let mut files = [
        planned("SfMw2IZN", "acRsteF6", false),
        planned(SODIUM_PROJECT, "bAZQdGpg", true),
    ];
    assert!(!valid_nvidium_plan(&files, &build, None));
    files[0].choice.version = "8mVK1zbk".into();
    assert!(valid_nvidium_plan(&files, &build, None));
    assert!(!valid_nvidium_plan(&files, &build, Some("existing.jar")));
    files[1].installed = Some(noxmera_core::mods::ExistingFile {
        file_name: "existing.jar".into(),
        sha1: String::new(),
        size: 0,
    });
    assert!(valid_nvidium_plan(&files, &build, Some("existing.jar")));
    // A build that pins another Sodium than the plan's, or nothing, or needs more.
    build.required = vec![pin(SODIUM_PROJECT, "tFcTKXDx")];
    assert!(!valid_nvidium_plan(&files, &build, None));
    build.required = Vec::new();
    assert_eq!(pinned_sodium(&build), None);
    build.required = vec![pin(SODIUM_PROJECT, "bAZQdGpg"), pin("P7dR8mSH", "x")];
    assert_eq!(pinned_sodium(&build), None);
}

#[gpui::test]
fn the_page_reads_hardware_by_itself_and_offers_downloads_without_asking(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    let view = super::super::tests::fixture(cx, root.path(), Some("fabric"));
    let icon = Arc::new(RenderImage::new([image::Frame::new(
        image::RgbaImage::new(36, 36),
    )]));
    cx.run_until_parked();
    view.update(cx, |this, _, cx| {
        this.section = super::super::Section::Settings;
        this.settings_page = super::super::SettingsPage::Optimization;
        this.optimization
            .icons
            .insert("project".into(), icon.clone());
        this.optimization.suggestions = Some(Suggestions {
            installed: Vec::new(),
            rows: vec![suggestion("ferritecore")],
            ..Default::default()
        });
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    // Nothing can be installed before the hardware decides the order.
    assert!(
        gpui::VisualTestContext::from_window(view.into(), cx)
            .debug_bounds("optimization-download-ferritecore")
            .is_none()
    );
    view.update(cx, |this, _, cx| this.inspect_hardware(cx))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.optimization.hardware.is_some());
        assert!(!this.busy);
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let download = gpui::VisualTestContext::from_window(view.into(), cx)
        .debug_bounds("optimization-download-ferritecore")
        .unwrap();
    assert!(download.left() >= gpui::px(0.) && download.right() <= gpui::px(720.));
    cx.update_window(view.into(), |_, window, _| {
        assert!(window.has_image_atlas_entry(&icon));
    })
    .unwrap();
    view.update(cx, |this, _, cx| this.optimization.hide(cx))
        .unwrap();
    cx.run_until_parked();
    // GPUI keeps a tile painted in the last frame until a frame without it.
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.update_window(view.into(), |_, window, _| {
        assert!(!window.has_image_atlas_entry(&icon));
    })
    .unwrap();
}

#[test]
fn a_review_takes_only_its_rows_and_says_what_leaves() {
    let newer = |id: &str, release: &str| {
        let mut row = suggestion(id);
        let mut update = row.release.clone().unwrap();
        update.id = release.into();
        update.project = id.into();
        row.update = Some(update);
        row
    };
    let mut sodium = suggestion("sodium");
    sodium.release.as_mut().unwrap().project = "sodium".into();
    let suggestions = Suggestions {
        installed: vec![
            ("OptiFine.jar".into(), vec!["optifine".into()]),
            ("ferrite-1.jar".into(), vec!["ferritecore".into()]),
            ("lithium-1.jar".into(), vec!["lithium".into()]),
            ("fps-1.jar.disabled".into(), vec!["dynamic_fps".into()]),
        ],
        rows: vec![
            newer("ferritecore", "f2"),
            newer("lithium", "l2"),
            newer("dynamic_fps", "d2"),
            suggestion("entityculling"),
            sodium,
        ],
        ..Default::default()
    };
    let priorities = Priorities {
        renderer: true,
        ..Default::default()
    };
    let versions = |review: Review| {
        let (choices, leaving) = review.collect(&suggestions, &priorities);
        let titles: Vec<_> = choices.into_iter().map(|choice| choice.title).collect();
        (titles, leaving)
    };
    let (titles, leaving) = versions(Review::Missing);
    assert_eq!(titles, ["Entity Culling"]);
    assert!(leaving.is_empty());
    let (titles, leaving) = versions(Review::Updates);
    assert_eq!(titles, ["FerriteCore", "Lithium"]);
    assert_eq!(leaving.replaced, ["ferrite-1.jar", "lithium-1.jar"]);
    assert!(leaving.disabled.is_empty());
    let (titles, leaving) = versions(Review::One("sodium"));
    assert_eq!(titles, ["Sodium"]);
    assert_eq!(leaving.disabled, ["OptiFine.jar"]);
    // A mod the player disabled is not brought back by an update.
    assert!(versions(Review::One("dynamic_fps")).0.is_empty());
}

#[gpui::test]
fn the_last_change_can_be_undone_and_the_instance_copied(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let view = super::super::tests::fixture(cx, root.path(), Some("fabric"));
    cx.run_until_parked();
    let instance = root.path().join("instances/Fixture");
    let change = instance.join(".noxmera-optimization/1");
    std::fs::create_dir_all(change.join("files")).unwrap();
    std::fs::create_dir_all(instance.join("mods")).unwrap();
    std::fs::write(instance.join("mods/rival.jar.disabled"), b"rival").unwrap();
    std::fs::write(
        change.join("change.json"),
        br#"{"schema":1,"added":[],"replaced":[],"disabled":["rival.jar"]}"#,
    )
    .unwrap();
    view.update(cx, |this, _, cx| {
        this.section = super::super::Section::Settings;
        this.settings_page = super::super::SettingsPage::Optimization;
        this.optimization.hardware = Some(Arc::new(Hardware::default()));
        this.optimization.suggestions = Some(Suggestions {
            change: Some(ModChange {
                id: 1,
                added: vec![],
                replaced: vec![],
                disabled: vec!["rival.jar".into()],
            }),
            ..Default::default()
        });
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    for id in ["optimization-undo", "optimization-duplicate"] {
        let bounds = visual.debug_bounds(id).unwrap();
        assert!(
            bounds.left() >= gpui::px(0.) && bounds.right() <= gpui::px(720.),
            "{id}"
        );
    }
    // Copy first: it must not carry the change record.
    view.update(cx, |this, _, cx| this.duplicate_for_testing(cx))
        .unwrap();
    cx.run_until_parked();
    let copy = root.path().join("instances/Fixture(2)");
    assert!(copy.join("mods/rival.jar.disabled").is_file());
    assert!(!copy.join(".noxmera-optimization").exists());
    view.update(cx, |this, _, _| {
        assert!(!this.busy && this.optimization.copying.is_none());
        // Keep the page from asking the network after the undo.
        this.editor.as_mut().unwrap().document.instance.loader = None;
    })
    .unwrap();
    view.update(cx, |this, _, cx| this.undo_optimization(1, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(instance.join("mods/rival.jar").is_file());
    assert!(!change.exists());
}

/// Real Modrinth: Nvidium pairs and VulkanMod builds are found per version, with no
/// list in the code. The expected IDs are from December 2026; newer builds may
/// change them.
#[test]
#[ignore = "queries Modrinth"]
fn live_nvidium_and_vulkan_mod_are_found_for_each_version() {
    let root = tempfile::tempdir().unwrap();
    let store = noxmera_core::InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mods = ModStore::new(store.clone(), "Live".into());
    let api = CatalogApi::new(store.paths());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let find = |id: &str, minecraft: &str| {
        let candidate = *CANDIDATES.iter().find(|c| c.id == id).unwrap();
        let compatibility = Compatibility {
            minecraft: minecraft.into(),
            loader: "fabric".into(),
            kind: noxmera_core::content::ContentKind::Mod,
        };
        runtime
            .block_on(optimization_release(
                candidate,
                &api,
                &compatibility,
                &mods,
                &Vec::new(),
                &MoreCullingSetup::Latest,
            ))
            .unwrap()
    };
    for (minecraft, found) in [
        ("26.3", true),
        ("26.2", true),
        ("26.1.2", true),
        // Its Sodium exists only for 26.1.2.
        ("26.1", false),
        ("1.20.1", false),
    ] {
        let release = find("nvidium", minecraft);
        eprintln!(
            "Nvidium {minecraft}: {:?}",
            release.as_ref().map(|r| (&r.name, pinned_sodium(r)))
        );
        assert_eq!(release.is_some(), found, "Nvidium {minecraft}");
    }
    for (minecraft, found) in [
        ("26.1.2", true),
        ("1.21.11", true),
        ("1.21.1", true),
        ("1.20.1", false),
    ] {
        let release = find("vulkanmod", minecraft);
        eprintln!(
            "VulkanMod {minecraft}: {:?}",
            release.as_ref().map(|r| &r.name)
        );
        assert_eq!(release.is_some(), found, "VulkanMod {minecraft}");
    }
}
