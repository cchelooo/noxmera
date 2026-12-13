//! Instance review in the editor's Mods section: problems the loader would refuse
//! (a required mod missing, a declared incompatibility, a mod installed twice on
//! Forge/NeoForge), with one-click fixes. Runs in the background when the mods
//! folder changes; uncertain cases are never reported (see `mods::review`).
use super::InstanceEditor;
use crate::{theme, ui::button::button};
use gpui::{Context, Role, div, prelude::*, rgb};
use noxmera_core::{crash_analysis::Missing, mods::review::Finding};
use std::time::Duration;

const MAX_ROWS: usize = 5;
/// A fix button: its label and what it does.
type Action = (
    String,
    Box<dyn Fn(&mut InstanceEditor, &mut Context<InstanceEditor>)>,
);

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
            if let Some((current, findings)) = result {
                let _ = this.update(cx, |this, cx| {
                    if !findings.is_empty() {
                        log::info!("Instance review: {} finding(s)", findings.len());
                    }
                    this.review_fingerprint = Some(current);
                    this.review = findings;
                    cx.notify();
                });
            }
        }));
    }

    fn disable_for_review(&mut self, file: String, cx: &mut Context<Self>) {
        if self.busy || self.game.is_active(&self.name) {
            return;
        }
        let store = noxmera_core::mods::ModStore::new(self.store.clone(), self.name.clone());
        self.busy = true;
        let work = cx
            .background_executor()
            .spawn(async move { store.set_enabled(&[file], false) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if let Err(error) = result {
                    this.message = Some(crate::i18n::message(cx, &error));
                }
                this.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                this.schedule_review(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Find the missing mod on Modrinth and install it (with its own requirements).
    fn download_for_review(&mut self, missing: Missing, cx: &mut Context<Self>) {
        if self.busy || self.game.is_active(&self.name) {
            return;
        }
        let store = self.store.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        self.busy = true;
        self.message = Some(if crate::i18n::is_english(cx) {
            format!("Looking for {} on Modrinth…", missing.id)
        } else {
            format!("Buscando {} en Modrinth…", missing.id)
        });
        let id = missing.id.clone();
        let mut request = self.runtime.spawn(async move {
            let instance = store.load(&name).map_err(|e| e.to_string())?.instance;
            let compatibility = noxmera_core::mod_catalog::Compatibility::from_instance(&instance);
            let api = noxmera_core::mod_catalog::CatalogApi::new(store.paths());
            let mods = store.directory(&name).ok().map(|d| d.join("mods"));
            let Some(download) = noxmera_core::crash_analysis::find_download(
                &api,
                &compatibility,
                &missing,
                mods.as_deref(),
            )
            .await?
            else {
                return Ok(None);
            };
            let plan = api
                .plan(
                    store.clone(),
                    name,
                    compatibility,
                    vec![download.choice.clone()],
                )
                .await?;
            noxmera_core::mod_catalog::install(plan, store, game, std::sync::Arc::new(|_| {}))
                .await
                .map(|_| Some(download.choice.title))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "La descarga se interrumpió".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = Some(match result {
                    Ok(Some(title)) => {
                        if crate::i18n::is_english(cx) {
                            format!("Installed {title}.")
                        } else {
                            format!("{title} instalado.")
                        }
                    }
                    Ok(None) => {
                        if crate::i18n::is_english(cx) {
                            format!("{id} was not found on Modrinth. Look for it in the catalog.")
                        } else {
                            format!("No se encontró {id} en Modrinth. Búscalo en el catálogo.")
                        }
                    }
                    Err(error) => crate::i18n::message(cx, &error),
                });
                this.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                this.schedule_review(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn review_card(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        if self.review.is_empty() {
            return None;
        }
        let p = theme::palette(cx);
        let english = crate::i18n::is_english(cx);
        let blocked = self.busy || self.game.is_active(&self.name);
        let title = if english {
            format!(
                "Mods review: {} problem(s) the game would refuse",
                self.review.len()
            )
        } else {
            format!(
                "Revisión de mods: {} problema(s) que el juego rechazaría",
                self.review.len()
            )
        };
        let mut card = div()
            .id("instance-review")
            .debug_selector(|| "instance-review".into())
            .role(Role::Alert)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(rgb(p.warning))
            .bg(rgb(p.panel))
            .child(div().text_size(crate::ui::typography::sm()).child(title));
        for (index, finding) in self.review.iter().take(MAX_ROWS).enumerate() {
            let (text, actions): (String, Vec<Action>) = match finding {
                Finding::Missing {
                    requester,
                    file,
                    dependency,
                    version,
                } => {
                    let missing = Missing {
                        id: dependency.clone(),
                        version: version.clone(),
                        requester: Some(file.clone()),
                    };
                    let file = file.clone();
                    (
                        if english {
                            format!("“{requester}” needs “{dependency}”, which is not installed.")
                        } else {
                            format!("«{requester}» necesita «{dependency}», que no está instalado.")
                        },
                        vec![
                            (
                                if english {
                                    format!("Download {dependency}")
                                } else {
                                    format!("Descargar {dependency}")
                                },
                                Box::new(move |this: &mut Self, cx: &mut Context<Self>| {
                                    this.download_for_review(missing.clone(), cx)
                                }),
                            ),
                            (
                                if english {
                                    format!("Disable {requester}")
                                } else {
                                    format!("Desactivar {requester}")
                                },
                                Box::new(move |this: &mut Self, cx: &mut Context<Self>| {
                                    this.disable_for_review(file.clone(), cx)
                                }),
                            ),
                        ],
                    )
                }
                Finding::Incompatible {
                    first,
                    first_file,
                    second,
                    second_file,
                } => {
                    let (a, b) = (first_file.clone(), second_file.clone());
                    (
                        if english {
                            format!("“{first}” does not work with the installed “{second}”.")
                        } else {
                            format!("«{first}» no funciona con la versión instalada de «{second}».")
                        },
                        vec![
                            (
                                if english {
                                    format!("Disable {first}")
                                } else {
                                    format!("Desactivar {first}")
                                },
                                Box::new(move |this: &mut Self, cx: &mut Context<Self>| {
                                    this.disable_for_review(a.clone(), cx)
                                }),
                            ),
                            (
                                if english {
                                    format!("Disable {second}")
                                } else {
                                    format!("Desactivar {second}")
                                },
                                Box::new(move |this: &mut Self, cx: &mut Context<Self>| {
                                    this.disable_for_review(b.clone(), cx)
                                }),
                            ),
                        ],
                    )
                }
                Finding::Duplicate { id, files } => (
                    if english {
                        format!("“{id}” is installed more than once: {}.", files.join(", "))
                    } else {
                        format!(
                            "«{id}» está instalado más de una vez: {}.",
                            files.join(", ")
                        )
                    },
                    files
                        .iter()
                        .take(2)
                        .map(|file| {
                            let target = file.clone();
                            (
                                if english {
                                    format!("Disable {file}")
                                } else {
                                    format!("Desactivar {file}")
                                },
                                Box::new(move |this: &mut Self, cx: &mut Context<Self>| {
                                    this.disable_for_review(target.clone(), cx)
                                })
                                    as Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                            )
                        })
                        .collect(),
                ),
            };
            let mut row = div().flex().flex_wrap().items_center().gap_2().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.text))
                    .child(text),
            );
            for (action, (label, run)) in actions.into_iter().enumerate() {
                row = row.child(button(
                    ("instance-review-action", index * 4 + action),
                    label,
                    blocked,
                    move |this: &mut Self, _, cx| run(this, cx),
                    cx,
                ));
            }
            card = card.child(row);
        }
        if self.review.len() > MAX_ROWS {
            let more = self.review.len() - MAX_ROWS;
            card = card.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(if english {
                        format!("And {more} more.")
                    } else {
                        format!("Y {more} más.")
                    }),
            );
        }
        Some(card)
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
