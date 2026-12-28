use super::{
    causes::{listed, wanted},
    *,
};
use crate::editor::{
    last_good::tests::{click, jar, names, settle},
    tests::fixture,
};
use gpui::{TestAppContext, VisualTestContext};
use noxmera_core::{InstanceStore, crash_analysis::Cause, mod_catalog::Provider};
use std::path::PathBuf;

type Editor = WindowHandle<InstanceEditor>;

/// An instance whose last session closed well with `before` and crashed with `after`; each
/// mod is its file, ID and version.
struct Scene {
    root: tempfile::TempDir,
    mods: PathBuf,
    editor: Editor,
}
fn scene(
    before: &[(&str, &str, &str)],
    after: &[(&str, &str, &str)],
    log: &str,
    cx: &mut TestAppContext,
) -> Scene {
    let root = tempfile::tempdir().unwrap();
    let editor = fixture(cx, root.path(), Some("fabric"));
    settle(cx);
    let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
    let folder = store.directory("Fixture").unwrap();
    let mods = folder.join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    for (file, id, version) in before {
        jar(&mods, file, id, version);
    }
    last_good::remember(&store, "Fixture").unwrap();
    for (file, _, _) in before.iter().filter(|item| !after.contains(item)) {
        std::fs::remove_file(mods.join(file)).unwrap();
    }
    for (file, id, version) in after.iter().filter(|item| !before.contains(item)) {
        jar(&mods, file, id, version);
    }
    std::fs::write(folder.join("noxmera-launch.log"), log).unwrap();
    let scene = Scene { root, mods, editor };
    scene.crash(true, cx);
    scene
}
impl Scene {
    fn folder(&self) -> PathBuf {
        self.mods.parent().unwrap().to_owned()
    }
    fn crash(&self, failed: bool, cx: &mut TestAppContext) {
        self.editor
            .update(cx, |this, _, cx| this.analyze_exit(failed, cx))
            .unwrap();
        settle(cx);
    }
    fn found(&self, id: &str, cx: &mut TestAppContext) {
        self.editor
            .update(cx, |this, _, cx| {
                let analysis = this.crash.analysis.as_ref().unwrap();
                let missing = analysis.missing.iter().find(|item| item.id == id);
                this.crash.downloads.push(Download {
                    missing: missing.unwrap().clone(),
                    choice: mod_catalog::ChosenMod {
                        provider: Provider::Modrinth,
                        project: id.into(),
                        version: "fixture".into(),
                        title: format!("{id} title"),
                        icon: None,
                    },
                    label: "0.9.4".into(),
                    exact: false,
                });
                cx.notify();
            })
            .unwrap();
        settle(cx);
    }
    /// The title and the reason.
    fn notes(&self, cx: &mut TestAppContext) -> (String, String) {
        self.editor
            .read_with(cx, |this, cx| this.crash_notes(cx))
            .unwrap()
    }
    /// The button of the notice.
    fn best(&self, cx: &mut TestAppContext) -> Option<String> {
        self.editor
            .read_with(cx, |this, cx| {
                this.crash_options(cx).best.map(|best| best.label)
            })
            .unwrap()
    }
    /// Each row: its name, its notes and its buttons.
    fn rows(&self, cx: &mut TestAppContext) -> Vec<(String, Vec<String>, Vec<String>)> {
        self.editor
            .read_with(cx, |this, cx| {
                let rows = this.crash_options(cx).rows.into_iter();
                rows.map(|row| {
                    let actions = row.actions.into_iter().map(|action| action.label);
                    (row.name, row.notes, actions.collect())
                })
                .collect()
            })
            .unwrap()
    }
    fn launches(&self, cx: &mut TestAppContext) -> usize {
        self.editor
            .read_with(cx, |this, _| {
                assert!(!this.busy);
                this.resumed_launches
            })
            .unwrap()
    }
    fn shown(&self, id: &'static str, cx: &mut TestAppContext) -> bool {
        let mut view = VisualTestContext::from_window(self.editor.into(), cx);
        view.update(|window, cx| window.draw(cx).clear(cx));
        view.debug_bounds(id).is_some()
    }
}
fn needs(asker: &str, id: &str, version: &str) -> String {
    format!(
        " - Mod '{asker} name' ({asker}) 1.0 requires {version} of mod '{id} name' ({id}), which is missing!\n"
    )
}
const SODIUM: (&str, &str, &str) = ("sodium-1.jar", "sodium", "0.9.3+mc1.21.1");
const BBE: (&str, &str, &str) = ("bbe.jar", "bbe", "1.4.0");

