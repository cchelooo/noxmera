use super::*;
use crate::runtime::NetworkRuntime;
use gpui::{TestAppContext, VisualTestContext};
use noxmera_core::{InstanceStore, game::GameLauncher};
use std::io::Write;

const SIZE: gpui::Size<gpui::Pixels> = gpui::Size {
    width: px(1000.),
    height: px(760.),
};

fn jar(folder: &std::path::Path, id: &str, version: &str, depends: &str) {
    let file = std::fs::File::create(folder.join(format!("{id}.jar"))).unwrap();
    let mut jar = zip::ZipWriter::new(file);
    jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    let meta = format!(
        r#"{{"schemaVersion":1,"id":"{id}","name":"{id} name","version":"{version}","depends":{{{depends}}}}}"#
    );
    jar.write_all(meta.as_bytes()).unwrap();
    jar.finish().unwrap();
}
fn names(folder: &std::path::Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    let mut names: Vec<_> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.contains(".jar"))
        .collect();
    names.sort();
    names
}
fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
}
fn click<T: 'static>(window: WindowHandle<T>, selector: &'static str, cx: &mut TestAppContext) {
    let mut view = VisualTestContext::from_window(window.into(), cx);
    view.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = view
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not there"));
    view.simulate_click(bounds.center(), Default::default());
    settle(cx);
}

fn open_editor(
    root: &std::path::Path,
    store: &InstanceStore,
    cx: &mut TestAppContext,
) -> WindowHandle<InstanceEditor> {
    cx.update(|cx| {
        cx.set_global(crate::theme::Theme::default_at(root));
        cx.set_global(crate::settings::Preferences(Default::default()));
        crate::ui::input::init(cx);
    });
    let runtime = NetworkRuntime::new().unwrap();
    let accounts = cx.new(|cx| {
        crate::accounts::Accounts::fixture(
            noxmera_core::accounts::AccountStore::new(store.paths().clone()),
            runtime.clone(),
            cx,
        )
    });
    let editor = cx.open_window(SIZE, |_, cx| {
        InstanceEditor::new(
            "Fixture".into(),
            store.clone(),
            GameLauncher::default(),
            runtime,
            accounts,
            cx,
        )
    });
    cx.run_until_parked();
    editor
}

