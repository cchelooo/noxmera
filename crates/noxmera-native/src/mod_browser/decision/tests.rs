use super::*;
use crate::mod_browser::review::{change_label, current_line, replacement_notes};
use noxmera_core::{
    Instance, LauncherPaths,
    mod_catalog::DownloadFile,
    mods::review::{Problem, Trouble},
};

fn planned(project: &str, version: &str, replaces: Vec<Replaced>) -> PlannedMod {
    PlannedMod {
        choice: ChosenMod {
            provider: Provider::Modrinth,
            project: project.into(),
            version: version.into(),
            title: project.into(),
            icon: None,
        },
        version_name: version.into(),
        dependency: false,
        file: DownloadFile {
            name: format!("{project}.jar"),
            url: String::new(),
            sha1: String::new(),
            size: 1024,
        },
        required: vec![],
        installed: None,
        replaces,
    }
}
fn old(version: &str, change: Change, enabled: bool) -> Vec<Replaced> {
    vec![Replaced {
        file_name: "old.jar".into(),
        version: version.into(),
        change,
        enabled,
    }]
}
fn plan(files: Vec<PlannedMod>) -> InstallPlan {
    let compatibility = Compatibility {
        kind: ContentKind::Mod,
        minecraft: "1.21.1".into(),
        loader: "fabric".into(),
    };
    InstallPlan::fixture("Fixture", compatibility, files)
}
/// Updating Sodium breaks Extra, which has an update; Other has nothing to do with it.
fn decision() -> Decision {
    let sodium = planned("Sodium", "0.6.5", old("0.6.0", Change::Update, true));
    let extra = planned("Extra", "2.0", old("1.0", Change::Update, true));
    let other = planned("Other", "1.0", vec![]);
    Decision {
        problems: vec![Problem {
            name: "Extra".into(),
            version: "1.0".into(),
            file: "extra.jar".into(),
            trouble: Trouble::Version {
                accepted: ">=2".into(),
                id: "sodium".into(),
                name: "Sodium".into(),
                version: "0.6.5".into(),
                file: "sodium.jar".into(),
            },
        }],
        already: vec![],
        copies: vec![],
        left_out: vec![sodium.clone()],
        also: vec![extra.clone()],
        together: Some(plan(vec![sodium, other.clone(), extra])),
        without: Some(plan(vec![other])),
    }
}
fn init(root: &std::path::Path, cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        crate::ui::input::init(cx);
    });
}
fn browser(
    root: &std::path::Path,
    cx: &mut gpui::TestAppContext,
) -> gpui::WindowHandle<ModBrowser> {
    let store = InstanceStore::new(LauncherPaths::new(root));
    store
        .create(&Instance::new("Fixture".into(), "1.21.1".into()))
        .unwrap();
    let view = cx.open_window(gpui::size(gpui::px(760.), gpui::px(620.)), |window, cx| {
        let mut browser = ModBrowser::new(
            store,
            "missing".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            ContentKind::Mod,
            window,
            cx,
        );
        browser.operation = None;
        browser.loading = false;
        browser
    });
    cx.run_until_parked();
    view.update(cx, |this, _, _| {
        this.images_suspended = true;
        this.status = None;
        for project in ["Sodium", "Other"] {
            this.queue.push(planned(project, "1", vec![]).choice);
        }
        this.plan = Some(plan(vec![
            planned("Sodium", "0.6.5", old("0.6.0", Change::Update, true)),
            planned("Other", "1.0", vec![]),
        ]));
    })
    .unwrap();
    view
}