/// A mod that was there: one press brings back the same file and opens Minecraft. The
/// change is told once.
#[gpui::test]
fn a_mod_that_was_there_is_recovered_first(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "version 0.9.2-beta.2+mc1.21.1 or later");
    let scene = scene(&[SODIUM, BBE], &[BBE], &log, cx);
    let (title, line) = scene.notes(cx);
    assert_eq!(title, "Minecraft closed: sodium name is missing");
    assert_eq!(line, "bbe name needs sodium name 0.9.2-beta.2 or later");
    assert_eq!(scene.best(cx).as_deref(), Some("Recover and launch"));
    scene.found("sodium", cx);
    assert_eq!(
        scene.best(cx).as_deref(),
        Some("Recover and launch"),
        "the button does not change when the catalog answers"
    );
    let rows = scene.rows(cx);
    let names_of: Vec<_> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(names_of, ["sodium name", "sodium title", "bbe name"]);
    assert!(rows[0].1[0].starts_with("It is gone. Today at"));
    assert_eq!(rows[1].1, ["The newest one for your Minecraft"]);
    assert_eq!(rows[1].2, ["Download"]);
    assert_eq!(rows[2].2, ["Disable"]);
    scene
        .editor
        .update(cx, |this, _, _| {
            this.crash.downloads[0].label = "0.9.3".into()
        })
        .unwrap();
    let rows = scene.rows(cx);
    assert_eq!(
        rows.len(),
        2,
        "the version that is recovered is not downloaded"
    );

    click(scene.editor, "crash-assistant-fix", cx);
    assert_eq!(names(&scene.mods), ["bbe.jar", "sodium-1.jar"]);
    assert_eq!(scene.launches(cx), 1);
    assert!(!scene.shown("crash-assistant", cx));
    scene
        .editor
        .read_with(cx, |this, cx| {
            assert!(this.mods.read(cx).undoable().is_some(), "with its undo")
        })
        .unwrap();
}

#[gpui::test]
fn other_changes_have_their_own_row(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "any version");
    let new = ("iris.jar", "iris", "1.0");
    let scene = scene(&[SODIUM, BBE], &[BBE, new], &log, cx);
    let last = scene.rows(cx).pop().unwrap();
    assert_eq!(last.0, "Other changes");
    assert_eq!(last.1, ["iris name"], "sodium has its row");
    assert_eq!(last.2, ["See changes"]);
}

/// A disabled mod is enabled again, unless it was in the way when the player pressed.
#[gpui::test]
fn a_disabled_mod_is_enabled(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "any version");
    let scene = scene(&[SODIUM, BBE], &[SODIUM, BBE], &log, cx);
    let off = scene.mods.join("sodium-1.jar.disabled");
    std::fs::rename(scene.mods.join("sodium-1.jar"), &off).unwrap();
    scene.crash(true, cx);
    assert_eq!(
        scene.notes(cx).0,
        "Minecraft closed: sodium name is disabled"
    );
    assert_eq!(scene.best(cx).as_deref(), Some("Enable and launch"));
    // Enabled by hand in the meantime: nothing to do but open.
    std::fs::rename(&off, scene.mods.join("sodium-1.jar")).unwrap();
    click(scene.editor, "crash-assistant-fix", cx);
    assert_eq!(names(&scene.mods), ["bbe.jar", "sodium-1.jar"]);
    assert_eq!(scene.launches(cx), 1);
}