#[gpui::test]
fn conflicts_are_one_line_and_their_window_turns_them_off_with_undo(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mut instance = noxmera_core::Instance::new("Fixture".into(), "1.21.1".into());
    instance.loader = Some("fabric".into());
    store.create(&instance).unwrap();
    let mods = store.directory("Fixture").unwrap().join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    jar(&mods, "base", "1.7.3", "");
    jar(&mods, "loot", "2.0.0", r#""base":">=1.8.4""#);
    jar(&mods, "addon", "1.0.0", r#""loot":"*""#);
    jar(&mods, "extra", "0.9.0", r#""sodium":"0.8.13""#);
    let before = names(&mods);
    let editor = open_editor(root.path(), &store, cx);
    editor
        .update(cx, |this, _, cx| {
            this.section = super::super::Section::Mods;
            this.schedule_review(cx);
        })
        .unwrap();
    settle(cx);
    editor
        .read_with(cx, |this, cx| {
            assert_eq!(files(&this.review), ["extra.jar", "loot.jar"]);
            let reasons: Vec<_> = this.review.iter().map(|f| reason(f, cx)).collect();
            assert!(reasons.contains(&"Needs base name 1.8.4 or later (you have 1.7.3)".into()));
            assert!(reasons.contains(&"Needs sodium, which is not installed".into()));
        })
        .unwrap();

    // The line opens the window; pressing again does not open another.
    click(editor, "instance-conflicts", cx);
    let count = cx.windows().len();
    click(editor, "instance-conflicts", cx);
    assert_eq!(cx.windows().len(), count);
    let window = editor
        .read_with(cx, |this, _| this.conflicts.window.unwrap())
        .unwrap();
    window
        .read_with(cx, |this, _| {
            let names: Vec<_> = this.rows.iter().map(|row| row.name.as_str()).collect();
            assert_eq!(names, ["extra name", "loot name"]);
        })
        .unwrap();

    // Another mod needs this one: nothing changes until the player sees both.
    editor
        .update(cx, |this, _, cx| {
            this.disable_conflicts(vec!["loot.jar".into()], false, cx)
        })
        .unwrap();
    settle(cx);
    editor
        .read_with(cx, |this, _| {
            let Stage::Disable(mods) = &this.conflicts.stage else {
                panic!("it did not ask");
            };
            let names: Vec<_> = mods.iter().map(|(_, name)| name.as_str()).collect();
            assert_eq!(names, ["loot name", "addon name"]);
        })
        .unwrap();
    assert_eq!(names(&mods), before);
    editor
        .update(cx, |this, _, cx| this.conflicts_back(cx))
        .unwrap();

    // All at once, and back with the list's «Deshacer».
    click(window, "conflicts-disable-all", cx);
    assert_eq!(names(&mods), before);
    click(window, "conflicts-disable", cx);
    assert_eq!(
        names(&mods),
        [
            "addon.jar.disabled",
            "base.jar",
            "extra.jar.disabled",
            "loot.jar.disabled"
        ]
    );
    editor
        .read_with(cx, |this, cx| {
            assert!(this.review.is_empty());
            assert_eq!(this.conflicts_status(cx).unwrap(), "Mods disabled: 3.");
            assert!(!this.busy);
        })
        .unwrap();
    assert!(
        window.read_with(cx, |_, _| ()).is_err(),
        "with none left, the window closes"
    );
    click(editor, "mods-undo", cx);
    assert_eq!(names(&mods), before);
    editor
        .read_with(cx, |this, cx| {
            assert_eq!(this.review.len(), 2);
            assert!(this.conflicts_status(cx).is_none(), "it was undone");
        })
        .unwrap();

    // Alone, with nothing else affected, it is turned off at once.
    editor
        .update(cx, |this, _, cx| {
            this.disable_conflicts(vec!["extra.jar".into()], false, cx)
        })
        .unwrap();
    settle(cx);
    assert!(names(&mods).contains(&"extra.jar.disabled".into()));
}

/// Both ways out are told apart: what would change, and what would be turned off.
/// Every button is in sight in the smallest window.
#[gpui::test]
fn a_repair_says_what_changes_and_what_is_turned_off(cx: &mut TestAppContext) {
    use noxmera_core::{
        mod_catalog::{ChosenMod, Compatibility, DownloadFile, PlannedMod, Provider},
        mods::review::{Problem, Trouble},
    };
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let instance = noxmera_core::Instance::new("Fixture".into(), "1.21.1".into());
    store.create(&instance).unwrap();
    let editor = open_editor(root.path(), &store, cx);
    let problem = |name: &str| Problem {
        file: format!("{name}.jar"),
        name: name.into(),
        version: "2.0.0".into(),
        trouble: Trouble::Missing { id: "base".into() },
    };
    let plan = |titles: &[&str]| {
        let files = titles.iter().map(|title| PlannedMod {
            choice: ChosenMod {
                provider: Provider::Modrinth,
                project: (*title).into(),
                version: "1.8.4".into(),
                title: (*title).into(),
                icon: None,
            },
            version_name: "1.8.4".into(),
            dependency: false,
            file: DownloadFile {
                name: format!("{title}.jar"),
                url: String::new(),
                sha1: String::new(),
                size: 1,
            },
            required: vec![],
            installed: None,
            replaces: vec![],
        });
        let compatibility = Compatibility {
            kind: noxmera_core::content::ContentKind::Mod,
            minecraft: "1.21.1".into(),
            loader: "fabric".into(),
        };
        InstallPlan::fixture("Fixture", compatibility, files.collect())
    };
    let none = Repair {
        unsolved: vec![problem("Loot"), problem("Loot")],
        ..Default::default()
    };
    let both = Repair {
        plan: Some(plan(&["Lib"])),
        full: Some(plan(&["Lib", "Base"])),
        blockers: vec![problem("Scanner")],
        unsolved: vec![problem("Loot")],
        ..Default::default()
    };
    cx.update(|cx| {
        let sections = repair_sections(&none, false, false, cx);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].1.len(), 1, "the same line is not repeated");
        // A modpack has another way out.
        assert_eq!(repair_sections(&none, false, true, cx).len(), 2);
        let lines: Vec<_> = repair_sections(&both, false, false, cx)
            .into_iter()
            .map(|(_, lines)| lines.len())
            .collect();
        assert_eq!(lines, [2, 1, 1]);
    });
    editor
        .update(cx, |this, _, cx| {
            this.open_conflicts(cx);
            this.conflicts.stage = Stage::Repair(Box::new(both));
            this.conflicts.status = Some("A message of some length about what happened".into());
        })
        .unwrap();
    settle(cx);
    let window = editor
        .read_with(cx, |this, _| this.conflicts.window.unwrap())
        .unwrap();
    let fits = |ids: &[&'static str], cx: &mut TestAppContext| {
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_resize(gpui::size(px(480.), px(300.)));
        view.update(|window, cx| window.draw(cx).clear(cx));
        for id in ids {
            let bounds = view.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
            assert!(
                bounds.left() >= px(0.)
                    && bounds.right() <= px(480.)
                    && bounds.bottom() <= px(300.)
                    && bounds.size.height > px(20.),
                "{id}: {bounds:?}"
            );
        }
    };
    let asking = [
        "conflicts-back",
        "conflicts-careful",
        "conflicts-apply",
        "decision-panel",
    ];
    fits(&asking, cx);
    editor
        .update(cx, |this, _, cx| {
            this.conflicts.stage = Stage::List;
            this.review = vec![Finding::Missing {
                requester: "Loot".into(),
                file: "loot.jar".into(),
                dependency: "base".into(),
                version: "*".into(),
                off: None,
            }];
            cx.notify();
        })
        .unwrap();
    settle(cx);
    let list = [
        "conflicts-disable-all",
        "conflicts-update-all",
        "conflicts-list",
    ];
    fits(&list, cx);
}

/// A mod that is there but turned off is enabled, not downloaded, and each button says
/// what it does.
#[gpui::test]
fn the_buttons_say_what_they_do(cx: &mut TestAppContext) {
    use noxmera_core::{
        mod_catalog::{
            Change, ChosenMod, Compatibility, DownloadFile, PlannedMod, Provider, Replaced,
        },
        mods::review::TurnedOff,
    };
    let root = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let mut instance = noxmera_core::Instance::new("Fixture".into(), "1.21.1".into());
    instance.loader = Some("fabric".into());
    store.create(&instance).unwrap();
    let mods = store.directory("Fixture").unwrap().join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    jar(&mods, "bbe", "1.5.1", r#""sodium":"*""#);
    jar(&mods, "sodium", "0.9.4", "");
    let off = mods.join("sodium.jar.disabled");
    std::fs::rename(mods.join("sodium.jar"), &off).unwrap();
    let editor = open_editor(root.path(), &store, cx);
    let told = |cx: &mut TestAppContext| {
        let review = |this: &mut InstanceEditor, _: &mut Window, cx: &mut Context<_>| {
            this.section = super::super::Section::Mods;
            this.schedule_review(cx);
        };
        editor.update(cx, review).unwrap();
        settle(cx);
        let read = |this: &InstanceEditor, cx: &gpui::App| {
            let [finding] = &this.review[..] else {
                panic!("{:?}", this.review);
            };
            (reason(finding, cx), Way::of(finding))
        };
        editor.read_with(cx, read).unwrap()
    };
    let enable = (
        "Needs sodium name, which is disabled".to_owned(),
        Some(Way::Enable),
    );
    assert_eq!(told(cx), enable);
    // Deleted, there is nothing to enable: the window follows.
    std::fs::remove_file(&off).unwrap();
    let download = (
        "Needs sodium, which is not installed".to_owned(),
        Some(Way::Download),
    );
    assert_eq!(told(cx), download);

    let compatibility = Compatibility {
        kind: noxmera_core::content::ContentKind::Mod,
        minecraft: "1.21.1".into(),
        loader: "fabric".into(),
    };
    let new = |replaces: Vec<Replaced>| PlannedMod {
        choice: ChosenMod {
            provider: Provider::Modrinth,
            project: "bbe".into(),
            version: "1.5.1".into(),
            title: "BBE".into(),
            icon: None,
        },
        version_name: "1.5.1".into(),
        dependency: false,
        file: DownloadFile {
            name: "bbe.jar".into(),
            url: String::new(),
            sha1: String::new(),
            size: 1,
        },
        required: vec![],
        installed: None,
        replaces,
    };
    let old = Replaced {
        file_name: "old.jar".into(),
        version: "1.4.0".into(),
        change: Change::Update,
        enabled: true,
    };
    let plan = |on: usize, files: Vec<PlannedMod>| {
        let mut plan = InstallPlan::fixture("Fixture", compatibility.clone(), files);
        let copy = TurnedOff {
            file: "sodium.jar.disabled".into(),
            name: "Sodium".into(),
            version: "0.9.4+mc26.3".into(),
            ids: vec!["sodium".into()],
        };
        plan.enables = vec![copy; on];
        plan
    };
    let one = plan(1, vec![]);
    assert_eq!(Way::of_plan(&one), Way::Enable);
    assert_eq!(Way::of_plan(&plan(1, vec![new(vec![])])), Way::Download);
    assert_eq!(Way::of_plan(&plan(1, vec![new(vec![old])])), Way::Update);

    // It is done at once only when it is all that there is to do.
    let repair = |plan| Repair {
        plan: Some(plan),
        ..Default::default()
    };
    assert!(turns_on_one(&repair(one.clone())).is_some());
    assert!(turns_on_one(&repair(plan(2, vec![]))).is_none());
    assert!(turns_on_one(&repair(plan(1, vec![new(vec![])]))).is_none());
    cx.update(|cx| {
        let sections = repair_sections(&repair(one), false, true, cx);
        let lines = vec!["Sodium | 0.9.4 (will be enabled)".to_owned()];
        assert_eq!(sections, [("These would change:".to_owned(), lines)]);
        assert_eq!(done_text(1, 1, cx), "Mods enabled: 1.");
        assert_eq!(done_text(3, 0, cx), "Files installed: 3.");
        let both = "Files installed: 2. Mods enabled: 1.";
        assert_eq!(done_text(3, 1, cx), both);
    });
}