#[gpui::test]
fn each_case_says_what_happens_to_the_mod_there_is(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    init(root.path(), cx);
    cx.update(|cx| {
        cx.global_mut::<theme::Theme>().language = theme::Language::Spanish;
        let line = |item: &PlannedMod| current_line(item, cx);
        assert_eq!(line(&planned("a", "1", vec![])), None);
        let update = planned("a", "2", old("1", Change::Update, true));
        assert_eq!(line(&update).unwrap(), "Tienes 1");
        let off = planned("a", "2", old("1", Change::Update, false));
        assert_eq!(line(&off).unwrap(), "Tienes 1 | Seguirá desactivado");
        let unknown = planned("a", "2", old("", Change::Replace, true));
        assert_eq!(line(&unknown).unwrap(), "Tienes old.jar");
        let mut same = planned("a", "1", vec![]);
        same.installed = Some(noxmera_core::mods::ExistingFile {
            file_name: "a.jar.disabled".into(),
            sha1: String::new(),
            size: 1,
        });
        assert_eq!(line(&same).unwrap(), "Está desactivado");
        assert_eq!(change_label(Change::Update, cx), "Actualizar");
        assert_eq!(change_label(Change::Downgrade, cx), "Bajar versión");
        assert_eq!(change_label(Change::Replace, cx), "Reemplazar");

        // Notices only when something is replaced.
        let mut added = plan(vec![planned("a", "1", vec![])]);
        (added.from_modpack, added.linked) = (true, true);
        assert!(replacement_notes(&added, true, cx).is_empty());
        let mut lowered = plan(vec![planned("a", "1", old("2", Change::Downgrade, true))]);
        (lowered.from_modpack, lowered.linked) = (true, true);
        let notes = replacement_notes(&lowered, true, cx);
        assert_eq!(notes.len(), 4);
        assert!(notes[0].contains("Minecraft está abierto"));
        assert!(notes[1].contains("versión más nueva de a"));
    });
}

#[gpui::test]
fn the_question_names_the_mods_and_both_ways_out(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    init(root.path(), cx);
    cx.update(|cx| {
        cx.global_mut::<theme::Theme>().language = theme::Language::Spanish;
        let mut asked = decision();
        let question = Question::new(&asked, cx);
        assert_eq!(question.sections[0].1, ["Extra no admite sodium 0.6.5"]);
        assert_eq!(question.sections[1].1, ["Extra | 1.0 → 2.0"]);
        assert_eq!(question.leave, "No actualizar");
        assert_eq!(question.change.unwrap(), "Actualizar también esos");
        assert_eq!(
            question.note.unwrap(),
            "«No actualizar» quita de la lista: Sodium"
        );
        // No versions that work together: only one way out.
        asked.together = None;
        asked.also.clear();
        let question = Question::new(&asked, cx);
        assert!(question.change.is_none());
        assert!(
            question.sections[1]
                .0
                .contains("No se encontraron versiones")
        );
        // Only a JAR put by hand.
        asked.problems.clear();
        asked.together = Some(plan(vec![]));
        asked.copies = vec![("Sodium".into(), old("", Change::Replace, false).remove(0))];
        let question = Question::new(&asked, cx);
        assert_eq!(
            question.sections[0].1,
            ["Sodium | versión desconocida | old.jar (desactivado)"]
        );
        assert_eq!(question.leave, "No reemplazar");
        assert_eq!(question.change.unwrap(), "Reemplazar");

        cx.global_mut::<theme::Theme>().language = theme::Language::English;
        let question = Question::new(&decision(), cx);
        assert_eq!(
            question.sections[0].1,
            ["Extra does not accept sodium 0.6.5"]
        );
        assert_eq!(question.leave, "Don't update");
    });
}

#[gpui::test]
fn not_updating_keeps_the_rest_of_the_list(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    init(root.path(), cx);
    let view = browser(root.path(), cx);
    view.update(cx, |this, _, cx| {
        this.decision = Some(Box::new(decision()));
        this.leave_out(cx);
        assert!(this.decision.is_none());
        let queued: Vec<_> = this
            .queue
            .iter()
            .map(|choice| choice.project.as_str())
            .collect();
        assert_eq!(queued, ["Other"]);
        assert_eq!(this.plan.as_ref().unwrap().files.len(), 1);
        assert!(!this.working, "what is left waits for Install");

        // Nothing left: the list empties and it says so.
        let mut asked = decision();
        asked.left_out.push(planned("Other", "1.0", vec![]));
        asked.without = None;
        this.decision = Some(Box::new(asked));
        this.leave_out(cx);
        assert!(this.queue.is_empty() && this.plan.is_none());
        assert!(this.status.is_some());
    })
    .unwrap();
}

