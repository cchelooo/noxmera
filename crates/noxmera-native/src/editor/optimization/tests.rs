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
        blocked_by: None,
    }
}

#[test]
fn general_recommendations_survive_declining_and_hardware_changes_priorities() {
    let general = Priorities::from_hardware(HardwareChoice::General.detected());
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
    hardware.gpus.push("Intel HD Graphics 4000".into());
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
    assert!(matches!(
        renderer.status(&installed, &priorities),
        Some(Status::Conflict("OptiFine_1.20.1_HD.jar"))
    ));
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
    assert!(vulkan.candidate.applies_to(&compatibility, Some("0.18.0")));
    assert!(!vulkan.candidate.applies_to(&compatibility, Some("0.17.9")));
    assert!(
        !vulkan
            .candidate
            .applies_to(&compatibility, Some("0.18.0-beta.1"))
    );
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
    };
    let mut files = [
        planned("SfMw2IZN", "acRsteF6", false),
        planned(SODIUM_PROJECT, "bAZQdGpg", true),
    ];
    assert!(!valid_nvidium_plan(&files, None));
    files[0].choice.version = "8mVK1zbk".into();
    assert!(valid_nvidium_plan(&files, None));
    assert!(!valid_nvidium_plan(&files, Some("existing.jar")));
    files[1].installed = Some(noxmera_core::mods::ExistingFile {
        file_name: "existing.jar".into(),
        sha1: String::new(),
        size: 0,
    });
    assert!(valid_nvidium_plan(&files, Some("existing.jar")));
}

#[gpui::test]
fn declining_hardware_keeps_the_general_download_available(cx: &mut gpui::TestAppContext) {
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
            unavailable: false,
        });
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    let decline = visual
        .debug_bounds("optimization-hardware-general")
        .unwrap();
    visual.simulate_click(decline.center(), Default::default());
    cx.run_until_parked();

    assert!(
        view.read_with(cx, |this, _| matches!(
            this.optimization.hardware,
            HardwareChoice::General
        ))
        .unwrap()
    );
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