/// Without a good session to look at, one that is there turned off is not downloaded.
#[gpui::test]
fn a_mod_that_was_always_disabled_is_enabled(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "any version");
    let off = ("sodium-1.jar.disabled", "sodium", "0.9.3+mc1.21.1");
    let scene = scene(&[off, BBE], &[off, BBE], &log, cx);
    assert_eq!(
        scene.notes(cx).0,
        "Minecraft closed: sodium name is disabled"
    );
    scene.found("sodium", cx);
    let rows = scene.rows(cx);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1, ["It is in your mods, but disabled"]);
    assert_eq!(rows[0].2, ["Enable"]);
    assert_eq!(scene.best(cx).as_deref(), Some("Enable and launch"));
    click(scene.editor, "crash-assistant-fix", cx);
    assert_eq!(names(&scene.mods), ["bbe.jar", "sodium-1.jar"]);
    assert_eq!(scene.launches(cx), 1);
    let undo = scene
        .editor
        .update(cx, |this, _, cx| this.mods.read(cx).undoable())
        .unwrap();
    assert!(undo.is_some(), "the mods list can undo it");
}

/// The mod that asks was updated too: what there was may not be enough for it.
#[gpui::test]
fn what_there_was_is_not_offered_to_a_mod_that_changed(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "version 0.9.4 or later");
    let updated = ("bbe-2.jar", "bbe", "1.5.0");
    let scene = scene(&[SODIUM, BBE], &[updated], &log, cx);
    assert_eq!(scene.best(cx), None);
    assert!(scene.shown("crash-assistant-options", cx));
    assert!(!scene.shown("crash-assistant-fix", cx));
    let rows = scene.rows(cx);
    assert_eq!(rows[0].2, ["Search"]);
    assert_eq!(rows[1].0, "bbe name");
    assert_eq!(rows[1].2, ["Disable", "Go back to 1.4.0"]);
    assert_eq!(rows[2].1, ["sodium name"]);
    scene.found("sodium", cx);
    assert_eq!(scene.best(cx).as_deref(), Some("Download and launch"));
}

/// Minecraft opens when nothing else is missing, and not before. All the buttons fit in
/// the smallest window.
#[gpui::test]
fn with_several_missing_it_opens_after_the_last_one(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "any version") + &needs("extra", "lib", "any version");
    let extra = ("extra.jar", "extra", "1.0");
    let lib = ("lib.jar", "lib", "2.0");
    let scene = scene(&[SODIUM, BBE, extra, lib], &[BBE, extra], &log, cx);
    let (title, line) = scene.notes(cx);
    assert_eq!(title, "Minecraft closed: 2 mods are missing");
    assert_eq!(line, "sodium name and lib name");
    assert_eq!(
        scene.best(cx).as_deref(),
        Some("Recover the 2 mods and launch")
    );
    click(scene.editor, "crash-assistant-options", cx);
    let window = scene
        .editor
        .read_with(cx, |this, _| this.crash.window.unwrap())
        .unwrap();
    let mut view = VisualTestContext::from_window(window.into(), cx);
    view.simulate_resize(gpui::size(px(480.), px(300.)));
    view.update(|window, cx| window.draw(cx).clear(cx));
    for id in [
        "crash-list",
        "crash-close",
        "crash-fix-all",
        "crash-fix-0-0",
    ] {
        let bounds = view.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        assert!(
            bounds.left() >= px(0.)
                && bounds.right() <= px(480.)
                && bounds.bottom() <= px(300.)
                && bounds.size.height > px(20.),
            "{id}: {bounds:?}"
        );
    }
    click(window, "crash-fix-0-0", cx);
    assert_eq!(names(&scene.mods), ["bbe.jar", "extra.jar", "sodium-1.jar"]);
    assert_eq!(scene.launches(cx), 0);
    assert_eq!(scene.notes(cx).0, "Minecraft closed: lib name is missing");
    assert_eq!(scene.best(cx).as_deref(), Some("Recover and launch"));
    click(window, "crash-fix-0-0", cx);
    assert_eq!(scene.launches(cx), 1);
    assert!(
        window.read_with(cx, |_, _| ()).is_err(),
        "its window has nothing left to tell"
    );
}

/// Turning a mod off takes along those that need it, and says so.
#[gpui::test]
fn the_mod_that_asks_can_be_disabled(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "any version");
    let scene = scene(&[BBE], &[BBE], &log, cx);
    assert_eq!(scene.best(cx), None);
    let rows = scene.rows(cx);
    assert_eq!(rows.len(), 2, "nothing changed: {rows:?}");
    scene
        .editor
        .update(cx, |this, _, cx| {
            this.fix_crash(Fix::Disable(vec!["bbe.jar".into()]), cx)
        })
        .unwrap();
    settle(cx);
    assert_eq!(names(&scene.mods), ["bbe.jar.disabled"]);
    assert_eq!(scene.launches(cx), 1);
}