#[gpui::test]
fn the_question_and_the_list_fit_the_smallest_window(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    init(root.path(), cx);
    let view = browser(root.path(), cx);
    let source = view.entity(cx).unwrap();
    let size = gpui::size(gpui::px(480.), gpui::px(300.));
    let review = cx.open_window(size, |_, cx| DownloadReview::new(&source, cx));
    let fits = |ids: &[&'static str], cx: &mut gpui::TestAppContext| {
        cx.update_window(review.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(review.into(), cx);
        for id in ids {
            let bounds = visual.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
            assert!(
                bounds.left() >= gpui::px(0.)
                    && bounds.right() <= gpui::px(480.)
                    && bounds.bottom() <= gpui::px(300.)
                    && bounds.size.height > gpui::px(0.),
                "{id}: {bounds:?}"
            );
        }
    };
    fits(&["review-install", "review-list"], cx);
    // Every notice at once.
    view.update(cx, |this, _, cx| {
        let mut lowered = plan(vec![planned("a", "1", old("2", Change::Downgrade, true))]);
        (lowered.from_modpack, lowered.linked) = (true, true);
        this.plan = Some(lowered);
        cx.notify();
    })
    .unwrap();
    fits(&["review-install", "review-list"], cx);
    view.update(cx, |this, _, cx| {
        this.decision = Some(Box::new(decision()));
        cx.notify();
    })
    .unwrap();
    fits(&["decision-panel", "decision-leave", "decision-change"], cx);
}

/// A dependency that also changes is not hidden behind its closed arrow.
#[gpui::test]
fn mods_whose_dependency_is_updated_start_open(_: &mut gpui::TestAppContext) {
    use crate::mod_browser::review::changing;
    let needs = |project: &str, required: &str| {
        let mut item = planned(project, "1", vec![]);
        item.required = vec![(Provider::Modrinth, required.into())];
        item
    };
    let mut files = vec![
        needs("Addon", "Iris"),
        needs("Iris", "Sodium"),
        needs("Other", "Api"),
        planned("Api", "1", vec![]),
        planned("Sodium", "2", old("1", Change::Update, true)),
    ];
    let mut open: Vec<_> = changing(&plan(files.clone()))
        .into_iter()
        .map(|key| key.1)
        .collect();
    open.sort();
    assert_eq!(open, ["Addon", "Iris"]);
    files[4].replaces.clear();
    assert!(changing(&plan(files)).is_empty());
}

#[gpui::test]
fn mods_that_already_failed_are_told_in_the_question_and_after_installing(
    cx: &mut gpui::TestAppContext,
) {
    let root = tempfile::tempdir().unwrap();
    init(root.path(), cx);
    cx.update(|cx| {
        cx.global_mut::<theme::Theme>().language = theme::Language::Spanish;
        let mut asked = decision();
        let missing = |id: &str| Problem {
            name: "Broken".into(),
            version: "1".into(),
            file: "broken.jar".into(),
            trouble: Trouble::Missing { id: id.into() },
        };
        asked.already = vec![missing("lib"), missing("api")];
        let question = Question::new(&asked, cx);
        let (title, lines) = question.sections.last().unwrap();
        assert!(title.contains("ya fallaban antes"));
        assert_eq!(lines[0], "Broken necesita lib, que no está instalado");
        assert_eq!(installed_text(3, &[], cx), "Se instalaron 3 archivos.");
        // One mod, however many reasons it has.
        assert_eq!(
            installed_text(3, &asked.already, cx),
            "Se instalaron 3 archivos. El juego aún no abrirá: mods que ya fallaban antes: 1. Míralos en Mods."
        );
        cx.global_mut::<theme::Theme>().language = theme::Language::English;
        let question = Question::new(&asked, cx);
        let (_, lines) = question.sections.last().unwrap();
        assert_eq!(lines[0], "Broken needs lib, which is not installed");
    });
}
