use super::{status_tests::open_manager, *};

fn pack(path: &std::path::Path) {
    write_pack(path, "");
}
fn write_pack(path: &std::path::Path, text: &str) {
    let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    writer
        .start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut writer, text.as_bytes()).unwrap();
    writer.finish().unwrap();
}

/// The fixture instance is 26.3.
#[gpui::test]
fn packs_for_another_version_are_marked_in_their_row(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (view, _game, folder) = open_manager(cx, root.path(), ContentKind::ResourcePack, &[]);
    write_pack(
        &folder.join("good.zip"),
        r#"{"pack":{"min_format":84,"max_format":97}}"#,
    );
    write_pack(&folder.join("old.zip"), r#"{"pack":{"pack_format":34}}"#);
    write_pack(&folder.join("z-none.zip"), r#"{"pack":{}}"#);
    view.update(cx, |this, _, cx| this.refresh_current(cx))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, cx| {
        let notes: Vec<_> = this
            .rows
            .iter()
            .map(|row| {
                row.entry
                    .pack_issue
                    .as_ref()
                    .map(|issue| pack_issue::note(issue, cx))
            })
            .collect();
        let spanish = [
            None,
            Some("Para Minecraft 1.21-1.21.1".to_owned()),
            Some("No sale en el juego".to_owned()),
        ];
        let english = [
            None,
            Some("For Minecraft 1.21-1.21.1".to_owned()),
            Some("Not shown in game".to_owned()),
        ];
        assert!(notes == spanish || notes == english, "{notes:?}");
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("mod-pack-note-0").is_none());
    let note = visual.debug_bounds("mod-pack-note-1").unwrap();
    let row = visual.debug_bounds("mod-row-1").unwrap();
    assert!(note.top() >= row.top() && note.bottom() <= row.bottom());
}

#[gpui::test]
fn adding_several_files_keeps_the_new_ones_and_names_the_rest(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let (view, _game, folder) =
        open_manager(cx, root.path(), ContentKind::ResourcePack, &["a.zip"]);
    let source = |name: &str| outside.path().join(name);
    pack(&source("a.zip"));
    pack(&source("b.zip"));
    std::fs::write(source("bad.zip"), b"bad").unwrap();
    view.update(cx, |this, _, cx| {
        this.add_external(
            vec![source("a.zip"), source("bad.zip"), source("b.zip")],
            cx,
        )
    })
    .unwrap();
    cx.run_until_parked();
    assert!(folder.join("b.zip").is_file());
    assert_eq!(std::fs::read(folder.join("a.zip")).unwrap(), b"fixture");
    view.read_with(cx, |this, cx| {
        assert_eq!(this.total, 2);
        let lines = this.skipped_lines(cx);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].ends_with("a.zip"), "{lines:?}");
        assert!(lines[1].starts_with("bad.zip: "), "{lines:?}");
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("mods-skipped").is_some());
    let close = visual.debug_bounds("mods-skipped-close").unwrap();
    visual.simulate_click(close.center(), Default::default());
    assert!(visual.debug_bounds("mods-skipped").is_none());

    // Adding only new files says nothing.
    pack(&source("c.zip"));
    view.update(&mut visual, |this, _, cx| {
        this.add_external(vec![source("c.zip")], cx)
    })
    .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("mods-skipped").is_none());
    assert!(folder.join("c.zip").is_file());
}

#[gpui::test]
fn dropping_a_wrapped_pack_extracts_it_and_names_what_is_ignored(cx: &mut gpui::TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let (view, _game, folder) = open_manager(cx, root.path(), ContentKind::ResourcePack, &[]);
    let wrapped = outside.path().join("Wrapped.zip");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&wrapped).unwrap());
    writer
        .start_file(
            "Folder/pack.mcmeta",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    std::io::Write::write_all(&mut writer, br#"{"pack":{"pack_format":97}}"#).unwrap();
    writer.finish().unwrap();
    let other = outside.path().join("other.rar");
    std::fs::write(&other, b"rar").unwrap();
    view.update(cx, |this, _, cx| {
        this.add_external(vec![wrapped.clone(), other.clone()], cx)
    })
    .unwrap();
    cx.run_until_parked();
    let zip = zip::ZipArchive::new(std::fs::File::open(folder.join("Wrapped.zip")).unwrap());
    assert!(zip.unwrap().index_for_name("pack.mcmeta").is_some());
    view.read_with(cx, |this, cx| {
        let lines = this.skipped_lines(cx);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("other.rar: "), "{lines:?}");
    })
    .unwrap();
    // Only files of another type: nothing to do.
    std::fs::remove_file(folder.join("Wrapped.zip")).unwrap();
    view.update(cx, |this, _, cx| this.add_external(vec![other], cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    view.update(cx, |this, _, cx| {
        this.add_external(vec![wrapped], cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.message.as_ref().unwrap().ends_with("Wrapped.zip"));
        assert!(this.skipped.is_none());
    })
    .unwrap();
}