/// Two mods need the same one: turning off only one of them does not solve it.
#[gpui::test]
fn it_opens_once_nobody_needs_what_is_missing(cx: &mut TestAppContext) {
    let extra = ("extra.jar", "extra", "1.0");
    let log =
        needs("bbe", "sodium", "version 0.9.2 or later") + &needs("extra", "sodium", "any version");
    let scene = scene(&[BBE, extra], &[BBE, extra], &log, cx);
    let (title, line) = scene.notes(cx);
    assert_eq!(title, "Minecraft closed: sodium name is missing");
    assert_eq!(line, "bbe name and extra name need it");
    let rows = scene.rows(cx);
    assert_eq!(rows[1].1, ["Needs sodium name 0.9.2 or later"]);
    assert_eq!(rows[2].1, ["Needs sodium name"]);
    // A download that would break other mods looks for versions for all of them.
    let asking = scene
        .editor
        .read_with(cx, |this, _| this.asking_for(&["sodium".into()]));
    assert_eq!(asking.unwrap(), ["bbe.jar", "extra.jar"]);
    for (file, launches) in [("bbe.jar", 0), ("extra.jar", 1)] {
        scene
            .editor
            .update(cx, |this, _, cx| {
                this.fix_crash(Fix::Disable(vec![file.into()]), cx)
            })
            .unwrap();
        settle(cx);
        assert_eq!(scene.launches(cx), launches);
    }
}

#[gpui::test]
fn another_version_goes_back_to_the_one_that_worked(cx: &mut TestAppContext) {
    let old = ("sodium-0.jar", "sodium", "0.9.1+mc1.21.1");
    let log = " - Mod 'bbe name' (bbe) 1.4.0 requires version 0.9.2 or later of mod 'sodium name' (sodium), but only the wrong version is present: 0.9.1+mc1.21.1!";
    let scene = scene(&[SODIUM, BBE], &[old, BBE], log, cx);
    let (title, line) = scene.notes(cx);
    assert_eq!(
        title,
        "Minecraft closed: bbe name does not work with sodium name 0.9.1"
    );
    assert_eq!(line, "Needs sodium name 0.9.2 or later");
    assert_eq!(
        scene.best(cx).as_deref(),
        Some("Go back to sodium name 0.9.3 and launch")
    );
    let rows = scene.rows(cx);
    let names_of: Vec<_> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(names_of, ["sodium name", "Other versions", "bbe name"]);
    click(scene.editor, "crash-assistant-fix", cx);
    assert_eq!(names(&scene.mods), ["bbe.jar", "sodium-1.jar"]);
}

/// Of the mods the report names, the one that changed since it worked is the likely one.
#[gpui::test]
fn a_suspect_that_changed_goes_first(cx: &mut TestAppContext) {
    let log = "---- Minecraft Crash Report ----\nDescription: Rendering\n\nSuspected Mods: bbe name (bbe), sodium name (sodium)\n";
    let new = ("sodium-2.jar", "sodium", "0.9.4+mc1.21.1");
    let scene = scene(&[SODIUM, BBE], &[new, BBE], log, cx);
    let (_, line) = scene.notes(cx);
    assert_eq!(
        line,
        "The crash report points at bbe name and sodium name, but it is not certain"
    );
    let rows = scene.rows(cx);
    assert_eq!(rows[0].0, "sodium name");
    assert_eq!(rows[0].1[0], "Updated: 0.9.3 → 0.9.4");
    assert_eq!(rows[0].2, ["Disable", "Go back to 0.9.3"]);
    assert_eq!(rows[1].0, "bbe name");
    assert_eq!(rows.len(), 2, "the change has its row already");
    assert_eq!(
        scene.best(cx).as_deref(),
        Some("Go back to sodium name 0.9.3 and launch")
    );
}

