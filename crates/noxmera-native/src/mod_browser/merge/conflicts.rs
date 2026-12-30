//! The conflicts dialog: Apply opens it when mods of the result do not work together.
//! Every conflict shows the fixes the core checked (leave a mod out, take the other
//! version, turn an instance mod off), a Modrinth search for a version that fits, and
//! the window can still apply as it is, after this warning.
use super::*;
use mod_catalog::modpack::merge::{Conflict, Fix, Found, ModStatus, Party, Review};

/// A Modrinth search started from the dialog, kept with the conflict it was for.
pub(super) enum Search {
    Running,
    Found(Found),
    Nothing,
}

fn party_label(review: &Review, party: &Party) -> String {
    if party.candidate.is_none() {
        let known = match party.id.as_str() {
            "minecraft" => Some("Minecraft"),
            "java" => Some("Java"),
            "fabricloader" => Some("Fabric Loader"),
            "quilt_loader" => Some("Quilt Loader"),
            "forge" => Some("Forge"),
            "neoforge" => Some("NeoForge"),
            _ => None,
        };
        if let Some(known) = known {
            return known.into();
        }
    }
    review.party_name(party)
}

/// One line per conflict, with the names the user sees in the list.
pub(super) fn conflict_text(cx: &gpui::App, review: &Review, conflict: &Conflict) -> String {
    let name = |party: &Party| party_label(review, party);
    match conflict {
        Conflict::Breaks { by, with } => crate::i18n::localized_format!(
            cx,
            "{a} {va} doesn't work with {b} {vb}",
            "{a} {va} no funciona con {b} {vb}",
            a = name(by),
            va = by.version,
            b = name(with),
            vb = with.version
        ),
        Conflict::Version {
            by, range, found, ..
        } => crate::i18n::localized_format!(
            cx,
            "{a} needs {b} {range}, and it would get {vb}",
            "{a} necesita {b} {range} y tendría {vb}",
            a = name(by),
            b = name(found),
            range = range.join(" | "),
            vb = found.version
        ),
        Conflict::Missing { by, id, .. } => crate::i18n::localized_format!(
            cx,
            "{a} needs {id}, and neither your instance nor the pack has it",
            "{a} necesita {id} y ni tu instancia ni el pack lo tienen",
            a = name(by)
        ),
        Conflict::Duplicate { id, parties } => crate::i18n::localized_format!(
            cx,
            "Two files would load {id}: {names}",
            "Dos archivos cargarían {id}: {names}",
            names = parties.iter().map(name).collect::<Vec<_>>().join(", ")
        ),
    }
}

