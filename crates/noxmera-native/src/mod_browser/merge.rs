//! Adding a modpack to an instance that already exists. The pack is first installed whole in a
//! temporary [`Workspace`]; comparing it with the instance gives a [`Plan`], and nothing
//! changes in the instance until the player has reviewed it.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Div, div, px, rgb, uniform_list};
use mod_catalog::modpack::merge::{Plan, Workspace};
mod conflicts;
mod review;
mod window;
pub(super) use window::MergeWindow;
#[cfg(test)]
mod tests;

pub(super) struct Session {
    instances: Vec<noxmera_core::Instance>,
    /// Positions in `instances` that match the search.
    visible: Vec<usize>,
    query: Entity<TextInput>,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    target: Option<String>,
    choice: ChosenMod,
    file: mod_catalog::DownloadFile,
    optional: bool,
    /// Ready to review. Until then the window shows the list of instances.
    pub(super) plan: Option<Plan>,
    scroll: UniformListScrollHandle,
    cards_scroll: UniformListScrollHandle,
    rows: Vec<review::Row>,
    icons: Vec<Option<Arc<gpui::RenderImage>>>,
    icon_task: Option<gpui::Task<()>>,
    show_installed: bool,
    show_files: bool,
    /// The conflicts dialog is open.
    conflicts_open: bool,
    searches: Vec<(mod_catalog::modpack::merge::Conflict, conflicts::Search)>,
    _selection: Subscription,
}
impl Session {
    fn compatible(&self, instance: &noxmera_core::Instance) -> bool {
        (self.game_versions.is_empty() || self.game_versions.contains(&instance.version))
            && (self.loaders.is_empty()
                || instance
                    .loader
                    .as_ref()
                    .is_some_and(|loader| self.loaders.contains(loader)))
    }
}

enum Downloaded {
    Modrinth(Workspace, Box<noxmera_core::Instance>),
    CurseForge(Workspace, Box<mod_catalog::modpack::PreparedCurseForgePack>),
}