/// Causes without a mod: the button goes to what solves them, or to what changed.
#[gpui::test]
fn without_a_mod_to_blame_the_notice_goes_straight_there(cx: &mut TestAppContext) {
    let log = "java.lang.OutOfMemoryError: Java heap space";
    let new = ("iris.jar", "iris", "1.0");
    let scene = scene(&[BBE], &[BBE, new], log, cx);
    assert_eq!(scene.best(cx).as_deref(), Some("Change the RAM"));
    assert!(scene.shown("crash-assistant-changes", cx));
    assert!(!scene.shown("crash-assistant-options", cx));
    click(scene.editor, "crash-assistant-fix", cx);
    scene
        .editor
        .read_with(cx, |this, _| {
            assert!(this.section == Section::Settings);
            assert!(this.settings_page == crate::editor::SettingsPage::Java);
        })
        .unwrap();

    std::fs::write(scene.folder().join("noxmera-launch.log"), "Nothing known").unwrap();
    scene
        .editor
        // `show_console` would start its log reader, in a thread of its own.
        .update(cx, |this, _, _| this.section = Section::Console)
        .unwrap();
    scene.crash(true, cx);
    assert_eq!(scene.best(cx), None);
    let line = scene.notes(cx).1;
    assert!(line.ends_with("iris name."), "{line}");
    assert!(scene.shown("crash-assistant-changes", cx));
}

#[gpui::test]
fn the_notice_leaves_after_a_clean_session(cx: &mut TestAppContext) {
    let log = needs("bbe", "sodium", "any version");
    let scene = scene(&[SODIUM, BBE], &[BBE], &log, cx);
    assert!(scene.shown("crash-assistant", cx));
    std::fs::write(
        scene.folder().join("noxmera-launch.log"),
        "Sound engine started",
    )
    .unwrap();
    scene.crash(false, cx);
    assert!(!scene.shown("crash-assistant", cx));
    drop(scene.root);
}

/// Minecraft's watchdog on exit is a notice, not an error.
#[gpui::test]
fn a_shutdown_watchdog_is_a_slow_close(cx: &mut TestAppContext) {
    let scene = scene(&[BBE], &[BBE], "Stopping!", cx);
    let reports = scene.folder().join("crash-reports");
    std::fs::create_dir_all(&reports).unwrap();
    std::fs::write(
        reports.join("crash-2026-11-22_16.23.01-client.txt"),
        "Description: Client shutdown from post-main\n\njava.lang.Error: Watchdog (Client shutdown from post-main)",
    )
    .unwrap();
    scene.crash(true, cx);
    scene
        .editor
        .read_with(cx, |this, _| {
            let analysis = this.crash.analysis.as_ref().unwrap();
            assert_eq!(analysis.cause, Some(Cause::ShutdownHang));
            assert!(!this.crash.failed);
        })
        .unwrap();
    assert!(scene.shown("crash-assistant", cx));
    assert!(!scene.shown("crash-assistant-options", cx));
}

#[gpui::test]
fn loader_versions_read_as_a_sentence(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        cx.set_global(crate::theme::Theme::default_at(root.path()));
        for (text, read) in [
            ("any version", None),
            ("*", None),
            (
                "version 0.9.2-beta.2 or later",
                Some("0.9.2-beta.2 or later"),
            ),
            ("version 0.8.13+mc1.21.1", Some("0.8.13")),
            ("version 2.0 or earlier", Some("2.0 or earlier")),
            ("any version after 1.4", Some("later than 1.4")),
            ("any version before 3.0", Some("earlier than 3.0")),
            (
                "any version between 1.0 (inclusive) and 2.0 (exclusive)",
                Some("between 1.0 and 2.0"),
            ),
            ("[9.1.12,)", Some("9.1.12 or later")),
            ("[1.0,2.0)", Some("between 1.0 and 2.0")),
        ] {
            assert_eq!(wanted(text, cx).as_deref(), read, "{text}");
        }
        let names = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(listed(&names, cx), "a, b and c");
        assert_eq!(listed(&names[..1], cx), "a");
    });
}

