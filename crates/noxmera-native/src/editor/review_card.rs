//! Instance review: problems the loader would refuse (a required mod missing or in
//! another version, a declared incompatibility, a mod installed twice on Forge/NeoForge).
//! Runs in the background when the mods folder changes; uncertain cases are never reported
//! (see `mods::review`). `conflicts` shows them and offers what to do.
use super::InstanceEditor;
use gpui::Context;
use std::time::Duration;

/// Names, sizes and enabled state of the mods folder: the review reruns only
/// when this changes.
fn fingerprint(folder: &std::path::Path) -> Vec<(String, u64)> {
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some((name, entry.metadata().ok()?.len()))
        })
        .collect();
    entries.sort();
    entries
}

impl InstanceEditor {
    /// Review the mods soon (debounced); a no-op when the folder is unchanged.
    pub(super) fn schedule_review(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let Some(loader) = editor.document.instance.loader.clone() else {
            return;
        };
        let minecraft = editor.document.instance.version.clone();
        let Ok(directory) = self.store.directory(&self.name) else {
            return;
        };
        let last = self.review_fingerprint.clone();
        self.review_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let folder = directory.join("mods");
            let result = cx
                .background_executor()
                .spawn(async move {
                    let current = fingerprint(&folder);
                    if Some(&current) == last.as_ref() {
                        return None;
                    }
                    let findings = noxmera_core::mods::review::review(&folder, &loader, &minecraft);
                    Some((current, findings))
                })
                .await;
            // The notice of a crash may talk about other mods than the last review.
            let _ = this.update(cx, |this, cx| this.refresh_crash(cx));
            if let Some((current, findings)) = result {
                let _ = this.update(cx, |this, cx| {
                    if !findings.is_empty() {
                        log::info!("Instance review: {} finding(s)", findings.len());
                    }
                    this.review_fingerprint = Some(current);
                    this.review = findings;
                    this.look_back(None, cx);
                    cx.notify();
                });
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use crate::runtime::NetworkRuntime;
    use gpui::{AppContext, px};
    use noxmera_core::{InstanceStore, game::GameLauncher};
    use std::io::Write;

    #[gpui::test]
    fn mods_section_shows_what_the_loader_would_refuse(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        let mut instance = noxmera_core::Instance::new("Fixture".into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        store.create(&instance).unwrap();
        let mods = store.directory("Fixture").unwrap().join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let mut jar = zip::ZipWriter::new(std::fs::File::create(mods.join("extra.jar")).unwrap());
        jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(br#"{"schemaVersion":1,"id":"sodium-extra","name":"Sodium Extra","version":"0.9","depends":{"sodium":"0.8.13"}}"#)
            .unwrap();
        jar.finish().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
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
        let window = cx.open_window(gpui::size(px(720.), px(440.)), |_, cx| {
            super::InstanceEditor::new(
                "Fixture".into(),
                store.clone(),
                GameLauncher::default(),
                runtime,
                accounts,
                cx,
            )
        });
        cx.run_until_parked();
        window
            .update(cx, |this, _, cx| {
                this.section = super::super::Section::Mods;
                this.schedule_review(cx);
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        window
            .read_with(cx, |this, _| {
                assert!(matches!(
                    this.review.as_slice(),
                    [noxmera_core::mods::review::Finding::Missing { dependency, .. }] if dependency == "sodium"
                ));
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(window.into(), cx)
                .debug_bounds("instance-review")
                .is_some()
        );
    }
}
