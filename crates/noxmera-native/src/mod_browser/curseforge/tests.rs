use super::*;
use noxmera_core::{Instance, LauncherPaths};

fn installed(name: &str, provider: &str, project: &str) -> Instance {
    let mut instance = Instance::new(name.into(), "1.21.1".into());
    instance.modpack_provider = Some(provider.into());
    instance.modpack_id = Some(project.into());
    instance.modpack_version = Some("version1".into());
    instance.extra.insert(
        "noxmeraModpack".into(),
        serde_json::json!({"schema":1,"project":project,"release":"version1"}),
    );
    instance
}

#[test]
fn pack_marks_require_receipts_and_keep_provider_namespaces_separate() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    store
        .create(&installed("Modrinth", "modrinth", "42"))
        .unwrap();
    store
        .create(&installed("CurseForge", "curseforge", "42"))
        .unwrap();
    let mut legacy = installed("Incomplete", "modrinth", "99");
    legacy.extra.clear();
    store.create(&legacy).unwrap();
    let snapshot = pack_snapshot(&store, &store.list_summaries().unwrap().instances);
    assert_eq!(
        snapshot[&Provider::Modrinth],
        std::collections::HashSet::from(["42".to_owned()])
    );
    assert_eq!(
        snapshot[&Provider::CurseForge],
        snapshot[&Provider::Modrinth]
    );
    let cf = store.directory("CurseForge").unwrap().join("instance.json");
    let mut document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cf).unwrap()).unwrap();
    document.as_object_mut().unwrap().remove("noxmeraModpack");
    // A vanished receipt must clear the mark on the next library snapshot.
    std::fs::write(cf, serde_json::to_vec(&document).unwrap()).unwrap();
    let snapshot = pack_snapshot(&store, &store.list_summaries().unwrap().instances);
    assert!(!snapshot.contains_key(&Provider::CurseForge));
    assert!(snapshot[&Provider::Modrinth].contains("42"));
}

#[test]
fn merged_pack_receipts_mark_additions_without_replacing_the_primary_pack() {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let mut instance = installed("Combined", "modrinth", "base");
    instance.extra.insert(
        "noxmeraMergedPacks".into(),
        serde_json::json!([
            {"schema":1,"provider":"curseforge","project":"42","release":"v2"},
            {"schema":1,"provider":"modrinth","project":"incomplete"}
        ]),
    );
    store.create(&instance).unwrap();
    let snapshot = pack_snapshot(&store, &store.list_summaries().unwrap().instances);
    assert!(snapshot[&Provider::Modrinth].contains("base"));
    assert!(!snapshot[&Provider::Modrinth].contains("incomplete"));
    assert!(snapshot[&Provider::CurseForge].contains("42"));
}

#[gpui::test]
fn completed_pack_has_success_notice_and_badge_but_errors_do_not(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    let instance = installed("Completed pack", "modrinth", "42");
    store.create(&instance).unwrap();
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root.path()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(900.), px(640.)), |window, cx| {
        let mut browser = ModBrowser::new_catalog(
            store.clone(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            Provider::Modrinth,
            window,
            cx,
        );
        browser.operation = None;
        browser.api = Some(CatalogApi::new(store.paths()));
        browser.loading = false;
        browser.filters.loading_categories = false;
        browser.filters.category_task = None;
        browser.filters.task = None;
        browser.filters.loading = false;
        let explorer = browser.explorer.as_mut().unwrap();
        explorer.kind = BrowseType::Modpack;
        browser.rows.insert(
            0,
            1,
            [Row {
                project: Project {
                    id: "42".into(),
                    title: "Example pack".into(),
                    summary: String::new(),
                    author: String::new(),
                    icon: None,
                    url: String::new(),
                    ..Default::default()
                },
                image: None,
            }],
        );
        browser.modpack_finished(
            Ok(pack_icons::InstalledPack {
                instance: instance.clone(),
                icons: None,
                icon_warning: false,
            }),
            cx,
        );
        browser.operation = None;
        browser
    });
    for width in [900., 452.] {
        let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
        visual.simulate_resize(gpui::size(px(width), px(640.)));
        for _ in 0..3 {
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
        let notice = visual.debug_bounds("modpack-install-success").unwrap();
        assert!(notice.left() >= px(0.) && notice.right() <= px(width));
        assert!(visual.debug_bounds("installed-pack-0").is_some());
        view.read_with(cx, |browser, _| {
            assert!(
                browser
                    .pack_success
                    .as_ref()
                    .unwrap()
                    .contains("Completed pack")
            );
            assert!(browser.status.is_none());
        })
        .unwrap();
    }
    view.update(cx, |browser, _, cx| {
        browser.modpack_finished(Err("Download failed".into()), cx)
    })
    .unwrap();
    view.read_with(cx, |browser, _| {
        assert!(browser.pack_success.is_none());
        assert!(browser.status.is_some());
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    assert!(visual.debug_bounds("modpack-install-success").is_none());
}