/// Fixed anywhere else (the list, the conflicts, the Explorer): the notice and its window
/// do not stay behind.
#[gpui::test]
fn the_notice_follows_the_mods(cx: &mut TestAppContext) {
    let extra = ("extra.jar", "extra", "1.0");
    let off = ("sodium-2.jar.disabled", "sodium", "0.9.4");
    let log =
        needs("bbe", "sodium", "version 0.9.2 or later") + &needs("extra", "sodium", "any version");
    let mods = [off, BBE, extra];
    let scene = scene(&mods, &mods, &log, cx);
    click(scene.editor, "crash-assistant-options", cx);
    let window = scene
        .editor
        .read_with(cx, |this, _| this.crash.window.unwrap())
        .unwrap();
    assert_eq!(scene.rows(cx).len(), 3);
    let changed = |cx: &mut TestAppContext| {
        scene
            .editor
            .update(cx, |this, _, cx| this.schedule_review(cx))
            .unwrap();
        settle(cx);
    };
    std::fs::remove_file(scene.mods.join("bbe.jar")).unwrap();
    changed(cx);
    assert_eq!(scene.notes(cx).1, "extra name needs sodium name");
    let rows = scene.rows(cx);
    let names_of: Vec<_> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(names_of, ["sodium name", "extra name", "What changed"]);

    // An older one was recovered: enabling the newer one would only fail.
    jar(&scene.mods, "sodium-1.jar", "sodium", "0.9.3");
    changed(cx);
    assert!(!scene.shown("crash-assistant", cx));
    assert!(window.read_with(cx, |_, _| ()).is_err());
    scene
        .editor
        .read_with(cx, |this, _| {
            assert!(
                this.message
                    .as_ref()
                    .unwrap()
                    .ends_with("You can launch it again.")
            );
            assert_eq!(this.resumed_launches, 0, "the player opens it");
        })
        .unwrap();
}

/// All back as in the session that closed well, from the window of the changes.
#[gpui::test]
fn going_back_to_how_it_was_leaves_the_crash_behind(cx: &mut TestAppContext) {
    let new = ("sodium-2.jar", "sodium", "0.9.4");
    let scene = scene(&[SODIUM, BBE], &[new, BBE], "Failed", cx);
    assert!(scene.shown("crash-assistant", cx));
    std::fs::remove_file(scene.mods.join("sodium-2.jar")).unwrap();
    jar(&scene.mods, SODIUM.0, SODIUM.1, SODIUM.2);
    scene
        .editor
        .update(cx, |this, _, cx| this.look_back(None, cx))
        .unwrap();
    settle(cx);
    assert!(!scene.shown("crash-assistant", cx));
}

/// With the notice closed, or the game already opening, there is nothing to tell.
#[gpui::test]
fn it_only_says_that_the_crash_is_over_when_it_was_telling_it(cx: &mut TestAppContext) {
    let extra = ("extra.jar", "extra", "1.0");
    for launching in [false, true] {
        let scene = scene(&[SODIUM, BBE], &[SODIUM, BBE, extra], "Failed", cx);
        scene
            .editor
            .update(cx, |this, _, cx| {
                if launching {
                    this.launching = true;
                } else {
                    this.forget_crash(cx);
                }
            })
            .unwrap();
        for there in [true, false] {
            let file = scene.mods.join(extra.0);
            if there {
                jar(&scene.mods, extra.0, extra.1, extra.2);
            } else {
                std::fs::remove_file(file).unwrap();
            }
            scene
                .editor
                .update(cx, |this, _, cx| this.look_back(None, cx))
                .unwrap();
            settle(cx);
        }
        scene
            .editor
            .read_with(cx, |this, _| assert_eq!(this.message, None, "{launching}"))
            .unwrap();
        assert!(!scene.shown("crash-assistant", cx));
    }
}

#[gpui::test]
fn saving_another_memory_leaves_the_crash_behind(cx: &mut TestAppContext) {
    let log = "java.lang.OutOfMemoryError: Java heap space";
    let scene = scene(&[BBE], &[BBE], log, cx);
    for (launch, left) in [(false, true), (true, false)] {
        scene
            .editor
            .update(cx, |this, _, cx| this.crash_settings_saved(launch, cx))
            .unwrap();
        assert_eq!(scene.shown("crash-assistant", cx), left);
    }
}
