use super::*;
use noxmera_core::{Instance, LauncherPaths};

#[gpui::test]
fn merge_review_prefills_target_keeps_configuration_and_cancels_without_changes(
    cx: &mut gpui::TestAppContext,
) {
    let temporary = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temporary.path()));
    let mut base = Instance::new("Base".into(), "1.21.1".into());
    base.loader = Some("fabric".into());
    base.loader_version = Some("0.16.10".into());
    store.create(&base).unwrap();
    let root = store.directory("Base").unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::write(root.join("config/a.txt"), "original").unwrap();
    let workspace = Workspace::new(&store, "Base".into()).unwrap();
    let mut incoming = base.clone();
    incoming.name = "Incoming".into();
    workspace.store.create(&incoming).unwrap();
    let source = workspace.store.directory("Incoming").unwrap();
    std::fs::create_dir_all(source.join("config")).unwrap();
    std::fs::write(source.join("config/a.txt"), "pack").unwrap();
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert!(plan.errors.is_empty());
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(temporary.path()));
        crate::ui::input::init(cx);
    });
    let window = open_catalog(store, base, cx);
    cx.run_until_parked();
    let popup = window
        .update(cx, |browser, _, _| {
            browser.merge_window.expect("Separate merge window")
        })
        .unwrap();
    let mut parent = gpui::VisualTestContext::from_window(window.into(), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    assert!(parent.debug_bounds("pack-merge-panel").is_none());
    let mut visual = gpui::VisualTestContext::from_window(popup.into(), cx);
    cx.update_window(popup.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let card = visual.debug_bounds("merge-instance-0").unwrap();
    assert_eq!(card.size, gpui::size(px(140.), px(140.)));
    assert_eq!(
        visual.debug_bounds("merge-instance-icon-0").unwrap().size,
        gpui::size(px(72.), px(72.))
    );
    assert!(
        visual.debug_bounds("merge-instance-199").is_none(),
        "Only visible cards should render"
    );
    let incompatible = visual.debug_bounds("merge-instance-1").unwrap();
    visual.simulate_click(incompatible.center(), Default::default());
    window
        .update(cx, |browser, _, cx| {
            assert_eq!(
                browser.merge.as_ref().unwrap().target.as_deref(),
                Some("Base")
            );
            browser.merge.as_mut().unwrap().plan = Some(plan);
            browser.rebuild_merge_rows();
            cx.notify();
        })
        .unwrap();
    for language in [theme::Language::English, theme::Language::Spanish] {
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
        for width in [1100., 452.] {
            let height = if width < 500. { 480. } else { 700. };
            visual.simulate_resize(gpui::size(px(width), px(height)));
            for _ in 0..3 {
                cx.update_window(popup.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            assert!(visual.debug_bounds("pack-merge-panel").unwrap().size.height >= px(180.));
            for key in ["pack-merge-cancel", "pack-merge-apply"] {
                let bounds = visual.debug_bounds(key).unwrap();
                assert!(
                    bounds.left() >= px(0.) && bounds.right() <= px(width),
                    "{key}: {bounds:?}"
                );
                assert_eq!(bounds.size.height, px(32.));
                assert!(bounds.bottom() <= px(height), "{key}: {bounds:?}");
            }
        }
    }
    window
        .update(cx, |browser, _, _| {
            let session = browser.merge.as_ref().unwrap();
            let review = session.plan.as_ref().unwrap().review.as_ref().unwrap();
            assert_eq!(review.kept_files, ["config/a.txt"]);
            assert!(browser.merge_window.is_some());
        })
        .unwrap();
    popup
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |browser, _, _| assert!(browser.merge.is_none()))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("config/a.txt")).unwrap(),
        "original"
    );
}