fn fix_label(cx: &gpui::App, review: &Review, fix: &Fix) -> String {
    match *fix {
        Fix::Skip { item } => crate::i18n::localized_format!(
            cx,
            "Don't add {name}",
            "No añadir {name}",
            name = review.mods[item].name
        ),
        Fix::Choose { item, pack: true } => crate::i18n::localized_format!(
            cx,
            "Use the pack's {name} {version}",
            "Usar {name} {version} del pack",
            name = review.mods[item].name,
            version = review.mods[item].pack.version
        ),
        Fix::Choose { item, pack: false } => {
            let version = match &review.mods[item].status {
                ModStatus::Choice { mine, .. } => mine
                    .first()
                    .map(|side| side.version.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            crate::i18n::localized_format!(
                cx,
                "Keep your {name} {version}",
                "Mantener tu {name} {version}",
                name = review.mods[item].name
            )
        }
        Fix::Disable { candidate } => crate::i18n::localized_format!(
            cx,
            "Turn off {name}",
            "Desactivar {name}",
            name = review.candidate_name(candidate)
        ),
    }
}

impl ModBrowser {
    /// Apply checks the result first: with conflicts, the dialog comes up instead.
    pub(super) fn request_apply_merge(&mut self, cx: &mut Context<Self>) {
        let conflicted = self
            .merge
            .as_ref()
            .and_then(|session| session.plan.as_ref())
            .and_then(|plan| plan.review.as_ref())
            .is_some_and(|review| review.issue.is_some());
        if conflicted {
            if let Some(session) = &mut self.merge {
                session.conflicts_open = true;
            }
            cx.notify();
        } else {
            self.apply_merge(cx);
        }
    }
    fn close_merge_conflicts(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.merge {
            session.conflicts_open = false;
        }
        cx.notify();
    }
    fn merge_fix(&mut self, fix: Fix, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.fix(&fix);
            self.rebuild_merge_rows();
            cx.notify();
        }
    }
    fn merge_enable(&mut self, candidate: usize, cx: &mut Context<Self>) {
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.enable(candidate);
            cx.notify();
        }
    }
    fn merge_remove_loader(&mut self, cx: &mut Context<Self>) {
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.remove_loader_override();
            cx.notify();
        }
    }
    fn merge_remove_replacement(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.remove_replacement(index);
            self.rebuild_merge_rows();
            cx.notify();
        }
    }
    /// Looks on Modrinth for a version that removes the conflict, downloading and
    /// checking each candidate; the progress bar of the window shows it.
    fn search_merge_version(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(session) = &mut self.merge else {
            return;
        };
        let Some(plan) = &session.plan else {
            return;
        };
        let (Some(review), Some(search), Some(api)) = (
            plan.review.as_ref(),
            plan.version_search(index),
            self.api.clone(),
        ) else {
            return;
        };
        let Some(conflict) = review.conflicts.get(index).cloned() else {
            return;
        };
        session.searches.retain(|(other, _)| other != &conflict);
        session.searches.push((conflict.clone(), Search::Running));
        self.start_download(
            move |control, _| async move { search.run(&api, &control).await },
            move |this, result, cx| {
                this.status = None;
                let Some(session) = &mut this.merge else {
                    return;
                };
                let state = match result {
                    Ok(Some(found)) => Search::Found(found),
                    Ok(None) => Search::Nothing,
                    Err(error) => {
                        this.status = Some(crate::i18n::catalog_error(cx, &error));
                        Search::Nothing
                    }
                };
                if let Some(entry) = session.searches.iter_mut().find(|(c, _)| c == &conflict) {
                    entry.1 = state;
                }
                cx.notify();
            },
            cx,
        );
    }
    fn use_merge_found(&mut self, conflict: Conflict, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(session) = &mut self.merge else {
            return;
        };
        let Some(position) = session
            .searches
            .iter()
            .position(|(c, state)| c == &conflict && matches!(state, Search::Found(_)))
        else {
            return;
        };
        let (_, Search::Found(found)) = session.searches.remove(position) else {
            return;
        };
        if let Some(plan) = &mut session.plan
            && let Err(error) = plan.use_found(found)
        {
            self.status = Some(crate::i18n::catalog_error(cx, &error));
        }
        self.rebuild_merge_rows();
        cx.notify();
    }

    /// The warning line of the review: how many conflicts and a way to see them.
    pub(super) fn merge_conflicts_line(&self, review: &Review, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let count = review.conflicts.len().max(1);
        div()
            .debug_selector(|| "pack-merge-issue".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(if count == 1 {
                        crate::i18n::localized_format!(
                            cx,
                            "1 conflict between mods: Minecraft may not start.",
                            "1 conflicto entre mods: puede que Minecraft no arranque."
                        )
                    } else {
                        crate::i18n::localized_format!(
                            cx,
                            "{count} conflicts between mods: Minecraft may not start.",
                            "{count} conflictos entre mods: puede que Minecraft no arranque."
                        )
                    }),
            )
            .child(
                button(
                    "pack-merge-see-conflicts",
                    crate::i18n::localized_format!(cx, "See conflicts", "Ver conflictos"),
                    self.working,
                    |this, _, cx| {
                        if let Some(session) = &mut this.merge {
                            session.conflicts_open = true;
                        }
                        cx.notify();
                    },
                    cx,
                )
                .map(view::compact_action),
            )
    }

    /// The dialog over the merge window, while it is open.
    pub(super) fn merge_conflicts_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Deferred> {
        let session = self.merge.as_ref()?;
        if !session.conflicts_open {
            return None;
        }
        let review = session.plan.as_ref()?.review.as_ref()?;
        let p = theme::palette(cx);
        let busy = self.working;
        let solved = review.issue.is_none();
        let mut list = div().flex().flex_col().gap_2();
        for (index, conflict) in review.conflicts.iter().enumerate() {
            let mut actions = div().flex().flex_wrap().gap_2();
            for (fix_index, fix) in review.fixes[index].iter().enumerate() {
                let fix = fix.clone();
                actions = actions.child(
                    button(
                        ("merge-fix", index * 16 + fix_index),
                        fix_label(cx, review, &fix),
                        busy,
                        move |this, _, cx| this.merge_fix(fix.clone(), cx),
                        cx,
                    )
                    .debug_selector(move || format!("merge-fix-{index}-{fix_index}"))
                    .map(view::compact_action),
                );
            }
            let search = session
                .searches
                .iter()
                .find(|(c, _)| c == conflict)
                .map(|(_, state)| state);
            match search {
                Some(Search::Found(found)) => {
                    let conflict = conflict.clone();
                    actions = actions.child(
                        crate::ui::button::accent_button(
                            ("merge-use-found", index),
                            if found.is_loader() {
                                crate::i18n::localized_format!(
                                    cx,
                                    "Use {name} {version}",
                                    "Usar {name} {version}",
                                    name = found.name,
                                    version = found.version
                                )
                            } else {
                                crate::i18n::localized_format!(
                                    cx,
                                    "Download {name} {version}",
                                    "Descargar {name} {version}",
                                    name = found.name,
                                    version = found.version
                                )
                            },
                            busy,
                            move |this, _, cx| this.use_merge_found(conflict.clone(), cx),
                            cx,
                        )
                        .map(view::compact_action),
                    );
                }
                Some(Search::Running) => {
                    actions = actions.child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(crate::i18n::localized_format!(
                                cx,
                                "Looking for a version that fits…",
                                "Buscando una versión que sirva…"
                            )),
                    );
                }
                Some(Search::Nothing) => {
                    actions = actions.child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(crate::i18n::localized_format!(
                                cx,
                                "No version on Modrinth fixes it",
                                "Ninguna versión de Modrinth lo arregla"
                            )),
                    );
                }
                None if session
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.version_search(index).is_some()) =>
                {
                    actions = actions.child(
                        button(
                            ("merge-search", index),
                            crate::i18n::localized_format!(
                                cx,
                                "Find a version that fits",
                                "Buscar una versión que sirva"
                            ),
                            busy || self.api.is_none(),
                            move |this, _, cx| this.search_merge_version(index, cx),
                            cx,
                        )
                        .map(view::compact_action),
                    );
                }
                None => {}
            }
            list = list.child(
                div()
                    .debug_selector(move || format!("merge-conflict-{index}"))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_1()
                    .border_color(rgb(p.border))
                    .bg(rgb(p.panel))
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .child(conflict_text(cx, review, conflict)),
                    )
                    .child(actions),
            );
        }
        if review.conflicts.is_empty()
            && let Some(issue) = &review.issue
        {
            list = list.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.warning))
                    .child(review::issue_text(cx, issue)),
            );
        }
        // What the dialog changed, each with a way back.
        let mut changes = div().flex().flex_col().gap_1();
        for (candidate, name) in review.disabled() {
            changes = changes.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::typography::xs())
                            .child(crate::i18n::localized_format!(
                                cx,
                                "{name} will be turned off (.disabled)",
                                "{name} quedará desactivado (.disabled)"
                            )),
                    )
                    .child(
                        button(
                            ("merge-enable", candidate),
                            crate::i18n::localized_format!(cx, "Undo", "Deshacer"),
                            busy,
                            move |this, _, cx| this.merge_enable(candidate, cx),
                            cx,
                        )
                        .map(view::compact_action),
                    ),
            );
        }
        if let Some(version) = &review.loader_override {
            changes = changes.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::typography::xs())
                            .child(crate::i18n::localized_format!(
                                cx,
                                "The instance will use loader version {version}",
                                "La instancia usará la versión {version} del loader"
                            )),
                    )
                    .child(
                        button(
                            "merge-unloader",
                            crate::i18n::localized_format!(cx, "Undo", "Deshacer"),
                            busy,
                            |this, _, cx| this.merge_remove_loader(cx),
                            cx,
                        )
                        .map(view::compact_action),
                    ),
            );
        }
        for (index, replacement) in review.replacements.iter().enumerate() {
            changes = changes.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::typography::xs())
                            .child(crate::i18n::localized_format!(
                                cx,
                                "{name} {version} from Modrinth replaces the other versions",
                                "{name} {version} de Modrinth reemplaza las otras versiones",
                                name = replacement.name,
                                version = replacement.version
                            )),
                    )
                    .child(
                        button(
                            ("merge-unreplace", index),
                            crate::i18n::localized_format!(cx, "Undo", "Deshacer"),
                            busy,
                            move |this, _, cx| this.merge_remove_replacement(index, cx),
                            cx,
                        )
                        .map(view::compact_action),
                    ),
            );
        }
        let viewport = window.viewport_size();
        let panel = div()
            .id("merge-conflicts")
            .debug_selector(|| "merge-conflicts".into())
            .role(gpui::Role::Dialog)
            .occlude()
            .w((viewport.width - px(32.)).min(px(620.)))
            .max_h(viewport.height - px(32.))
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .bg(rgb(p.background))
            .border_1()
            .border_color(rgb(p.border))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().text_size(crate::ui::typography::lg()).child(if solved {
                crate::i18n::localized_format!(cx, "No conflicts left", "Ya no hay conflictos")
            } else {
                crate::i18n::localized_format!(
                    cx,
                    "These mods don't work together",
                    "Estos mods no funcionan juntos"
                )
            }))
            .child(div().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(if solved {
                crate::i18n::localized_format!(
                    cx,
                    "The result can load. Apply it, or go back to the review.",
                    "El resultado puede arrancar. Aplícalo o vuelve a la revisión."
                )
            } else {
                crate::i18n::localized_format!(
                    cx,
                    "As it is, Minecraft will most likely not start. Choose what to do with each conflict, or apply anyway.",
                    "Así, lo más probable es que Minecraft no arranque. Elige qué hacer con cada conflicto o aplica igual."
                )
            }))
            .child(
                div()
                    .id("merge-conflicts-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .with_scrollbars()
                    .child(list),
            )
            .child(changes)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        button(
                            "merge-conflicts-back",
                            crate::i18n::localized_format!(cx, "Back to the review", "Volver a la revisión"),
                            false,
                            |this, _, cx| this.close_merge_conflicts(cx),
                            cx,
                        )
                        .debug_selector(|| "merge-conflicts-back".into())
                        .map(view::compact_action),
                    )
                    .child(if solved {
                        crate::ui::button::accent_button(
                            "merge-conflicts-apply",
                            crate::i18n::localized_format!(cx, "Apply", "Aplicar"),
                            busy,
                            |this, _, cx| {
                                this.close_merge_conflicts(cx);
                                this.apply_merge(cx);
                            },
                            cx,
                        )
                        .debug_selector(|| "merge-conflicts-apply".into())
                        .map(view::compact_action)
                    } else {
                        button(
                            "merge-conflicts-apply",
                            crate::i18n::localized_format!(cx, "Apply anyway", "Aplicar igual"),
                            busy,
                            |this, _, cx| {
                                this.close_merge_conflicts(cx);
                                this.apply_merge(cx);
                            },
                            cx,
                        )
                        .debug_selector(|| "merge-conflicts-apply".into())
                        .map(view::compact_action)
                    }),
            );
        Some(
            crate::ui::closing::deferred(
                div()
                    .id("merge-conflicts-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(crate::ui::motion::dialog(panel, cx)),
            )
            .priority(2),
        )
    }
}
