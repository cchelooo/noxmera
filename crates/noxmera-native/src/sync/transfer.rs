//! Exports the Sync profiles to a file, and imports them from one or from an instance.
use super::*;
use noxmera_core::{
    InstanceStore,
    sync_transfer::{Component, Preview, Profile},
};

use crate::i18n::tr;
/// Choosing, and the drafts.
type Shown = (bool, Option<Vec<Draft>>);
#[derive(Clone)]
pub(super) struct Draft {
    preview: Preview,
    selected: bool,
}
pub(super) struct Transfer {
    focus: FocusHandle,
    /// The row under «Share a Sync configuration» (`zone`).
    row_focus: FocusHandle,
    component: Entity<Select>,
    selected: Component,
    instance: Entity<Select>,
    name: Option<String>,
    choosing: bool,
    drafts: Option<Vec<Draft>>,
    leaving: crate::ui::closing::Closing<Shown>,
    busy: bool,
    task: Option<Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}
impl Transfer {
    /// The window's dialog: what it is choosing or the drafts it read.
    pub(super) const SLOT: crate::ui::closing::Slot<SyncPanel, Shown> = crate::ui::closing::Slot {
        swap: |this, state| {
            let (choosing, drafts) = state.unwrap_or_default();
            let choosing = std::mem::replace(&mut this.transfer.choosing, choosing);
            let drafts = std::mem::replace(&mut this.transfer.drafts, drafts);
            (choosing || drafts.is_some()).then_some((choosing, drafts))
        },
        closing: |this| &mut this.transfer.leaving,
    };
    pub(super) fn new(cx: &mut Context<SyncPanel>) -> Self {
        let component = cx.new(|cx| Select::without_search("Sync configuration", cx));
        component.update(cx, |select, cx| {
            select.set_items(
                Component::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| OptionItem::new(i.to_string(), c.name().into()))
                    .collect(),
                Some("0".into()),
                cx,
            )
        });
        let instance = cx.new(|cx| Select::with_search("Instance", "Search instances…", cx));
        let subscriptions = vec![
            cx.subscribe(&component, |this, _, selected: &Selection, cx| {
                if let Ok(index) = selected.0.parse::<usize>()
                    && let Some(component) = Component::ALL.get(index)
                {
                    this.transfer.selected = *component;
                    cx.notify();
                }
            }),
            cx.subscribe(&instance, |this, _, selected: &Selection, cx| {
                if !this.transfer.choosing || this.transfer.busy {
                    return;
                }
                this.transfer.name = Some(selected.0.clone());
                this.transfer.drafts = None;
                this.read_instance_sync(cx);
            }),
        ];
        Self {
            focus: cx.focus_handle(),
            row_focus: cx.focus_handle(),
            component,
            selected: Component::Minecraft,
            instance,
            name: None,
            choosing: false,
            drafts: None,
            leaving: Default::default(),
            busy: false,
            task: None,
            _subscriptions: subscriptions,
        }
    }
}
impl SyncPanel {
    pub(super) fn transfer_active(&self) -> bool {
        self.transfer.choosing || self.transfer.drafts.is_some()
    }
    pub(super) fn focus_transfer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.transfer.focus.contains_focused(window, cx)
            && window.focused(cx) != Some(self.transfer.focus.clone())
        {
            self.transfer.focus.focus(window, cx);
        }
    }
    fn editors_open(&self, cx: &mut Context<Self>) -> bool {
        self.settings
            .is_some_and(|h| h.update(cx, |_, _, _| ()).is_ok())
            || self
                .sodium_mods
                .is_some_and(|h| h.update(cx, |_, _, _| ()).is_ok())
            || self
                .litematica
                .is_some_and(|h| h.update(cx, |_, _, _| ()).is_ok())
            || self
                .extras
                .is_some_and(|h| h.update(cx, |_, _, _| ()).is_ok())
            || self
                .xaero
                .is_some_and(|h| h.update(cx, |_, _, _| ()).is_ok())
            || self
                .recipes
                .values()
                .any(|h| h.update(cx, |_, _, _| ()).is_ok())
    }
    fn can_import(&mut self, cx: &mut Context<Self>) -> bool {
        if self.transfer.busy {
            return false;
        }
        if self.editors_open(cx) {
            self.error = Some(tr(
                cx,
                "Save and close the Sync settings windows before importing.",
                "Guarda y cierra las ventanas de ajustes de Sync antes de importar.",
            ));
            cx.notify();
            return false;
        }
        true
    }
    fn transfer_job<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.transfer.busy = true;
        self.error = None;
        self.transfer
            .instance
            .update(cx, |select, cx| select.set_disabled(true, cx));
        let work = cx.background_executor().spawn(async move { work() });
        self.transfer.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.transfer.busy = false;
                this.transfer
                    .instance
                    .update(cx, |select, cx| select.set_disabled(false, cx));
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(error) => this.error = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn export_sync(&mut self, cx: &mut Context<Self>) {
        if self.transfer.busy {
            return;
        }
        if self.editors_open(cx) {
            self.error = Some(tr(
                cx,
                "Save and close the Sync settings windows before exporting.",
                "Guarda y cierra las ventanas de ajustes de Sync antes de exportar.",
            ));
            cx.notify();
            return;
        }
        let component = self.transfer.selected;
        let paths = self.paths.clone();
        let prompt = cx.prompt_for_new_path(self.paths.root(), Some(&component.filename()));
        self.transfer.busy = true;
        self.transfer.task = Some(cx.spawn(async move |this, cx| {
            let result = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.transfer.busy = false;
                match result {
                    Ok(Ok(Some(path))) => this.transfer_job(
                        move || Profile::load(&paths, component)?.export(&path),
                        |this, (), cx| {
                            this.error = Some(tr(
                                cx,
                                "Sync configuration exported.",
                                "Configuración de Sync exportada.",
                            ));
                        },
                        cx,
                    ),
                    Ok(Ok(None)) => {}
                    _ => {
                        this.error = Some(tr(
                            cx,
                            "Could not open the file picker.",
                            "No se pudo abrir el selector de archivos.",
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn import_sync(&mut self, cx: &mut Context<Self>) {
        if !self.can_import(cx) {
            return;
        }
        let component = self.transfer.selected;
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(cx, "Import Sync", "Importar Sync").into()),
        });
        self.transfer.busy = true;
        self.transfer.task = Some(cx.spawn(async move |this, cx| {
            let result = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.transfer.busy = false;
                match result {
                    Ok(Ok(Some(files))) => {
                        if let Some(path) = files.into_iter().next() {
                            this.transfer_job(
                                move || Profile::import(&path, component),
                                move |this, profile, _| {
                                    this.transfer.choosing = false;
                                    this.transfer.drafts = Some(vec![Draft {
                                        selected: true,
                                        preview: Preview {
                                            component,
                                            found: vec![component.name().into()],
                                            result: Ok(profile),
                                        },
                                    }]);
                                },
                                cx,
                            );
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        this.error = Some(tr(
                            cx,
                            "Could not open the file picker.",
                            "No se pudo abrir el selector de archivos.",
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn choose_instance(&mut self, cx: &mut Context<Self>) {
        if !self.can_import(cx) {
            return;
        }
        let store = InstanceStore::new(self.paths.clone());
        self.transfer_job(
            move || store.list_summaries().map_err(|e| e.to_string()),
            |this, page, cx| {
                if page.instances.is_empty() {
                    this.error = Some(tr(
                        cx,
                        "No instances available.",
                        "No hay instancias disponibles.",
                    ));
                    return;
                }
                let mut items = page
                    .instances
                    .into_iter()
                    .map(|i| OptionItem::new(i.name.clone(), format!("{} | {}", i.name, i.version)))
                    .collect::<Vec<_>>();
                items.sort_by_cached_key(|item| item.label.to_lowercase());
                this.transfer.name = Some(items[0].value.clone());
                this.transfer.instance.update(cx, |select, cx| {
                    select.set_items(items, this.transfer.name.clone(), cx)
                });
                this.transfer.drafts = None;
                this.transfer.choosing = true;
                this.read_instance_sync(cx);
            },
            cx,
        );
    }
    fn read_instance_sync(&mut self, cx: &mut Context<Self>) {
        if self.transfer.busy {
            return;
        }
        let Some(name) = self.transfer.name.clone() else {
            return;
        };
        self.transfer.drafts = None;
        let store = InstanceStore::new(self.paths.clone());
        let game = self.game.clone();
        self.transfer_job(
            move || {
                let _reservation = game.reserve_modification(&name)?;
                noxmera_core::sync_transfer::from_instance(&store, &name)
            },
            |this, previews, _| {
                this.transfer.drafts = Some(
                    previews
                        .into_iter()
                        .map(|preview| Draft {
                            selected: preview.result.is_ok() && !preview.found.is_empty(),
                            preview,
                        })
                        .collect(),
                );
            },
            cx,
        );
    }
    fn save_imported_sync(&mut self, cx: &mut Context<Self>) {
        if !self.can_import(cx) {
            return;
        }
        let Some(drafts) = &self.transfer.drafts else {
            return;
        };
        let profiles = drafts
            .iter()
            .filter(|d| d.selected)
            .filter_map(|d| d.preview.result.as_ref().ok().cloned())
            .collect::<Vec<_>>();
        if profiles.is_empty() {
            return;
        }
        let paths = self.paths.clone();
        // Each profile is atomic. Report successes individually if disk IO fails partway.
        self.transfer_job(
            move || {
                Ok(profiles
                    .into_iter()
                    .map(|p| (p.component(), p.save(&paths)))
                    .collect::<Vec<_>>())
            },
            |this, results, cx| {
                let mut saved = 0;
                let mut errors = Vec::new();
                for (component, result) in results {
                    match result {
                        Ok(()) => {
                            saved += 1;
                            if let Some(drafts) = &mut this.transfer.drafts {
                                drafts.retain(|d| d.preview.component != component);
                            }
                        }
                        Err(error) => errors.push(format!("{}: {error}", component.name())),
                    }
                }
                if errors.is_empty() {
                    this.transfer.drafts = None;
                    this.transfer.choosing = false;
                }
                this.error = Some(format!(
                    "{} {saved}. {}{}",
                    tr(
                        cx,
                        "Sync configurations saved:",
                        "Configuraciones de Sync guardadas:"
                    ),
                    tr(
                        cx,
                        "Existing instances were kept.",
                        "Se conservaron las instancias existentes."
                    ),
                    if errors.is_empty() {
                        String::new()
                    } else {
                        format!("\n{}", errors.join("\n"))
                    }
                ));
            },
            cx,
        );
    }
    pub(super) fn transfer_footer(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let busy = self.transfer.busy;
        div()
            .mt_auto()
            .pt_4()
            .flex()
            .flex_col()
            .gap_3()
            .flex_shrink_0()
            .child(div().text_size(crate::ui::typography::sm()).child(tr(
                cx,
                "Share a Sync configuration",
                "Compartir una configuración de Sync",
            )))
            .child(
                crate::ui::zone::zone(div(), &self.transfer.row_focus)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(190.)).child(self.transfer.component.clone()))
                    .child(button(
                        "export-sync",
                        tr(cx, "Export sync", "Exportar sync"),
                        busy,
                        |this, _, cx| this.export_sync(cx),
                        cx,
                    ))
                    .child(button(
                        "import-sync",
                        tr(cx, "Import sync", "Importar sync"),
                        busy,
                        |this, _, cx| this.import_sync(cx),
                        cx,
                    ))
                    .child(button(
                        "import-instance-sync",
                        tr(cx, "Import from instance", "Importar desde instancia"),
                        busy,
                        |this, _, cx| this.choose_instance(cx),
                        cx,
                    )),
            )
            .when(busy, |d| {
                d.child(div().text_size(crate::ui::typography::sm()).child(tr(
                    cx,
                    "Working…",
                    "Procesando…",
                )))
            })
    }
    pub(super) fn transfer_modal(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.transfer.choosing && self.transfer.drafts.is_none() {
            return None;
        }
        let p = theme::palette(cx);
        let busy = self.transfer.busy;
        let has_drafts = self.transfer.drafts.is_some();
        let can_save = self
            .transfer
            .drafts
            .as_ref()
            .is_some_and(|rows| rows.iter().any(|d| d.selected && d.preview.result.is_ok()));
        let rows = self
            .transfer
            .drafts
            .as_ref()
            .map(|drafts| {
                drafts
                    .iter()
                    .enumerate()
                    .map(|(index, d)| {
                        let status = match &d.preview.result {
                            Err(error) => error.clone(),
                            Ok(_) if d.preview.found.is_empty() => tr(
                                cx,
                                "Not found | defaults",
                                "No encontrado | valores por defecto",
                            ),
                            Ok(_) => format!(
                                "{}: {}",
                                tr(cx, "Read", "Leído"),
                                d.preview.found.join(", ")
                            ),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(checkbox(
                                ("sync-preview", index),
                                d.preview.component.name(),
                                d.selected,
                                busy || d.preview.result.is_err(),
                                move |this, _, cx| {
                                    if let Some(d) = this
                                        .transfer
                                        .drafts
                                        .as_mut()
                                        .and_then(|rows| rows.get_mut(index))
                                    {
                                        d.selected = !d.selected;
                                        cx.notify();
                                    }
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .text_size(crate::ui::typography::sm())
                                    .text_color(rgb(p.muted))
                                    .child(crate::i18n::shown(cx, &status)),
                            )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let note = tr(
            cx,
            "Save replaces the selected Sync profiles. Components without settings to import start unchecked. Existing instances are only changed when you apply Sync to them.",
            "Guardar reemplaza los perfiles de Sync seleccionados. Los componentes sin ajustes para importar empiezan desmarcados. Las instancias existentes solo cambian cuando les aplicas Sync.",
        );
        let buttons = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .justify_end()
            .gap_2()
            .child(
                button(
                    "cancel-sync-import",
                    crate::i18n::text(cx, "Cancel"),
                    busy,
                    |this, _, cx| {
                        this.transfer.choosing = false;
                        this.transfer.drafts = None;
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(|| "cancel-sync-import".into()),
            )
            .when(has_drafts, |d| {
                d.child(
                    button(
                        "save-imported-sync",
                        tr(cx, "Save selected", "Guardar seleccionados"),
                        busy || !can_save,
                        |this, _, cx| this.save_imported_sync(cx),
                        cx,
                    )
                    .debug_selector(|| "save-imported-sync".into()),
                )
            });
        let dialog = div()
            .id("sync-transfer-dialog")
            .debug_selector(|| "sync-transfer-dialog".into())
            .w(px(620.))
            .max_w_full()
            .max_h_full()
            .p_4()
            .border_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.panel))
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_size(crate::ui::typography::lg()).child(tr(
                cx,
                "Import Sync",
                "Importar Sync",
            )))
            .when(self.transfer.choosing, |d| {
                d.child(self.transfer.instance.clone())
            })
            .child(div().text_size(crate::ui::typography::sm()).child(note))
            .child(
                div()
                    .id("sync-preview-list")
                    .min_h_0()
                    .overflow_y_scroll()
                    .with_scrollbars()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(rows),
            )
            .when(busy, |d| {
                d.child(div().text_size(crate::ui::typography::sm()).child(tr(
                    cx,
                    "Working…",
                    "Procesando…",
                )))
            })
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_size(crate::ui::typography::sm()).child(e)),
            )
            .child(buttons);
        Some(crate::ui::closing::untouchable(
            div()
                .id("sync-transfer-modal")
                .track_focus(&self.transfer.focus)
                .absolute()
                .inset_0()
                .p_4()
                .occlude()
                .child(crate::ui::panels::modal_dim(cx))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .on_action(cx.listener(|this, _: &crate::CloseWindow, _, cx| {
                    if !this.transfer.busy {
                        this.transfer.choosing = false;
                        this.transfer.drafts = None;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(crate::ui::motion::dialog(dialog, cx)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn init(cx: &mut gpui::TestAppContext, root: &std::path::Path) {
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root));
            crate::ui::input::init(cx);
            cx.bind_keys([gpui::KeyBinding::new("escape", crate::CloseWindow, None)]);
        });
    }
    #[gpui::test]
    fn instance_preview_cancel_and_selective_save_keep_source_and_other_profiles(
        cx: &mut gpui::TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        let store = InstanceStore::new(paths.clone());
        store
            .create(&noxmera_core::Instance::new(
                "Prepared".into(),
                "26.2".into(),
            ))
            .unwrap();
        store
            .create(&noxmera_core::Instance::new("Second".into(), "26.2".into()))
            .unwrap();
        std::fs::write(
            store.directory("Second").unwrap().join("options.txt"),
            "mouseSensitivity:0.25\n",
        )
        .unwrap();
        let source = store.directory("Prepared").unwrap().join("options.txt");
        std::fs::write(&source, "mouseSensitivity:0.75\n").unwrap();
        init(cx, temp.path());
        let view = cx.open_window(gpui::size(px(760.), px(620.)), |_, cx| {
            SyncPanel::new(paths.clone(), Default::default(), cx)
        });
        view.update(cx, |this, _, cx| this.choose_instance(cx))
            .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, _, _| {
            assert!(this.transfer.choosing && !this.transfer.busy);
            assert_eq!(this.transfer.name.as_deref(), Some("Prepared"));
            assert!(this.transfer.drafts.is_some());
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            let drafts = this.transfer.drafts.as_ref().unwrap();
            assert_eq!(drafts.len(), 9);
            assert!(drafts[0].selected);
            assert!(drafts[1..].iter().all(|d| !d.selected));
            assert!(drafts[1].preview.found.is_empty());
            assert!(
                noxmera_core::minecraft_settings::SettingsStore::new(paths.clone())
                    .load()
                    .unwrap()
                    .is_none()
            );
        })
        .unwrap();
        for language in [theme::Language::English, theme::Language::Spanish] {
            cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
            for (width, height) in [(560., 400.), (760., 620.)] {
                let size = gpui::size(px(width), px(height));
                gpui::VisualTestContext::from_window(view.into(), cx).simulate_resize(size);
                cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
                let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
                for id in [
                    "sync-transfer-dialog",
                    "cancel-sync-import",
                    "save-imported-sync",
                ] {
                    let bounds = visual.debug_bounds(id).unwrap();
                    assert!(
                        bounds.left() >= px(0.)
                            && bounds.right() <= size.width
                            && bounds.top() >= px(0.)
                            && bounds.bottom() <= size.height,
                        "{id}: {bounds:?} at {size:?}"
                    );
                }
            }
        }
        // Escape cancels only the preview; it must neither save nor close the launcher window.
        cx.simulate_keystrokes(view.into(), "escape");
        view.read_with(cx, |this, _| assert!(!this.transfer_active()))
            .unwrap();
        assert!(
            noxmera_core::minecraft_settings::SettingsStore::new(paths.clone())
                .load()
                .unwrap()
                .is_none()
        );
        view.update(cx, |this, _, cx| this.choose_instance(cx))
            .unwrap();
        cx.run_until_parked();
        // A real selector event reads the newly chosen instance without another action.
        view.update(cx, |this, _, cx| {
            this.transfer
                .instance
                .update(cx, |_, cx| cx.emit(Selection("Second".into())));
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert_eq!(this.transfer.name.as_deref(), Some("Second"));
            match this.transfer.drafts.as_ref().unwrap()[0]
                .preview
                .result
                .as_ref()
                .unwrap()
            {
                Profile::Minecraft(profile) => {
                    assert_eq!(profile.values["mouseSensitivity"], "0.25")
                }
                _ => panic!("Expected Minecraft preview"),
            }
        })
        .unwrap();
        view.update(cx, |this, _, cx| {
            for draft in this.transfer.drafts.as_mut().unwrap() {
                draft.selected = draft.preview.component == Component::Minecraft;
            }
            this.save_imported_sync(cx);
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(!this.transfer_active() && !this.transfer.busy)
        })
        .unwrap();
        assert_eq!(
            noxmera_core::minecraft_settings::SettingsStore::new(paths.clone())
                .load()
                .unwrap()
                .unwrap()
                .values["mouseSensitivity"],
            "0.25"
        );
        assert!(
            noxmera_core::sodium_settings::SettingsStore::new(paths)
                .load()
                .unwrap()
                .is_none()
        );
        assert_eq!(
            std::fs::read_to_string(source).unwrap(),
            "mouseSensitivity:0.75\n"
        );
    }
    #[gpui::test]
    fn open_editor_drafts_block_import_and_export_without_closing_or_replacing_them(
        cx: &mut gpui::TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(temp.path());
        init(cx, temp.path());
        let panel = cx.open_window(gpui::size(px(760.), px(620.)), |_, cx| {
            SyncPanel::new(paths.clone(), Default::default(), cx)
        });
        let editor = cx.open_window(gpui::size(px(760.), px(620.)), |_, cx| {
            MinecraftSettings::new(SettingsStore::new(paths), Default::default(), cx)
        });
        cx.run_until_parked();
        editor
            .update(cx, |this, _, _| {
                this.profile
                    .values
                    .insert("mouseSensitivity".into(), "0.25".into());
            })
            .unwrap();
        panel
            .update(cx, |this, _, cx| {
                this.settings = Some(editor);
                this.choose_instance(cx);
                assert!(!this.transfer.busy && !this.transfer_active() && this.error.is_some());
                this.export_sync(cx);
                assert!(!this.transfer.busy && this.error.is_some());
            })
            .unwrap();
        editor
            .read_with(cx, |this, _| {
                assert_eq!(this.profile.values["mouseSensitivity"], "0.25")
            })
            .unwrap();
    }
}