fn open_catalog(
    store: InstanceStore,
    base: noxmera_core::Instance,
    cx: &mut gpui::TestAppContext,
) -> gpui::WindowHandle<ModBrowser> {
    cx.open_window(gpui::size(px(1100.), px(700.)), move |window, cx| {
        let mut browser = ModBrowser::new_catalog(
            store,
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            Provider::Modrinth,
            window,
            cx,
        );
        browser.operation = None;
        browser.loading = false;
        browser.filters.task = None;
        browser.filters.loading = false;
        browser.filters.category_task = None;
        browser.filters.loading_categories = false;
        let mut explorer = Explorer::with_fixture_instance(base.clone(), cx);
        let mut other = base.clone();
        other.name = "Incompatible".into();
        other.loader = Some("forge".into());
        explorer.instances.push(other);
        for index in 0..200 {
            let mut instance = base.clone();
            instance.name = format!("Copy {index}");
            explorer.instances.push(instance);
        }
        explorer.kind = BrowseType::Modpack;
        browser.explorer = Some(explorer);
        browser.selected = Some(Project {
            id: "pack".into(),
            title: "Pack".into(),
            summary: String::new(),
            author: String::new(),
            icon: None,
            url: String::new(),
            ..Default::default()
        });
        browser.description = Some(Description {
            blocks: vec![],
            truncated: false,
            versions: Arc::from([Release {
                id: "version".into(),
                project: "pack".into(),
                name: "Release".into(),
                channel: "release".into(),
                published: String::new(),
                game_versions: vec!["1.21.1".into()],
                loaders: vec!["fabric".into()],
                file: Some(mod_catalog::DownloadFile {
                    name: "pack.mrpack".into(),
                    url: "https://cdn.modrinth.com/pack.mrpack".into(),
                    size: 1,
                    sha1: "0".repeat(40),
                }),
                required: vec![],
                incompatible: vec![],
            }]),
        });
        browser.version = Some("version".into());
        browser.open_merge(cx);
        assert_eq!(
            browser.merge.as_ref().unwrap().target.as_deref(),
            Some("Base")
        );
        browser
    })
}

fn fabric_jar(path: &std::path::Path, id: &str, version: &str) {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    write!(
        zip,
        r#"{{"schemaVersion":1,"id":"{id}","name":"{id} mod","version":"{version}"}}"#
    )
    .unwrap();
    zip.finish().unwrap();
}