impl ModBrowser {
    /// Closes the window and deletes the workspace, away from the interface thread: a pack
    /// can have thousands of files.
    pub(super) fn dismiss_merge(&mut self, cx: &mut gpui::App) {
        if let Some(handle) = self.merge_window.take() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
        let mut session = self.merge.take();
        if let Some(session) = &mut session {
            review::release_icons(std::mem::take(&mut session.icons), cx);
        }
        let plan = session.and_then(|mut session| session.plan.take());
        let workspace = self.merge_workspace.take();
        if plan.is_some() || workspace.is_some() {
            cx.background_executor()
                .spawn(async move {
                    drop(plan);
                    drop(workspace);
                })
                .detach();
        }
    }
    pub(super) fn open_merge(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.merge_window
            && handle.entity(cx).is_ok()
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
            return;
        }
        if self.working || self.merge.is_some() {
            return;
        }
        let (Some(project), Some(release), Some(explorer)) =
            (&self.selected, self.selected_release(), &self.explorer)
        else {
            return;
        };
        let Some(file) = release.file.clone() else {
            return;
        };
        let choice = ChosenMod {
            provider: self.provider,
            project: project.id.clone(),
            version: release.id.clone(),
            title: project.title.clone(),
            icon: project.icon.clone(),
        };
        let game_versions = release.game_versions.clone();
        let loaders = release.loaders.clone();
        let target = explorer
            .selected
            .and_then(|i| explorer.instances.get(i))
            .map(|i| i.name.clone());
        let optional = explorer.include_optional;
        let instances = explorer.instances.clone();
        let query = cx.new(|cx| TextInput::new("Search instances…", 256, cx));
        let subscription = cx.observe(&query, |this, query, cx| {
            let value = query.read(cx).value().trim().to_lowercase();
            if let Some(session) = &mut this.merge {
                session.visible = session
                    .instances
                    .iter()
                    .enumerate()
                    .filter(|(_, instance)| instance.name.to_lowercase().contains(&value))
                    .map(|(index, _)| index)
                    .collect();
                session
                    .cards_scroll
                    .scroll_to_item(0, gpui::ScrollStrategy::Top);
                cx.notify();
            }
        });
        self.merge = Some(Session {
            visible: (0..instances.len()).collect(),
            instances,
            query,
            game_versions,
            loaders,
            target,
            choice,
            file,
            optional,
            plan: None,
            scroll: UniformListScrollHandle::new(),
            cards_scroll: UniformListScrollHandle::new(),
            rows: vec![],
            icons: vec![],
            icon_task: None,
            show_installed: false,
            show_files: false,
            conflicts_open: false,
            searches: vec![],
            _selection: subscription,
        });
        if let Some(session) = &mut self.merge {
            session.target = session.target.take().filter(|name| {
                session
                    .instances
                    .iter()
                    .any(|i| &i.name == name && session.compatible(i))
            });
        }
        self.status = None;
        self.pack_success = None;
        self.show_merge_window(cx);
        cx.notify();
    }

    pub(super) fn cancel_merge(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = &self.download_control {
            control.abort();
        }
        let pending = self.pending_pack.take();
        if pending.is_some() && self.download_control.is_none() {
            self.working = false;
        }
        cx.background_executor()
            .spawn(async move {
                drop(pending);
            })
            .detach();
        self.dismiss_merge(cx);
        self.status = None;
        cx.notify();
    }

    fn prepare_merge(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(session) = &self.merge else {
            return;
        };
        let Some(target) = session.target.clone() else {
            return;
        };
        if self.game.is_active(&target) {
            self.status = Some("Cierra el juego antes de preparar la combinación".into());
            cx.notify();
            return;
        }
        let (choice, file, optional) = (
            session.choice.clone(),
            session.file.clone(),
            session.optional,
        );
        let (store, api) = (self.store.clone(), self.api.clone());
        self.start_download(
            move |control, progress| async move {
                let workspace = tokio::task::spawn_blocking(move || Workspace::new(&store, target))
                    .await
                    .map_err(|_| "No se pudo preparar el destino")??;
                if choice.provider == Provider::CurseForge {
                    let pack = mod_catalog::modpack::prepare_curseforge(
                        api.ok_or("Catálogo no disponible")?,
                        workspace.store.clone(),
                        choice,
                        file,
                        optional,
                        control,
                        progress,
                    )
                    .await?;
                    Ok(Downloaded::CurseForge(workspace, Box::new(pack)))
                } else {
                    let instance = mod_catalog::modpack::install(
                        workspace.store.clone(),
                        choice,
                        file,
                        optional,
                        control,
                        progress,
                    )
                    .await?;
                    Ok(Downloaded::Modrinth(workspace, Box::new(instance)))
                }
            },
            |this, result, cx| match result {
                // Closed while downloading.
                result if this.merge.is_none() => {
                    cx.background_executor()
                        .spawn(async move {
                            drop(result);
                        })
                        .detach();
                }
                Ok(Downloaded::Modrinth(workspace, instance)) => {
                    this.review_merge(workspace, *instance, cx)
                }
                Ok(Downloaded::CurseForge(workspace, pack)) => {
                    this.merge_workspace = Some(workspace);
                    this.accept_curseforge_pack(*pack, cx);
                }
                Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
            },
            cx,
        );
    }

    pub(super) fn review_merge(
        &mut self,
        workspace: Workspace,
        instance: noxmera_core::Instance,
        cx: &mut Context<Self>,
    ) {
        if self.merge.is_none() {
            cx.background_executor()
                .spawn(async move {
                    drop(workspace);
                })
                .detach();
            return;
        }
        let store = self.store.clone();
        self.start_download(
            move |control, _| async move {
                let java =
                    noxmera_core::game::runtime_requirement(store.paths(), &instance.version)
                        .await?
                        .major;
                tokio::task::spawn_blocking(move || {
                    workspace.review(&store, &instance, java, &control)
                })
                .await
                .map_err(|_| "No se pudo revisar el modpack")?
            },
            |this, result, cx| {
                this.status = None;
                match result {
                    Ok(plan) => {
                        if let Some(session) = &mut this.merge {
                            session.plan = Some(plan);
                            session.scroll = UniformListScrollHandle::new();
                            this.rebuild_merge_rows();
                            this.load_merge_icons(cx);
                        } else {
                            cx.background_executor()
                                .spawn(async move {
                                    drop(plan);
                                })
                                .detach();
                        }
                    }
                    Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
                }
            },
            cx,
        );
    }

    pub(super) fn apply_merge(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(session) = &mut self.merge else {
            return;
        };
        if session.plan.as_ref().is_none_or(|p| !p.errors.is_empty()) {
            return;
        }
        let plan = session.plan.take().unwrap();
        let store = self.store.clone();
        let game = self.game.clone();
        self.start_download(
            move |control, _| async move {
                tokio::task::spawn_blocking(move || {
                    let _reservation = game.reserve_modification(&plan.target)?;
                    plan.apply(&store, &control)
                })
                .await
                .map_err(|_| "No se pudo combinar el modpack")?
            },
            |this, result, cx| match result {
                Ok(instance) => {
                    this.dismiss_merge(cx);
                    this.status = None;
                    this.pack_success = Some(crate::i18n::localized_format!(
                        cx,
                        "Modpack added to {name}.",
                        "Modpack añadido a {name}.",
                        name = instance.name
                    ));
                    cx.emit(BrowserEvent::Installed(1, None));
                    this.refresh_instances(cx);
                }
                Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
            },
            cx,
        );
    }

    pub(super) fn merge_panel(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let session = self.merge.as_ref().unwrap();
        let p = theme::palette(cx);
        let title = crate::i18n::localized_format!(
            cx,
            "Add {pack} to an existing instance",
            "Añadir {pack} a una instancia existente",
            pack = session.choice.title
        );
        let hint = crate::i18n::localized_format!(
            cx,
            "Choose an instance with the same Minecraft version and modloader. Review the changes before applying them.",
            "Elige una instancia con la misma versión de Minecraft y modloader. Revisa los cambios antes de aplicarlos."
        );
        let mut panel = div()
            .debug_selector(|| "pack-merge-panel".into())
            .flex_1()
            .min_h(px(180.))
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(gpui::FontWeight::BOLD).child(title))
            .child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(hint),
            );
        if session.plan.is_none() {
            // Cards of 140 px with a gap of 12.
            let columns = ((width + 12.) / 152.).floor().max(1.) as usize;
            let rows = session.visible.len().div_ceil(columns);
            panel = panel.child(session.query.clone()).child(
                uniform_list(
                    "merge-instance-grid",
                    rows,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let Some(session) = &this.merge else {
                            return vec![];
                        };
                        let p = theme::palette(cx);
                        range
                            .map(|row| {
                                let mut cards = div().h(px(152.)).w_full().flex().gap_3();
                                for &index in
                                    session.visible.iter().skip(row * columns).take(columns)
                                {
                                    let instance = &session.instances[index];
                                    let selected =
                                        session.target.as_deref() == Some(&instance.name);
                                    let disabled = this.working
                                        || !session.compatible(instance)
                                        || this.game.is_active(&instance.name);
                                    let name = instance.name.clone();
                                    cards = cards.child(
                                        control(
                                            ("merge-instance", index),
                                            format!(
                                                "{} | {} | {}",
                                                instance.name,
                                                instance.version,
                                                instance.loader.as_deref().unwrap_or("Vanilla")
                                            ),
                                            disabled,
                                            move |this: &mut Self, _, cx| {
                                                if let Some(session) = &mut this.merge {
                                                    session.target = Some(name.clone());
                                                    this.status = None;
                                                    cx.notify();
                                                }
                                            },
                                            cx,
                                        )
                                        .debug_selector(move || format!("merge-instance-{index}"))
                                        .aria_selected(selected)
                                        .size(px(140.))
                                        .p_2()
                                        .flex_shrink_0()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .map(|card| {
                                            crate::ui::motion::card(
                                                card,
                                                &instance.name,
                                                selected,
                                                p.panel,
                                                cx,
                                            )
                                        })
                                        .when(disabled, |card| card.opacity(0.45))
                                        .child(
                                            crate::instance_icons::render(
                                                instance.icon.as_deref(),
                                                instance.loader.as_deref(),
                                                72.,
                                                cx,
                                            )
                                            .debug_selector(move || {
                                                format!("merge-instance-icon-{index}")
                                            }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_center()
                                                .map(crate::ui::typography::title(
                                                    crate::ui::typography::DISPLAY_CARD,
                                                    14.,
                                                    cx,
                                                ))
                                                .truncate()
                                                .child(instance.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_center()
                                                .text_size(crate::ui::typography::xs())
                                                .text_color(rgb(p.muted))
                                                .truncate()
                                                .child(format!(
                                                    "{} {}",
                                                    instance.version,
                                                    instance.loader.as_deref().unwrap_or("Vanilla")
                                                )),
                                        ),
                                    );
                                }
                                cards
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .with_tracked_scrollbars(&session.cards_scroll)
                .flex_1()
                .min_h_0(),
            );
            if rows == 0 {
                panel = panel.child(div().text_size(crate::ui::typography::xs()).child(
                    crate::i18n::localized_format!(
                        cx,
                        "No matching instances",
                        "No hay instancias que coincidan"
                    ),
                ));
            }
        } else if let Some(instance) = session
            .target
            .as_ref()
            .and_then(|name| session.instances.iter().find(|i| &i.name == name))
        {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(crate::instance_icons::render(
                        instance.icon.as_deref(),
                        instance.loader.as_deref(),
                        40.,
                        cx,
                    ))
                    .child(div().min_w_0().flex_1().truncate().child(format!(
                        "{} | {} | {}",
                        instance.name,
                        instance.version,
                        instance.loader.as_deref().unwrap_or("Vanilla")
                    ))),
            );
        }
        if let Some(target) = session.target.as_ref().filter(|_| session.plan.is_none()) {
            panel = panel.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::localized_format!(
                        cx,
                        "Selected instance: {name}",
                        "Instancia seleccionada: {name}",
                        name = target
                    )),
            );
        }
        if session.plan.is_some() {
            panel = self.merge_review(panel, cx);
        }
        panel
    }
    pub(super) fn merge_actions(&self, cx: &mut Context<Self>) -> Div {
        let session = self.merge.as_ref().unwrap();
        let ready = session.plan.as_ref().is_some_and(|p| p.errors.is_empty());
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                button(
                    "pack-merge-cancel",
                    crate::i18n::text(cx, "Cancel"),
                    self.working && self.download_control.is_some(),
                    |this, _, cx| {
                        this.cancel_merge(cx);
                    },
                    cx,
                )
                .map(view::compact_action)
                .debug_selector(|| "pack-merge-cancel".into()),
            )
            .when(session.plan.is_none(), |row| {
                row.child(
                    button(
                        "pack-merge-prepare",
                        crate::i18n::localized_format!(
                            cx,
                            "Prepare and review",
                            "Preparar y revisar"
                        ),
                        self.working || session.target.is_none() || session.plan.is_some(),
                        |this, _, cx| this.prepare_merge(cx),
                        cx,
                    )
                    .map(view::compact_action)
                    .debug_selector(|| "pack-merge-prepare".into()),
                )
            })
            .when(session.plan.is_some(), |row| {
                row.child(
                    button(
                        "pack-merge-apply",
                        crate::i18n::localized_format!(
                            cx,
                            "Apply to instance",
                            "Aplicar a la instancia"
                        ),
                        self.working || !ready,
                        |this, _, cx| this.request_apply_merge(cx),
                        cx,
                    )
                    .map(view::compact_action)
                    .debug_selector(|| "pack-merge-apply".into()),
                )
            })
    }
}