#[gpui::test]
fn merge_review_groups_mods_and_lets_the_user_pick_a_version(cx: &mut gpui::TestAppContext) {
    let temporary = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temporary.path()));
    let mut base = Instance::new("Base".into(), "1.21.1".into());
    base.loader = Some("fabric".into());
    base.loader_version = Some("0.16.10".into());
    store.create(&base).unwrap();
    let root = store.directory("Base").unwrap();
    fabric_jar(&root.join("mods/sodium-0.5.jar"), "sodium", "0.5.0");
    fabric_jar(&root.join("mods/lithium.jar"), "lithium", "1.0");
    let workspace = Workspace::new(&store, "Base".into()).unwrap();
    let mut incoming = base.clone();
    incoming.name = "Incoming".into();
    workspace.store.create(&incoming).unwrap();
    let source = workspace.store.directory("Incoming").unwrap();
    fabric_jar(&source.join("mods/sodium-0.6.jar"), "sodium", "0.6.0");
    fabric_jar(&source.join("mods/lithium.jar"), "lithium", "1.0");
    for index in 0..30 {
        fabric_jar(
            &source.join(format!("mods/extra-{index:02}.jar")),
            &format!("extra{index:02}"),
            "1.0",
        );
    }
    std::fs::create_dir_all(source.join("config")).unwrap();
    std::fs::write(source.join("config/extra.json"), "pack").unwrap();
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(temporary.path()));
        crate::ui::input::init(cx);
    });
    let window = open_catalog(store, base, cx);
    cx.run_until_parked();
    let popup = window
        .update(cx, |browser, _, cx| {
            browser.merge.as_mut().unwrap().plan = Some(plan);
            browser.rebuild_merge_rows();
            cx.notify();
            browser.merge_window.expect("Separate merge window")
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(popup.into(), cx);
    let draw = |cx: &mut gpui::TestAppContext| {
        for _ in 0..2 {
            cx.update_window(popup.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    };
    visual.simulate_resize(gpui::size(px(820.), px(620.)));
    draw(cx);
    // The choice is first, the 30 new mods follow, lithium stays folded under installed.
    let rows = window
        .update(cx, |browser, _, _| {
            browser.merge.as_ref().unwrap().rows.clone()
        })
        .unwrap();
    assert!(matches!(
        rows[0],
        review::Row::Section(review::Section::Choices)
    ));
    assert!(matches!(rows[1], review::Row::Mod(0)));
    assert!(matches!(
        rows[2],
        review::Row::Section(review::Section::New)
    ));
    let keep = visual.debug_bounds("pack-merge-keep-0").unwrap();
    let use_pack = visual.debug_bounds("pack-merge-use-0").unwrap();
    assert!(keep.right() <= use_pack.left() && use_pack.right() <= px(820.));
    assert_eq!(keep.size, use_pack.size);
    assert_eq!(keep.size.width, px(review::CHOICE_WIDTH));
    let add = visual.debug_bounds("pack-merge-add-1").unwrap();
    visual.simulate_click(add.center(), Default::default());
    draw(cx);
    window
        .update(cx, |browser, _, _| {
            let plan = browser.merge.as_ref().unwrap().plan.as_ref().unwrap();
            assert!(plan.review.as_ref().unwrap().mods[1].skip);
        })
        .unwrap();
    // The chosen side keeps its size when the choice changes.
    let before = visual.debug_bounds("pack-merge-use-0").unwrap();
    visual.simulate_click(use_pack.center(), Default::default());
    draw(cx);
    assert_eq!(visual.debug_bounds("pack-merge-use-0").unwrap(), before);
    window
        .update(cx, |browser, _, _| {
            let plan = browser.merge.as_ref().unwrap().plan.as_ref().unwrap();
            let review = plan.review.as_ref().unwrap();
            assert!(matches!(
                review.mods[0].status,
                mod_catalog::modpack::merge::ModStatus::Choice { use_pack: true, .. }
            ));
            assert!(review.issue.is_none());
        })
        .unwrap();
    // Folded sections open from their header.
    let folded = rows.len();
    let fold = rows
        .iter()
        .position(|row| matches!(row, review::Row::Section(review::Section::Installed)))
        .unwrap();
    window
        .update(cx, |browser, _, cx| {
            browser
                .merge
                .as_ref()
                .unwrap()
                .scroll
                .scroll_to_item(fold, gpui::ScrollStrategy::Top);
            cx.notify();
        })
        .unwrap();
    draw(cx);
    let header = visual
        .debug_bounds(Box::leak(
            format!("pack-merge-fold-{fold}").into_boxed_str(),
        ))
        .unwrap();
    visual.simulate_click(header.center(), Default::default());
    draw(cx);
    let opened = window
        .update(cx, |browser, _, _| {
            browser.merge.as_ref().unwrap().rows.len()
        })
        .unwrap();
    assert_eq!(opened, folded + 1);
    // Narrow windows keep both choices and the actions inside.
    visual.simulate_resize(gpui::size(px(452.), px(480.)));
    window
        .update(cx, |browser, _, cx| {
            browser
                .merge
                .as_ref()
                .unwrap()
                .scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
            cx.notify();
        })
        .unwrap();
    draw(cx);
    for key in ["pack-merge-use-0", "pack-merge-cancel", "pack-merge-apply"] {
        let bounds = visual.debug_bounds(key).unwrap();
        assert!(bounds.right() <= px(452.), "{key}: {bounds:?}");
    }
    assert!(visual.debug_bounds("pack-merge-back").is_none());
}

fn jar_with(root: &std::path::Path, name: &str, metadata: serde_json::Value) {
    use std::io::Write;
    std::fs::create_dir_all(root.join("mods")).unwrap();
    let file = std::fs::File::create(root.join("mods").join(name)).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(serde_json::to_string(&metadata).unwrap().as_bytes())
        .unwrap();
    zip.finish().unwrap();
}

#[gpui::test]
fn apply_with_a_conflict_opens_the_dialog_and_a_fix_clears_it(cx: &mut gpui::TestAppContext) {
    let temporary = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temporary.path()));
    let mut base = Instance::new("Base".into(), "1.21.1".into());
    base.loader = Some("fabric".into());
    base.loader_version = Some("0.16.10".into());
    store.create(&base).unwrap();
    let root = store.directory("Base").unwrap();
    jar_with(
        &root,
        "renderer.jar",
        serde_json::json!({"schemaVersion":1,"id":"renderer","name":"Renderer","version":"0.9.2","breaks":{"shader":"<=1.11.2"}}),
    );
    let workspace = Workspace::new(&store, "Base".into()).unwrap();
    let mut incoming = base.clone();
    incoming.name = "Incoming".into();
    workspace.store.create(&incoming).unwrap();
    let source = workspace.store.directory("Incoming").unwrap();
    jar_with(
        &source,
        "shader.jar",
        serde_json::json!({"schemaVersion":1,"id":"shader","name":"Shader","version":"1.11.2"}),
    );
    let plan = workspace
        .review(&store, &incoming, 21, &DownloadControl::default())
        .unwrap();
    assert_eq!(plan.review.as_ref().unwrap().conflicts.len(), 1);
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(temporary.path()));
        crate::ui::input::init(cx);
    });
    let window = open_catalog(store, base, cx);
    cx.run_until_parked();
    let popup = window
        .update(cx, |browser, _, _| browser.merge_window.unwrap())
        .unwrap();
    window
        .update(cx, |browser, _, cx| {
            let session = browser.merge.as_mut().unwrap();
            session.target = Some("Base".into());
            session.plan = Some(plan);
            browser.rebuild_merge_rows();
            cx.notify();
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(popup.into(), cx);
    let draw = |cx: &mut gpui::TestAppContext| {
        cx.update_window(popup.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
    };
    draw(cx);
    assert!(visual.debug_bounds("merge-conflicts").is_none());
    let apply = visual.debug_bounds("pack-merge-apply").unwrap();
    visual.simulate_click(apply.center(), Default::default());
    draw(cx);
    // Apply did not run: the dialog is up and the plan is still there.
    assert!(visual.debug_bounds("merge-conflicts").is_some());
    assert!(visual.debug_bounds("merge-conflict-0").is_some());
    window
        .update(cx, |browser, _, _| {
            assert!(browser.merge.as_ref().unwrap().plan.is_some());
        })
        .unwrap();
    // In the narrowest window the dialog and its buttons stay inside, in both languages.
    for language in [theme::Language::English, theme::Language::Spanish] {
        cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
        visual.simulate_resize(gpui::size(px(452.), px(480.)));
        draw(cx);
        draw(cx);
        let dialog = visual.debug_bounds("merge-conflicts").unwrap();
        assert!(
            dialog.left() >= px(0.) && dialog.right() <= px(452.),
            "{dialog:?}"
        );
        assert!(dialog.bottom() <= px(480.), "{dialog:?}");
        for key in [
            "merge-fix-0-0",
            "merge-fix-0-1",
            "merge-conflicts-back",
            "merge-conflicts-apply",
        ] {
            let bounds = visual.debug_bounds(key).unwrap();
            assert!(
                bounds.left() >= dialog.left() && bounds.right() <= dialog.right(),
                "{key}: {bounds:?} in {dialog:?}"
            );
        }
    }
    cx.update(|cx| cx.global_mut::<theme::Theme>().language = theme::Language::English);
    visual.simulate_resize(gpui::size(px(1100.), px(700.)));
    draw(cx);
    // Fixes: turn off Renderer or leave Shader out. The first one clears the conflict.
    let fix = visual.debug_bounds("merge-fix-0-0").unwrap();
    visual.simulate_click(fix.center(), Default::default());
    draw(cx);
    window
        .update(cx, |browser, _, _| {
            let review = browser.merge.as_ref().unwrap().plan.as_ref().unwrap();
            let review = review.review.as_ref().unwrap();
            assert!(review.issue.is_none(), "{:?}", review.conflicts);
            assert!(review.conflicts.is_empty());
        })
        .unwrap();
    assert!(visual.debug_bounds("merge-conflict-0").is_none());
    assert!(visual.debug_bounds("merge-conflicts-apply").is_some());
    let back = visual.debug_bounds("merge-conflicts-back").unwrap();
    visual.simulate_click(back.center(), Default::default());
    draw(cx);
    assert!(visual.debug_bounds("merge-conflicts").is_none());
    assert!(visual.debug_bounds("pack-merge-issue").is_none());
}
