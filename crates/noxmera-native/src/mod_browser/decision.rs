//! What to do when a downloaded plan would stop other mods from working, or would replace
//! a copy that the list did not announce. Shown in the same window as the list; nothing
//! has been changed yet, and closing it changes nothing.
use super::{review::DownloadReview, *};
use crate::i18n::{localized_format, tr};
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Div, Role, div, rgb};
use noxmera_core::{
    mod_catalog::{Change, PlannedMod, Replaced},
    mods::review::Problem,
};

/// `Sodium | 0.6.0 → 0.6.5`, or the version alone for a mod that was not there.
pub(crate) fn change_line(item: &PlannedMod, cx: &gpui::App) -> String {
    let title = &item.choice.title;
    let new = &item.version_name;
    let Some(old) = item.replaces.first() else {
        return localized_format!(cx, "{title} | {new} (new)", "{title} | {new} (nuevo)");
    };
    let mut line = match old.version.as_str() {
        "" => format!("{title} | {new}"),
        old => format!("{title} | {old} → {new}"),
    };
    if item.change() == Some(Change::Downgrade) {
        line += &tr(cx, " (older version)", " (versión anterior)");
    }
    if item.stays_disabled() {
        line += &tr(cx, " (stays disabled)", " (seguirá desactivado)");
    }
    line
}
fn copy_line(title: &str, copy: &Replaced, cx: &gpui::App) -> String {
    let version = match copy.version.as_str() {
        "" => tr(cx, "unknown version", "versión desconocida"),
        version => version.to_owned(),
    };
    let off = if copy.enabled {
        String::new()
    } else {
        tr(cx, " (disabled)", " (desactivado)")
    };
    format!("{title} | {version} | {}{off}", copy.file_name)
}

/// The texts of the question, taken from the decision before drawing.
pub(super) struct Question {
    /// A title and its lines, in reading order.
    sections: Vec<(String, Vec<String>)>,
    note: Option<String>,
    leave: String,
    /// `None` when no versions that work together were found.
    change: Option<String>,
}
impl Question {
    pub(super) fn new(decision: &Decision, cx: &gpui::App) -> Self {
        let mut sections = vec![];
        let told = |problems: &[Problem]| {
            let mut lines: Vec<String> = vec![];
            for problem in problems {
                let line = crate::i18n::message(cx, problem);
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
            lines
        };
        if !decision.problems.is_empty() {
            let title = tr(
                cx,
                "With this change, these mods would stop working:",
                "Con este cambio, estos mods dejarían de funcionar:",
            );
            sections.push((title, told(&decision.problems)));
        }
        if !decision.copies.is_empty() {
            let copies = decision.copies.iter();
            sections.push((
                tr(
                    cx,
                    "You already have these mods in another file, which would be replaced:",
                    "Ya tienes estos mods en otro archivo, que se reemplazaría:",
                ),
                copies
                    .map(|(title, copy)| copy_line(title, copy, cx))
                    .collect(),
            ));
        }
        if !decision.also.is_empty() {
            sections.push((
                tr(
                    cx,
                    "They work together if these change too:",
                    "Funcionan juntos si también cambian estos:",
                ),
                decision
                    .also
                    .iter()
                    .map(|item| change_line(item, cx))
                    .collect(),
            ));
        } else if decision.together.is_none() {
            sections.push((
                tr(
                    cx,
                    "No versions that work together were found.",
                    "No se encontraron versiones que funcionen juntas.",
                ),
                vec![],
            ));
        }
        if !decision.already.is_empty() {
            sections.push((
                tr(
                    cx,
                    "These already failed before, and the game will not open until they are fixed:",
                    "Estos ya fallaban antes, y el juego no abrirá hasta arreglarlos:",
                ),
                told(&decision.already),
            ));
        }
        let titles: Vec<_> = decision
            .left_out
            .iter()
            .map(|item| item.choice.title.as_str())
            .collect();
        let updates = decision
            .left_out
            .iter()
            .any(|item| !item.replaces.is_empty());
        let only_copies = decision.problems.is_empty();
        let leave = if only_copies {
            tr(cx, "Don't replace", "No reemplazar")
        } else if updates {
            tr(cx, "Don't update", "No actualizar")
        } else {
            tr(cx, "Don't install", "No instalar")
        };
        let older = |item: &PlannedMod| item.change() == Some(Change::Downgrade);
        let change = decision.together.as_ref().map(|_| {
            if only_copies {
                tr(cx, "Replace", "Reemplazar")
            } else if decision.also.iter().any(older) {
                tr(cx, "Change them too", "Cambiar también esos")
            } else {
                tr(cx, "Update them too", "Actualizar también esos")
            }
        });
        Self {
            sections,
            note: (!titles.is_empty()).then(|| {
                localized_format!(
                    cx,
                    "“{leave}” takes out of the list: {}",
                    "«{leave}» quita de la lista: {}",
                    titles.join(", ")
                )
            }),
            leave,
            change,
        }
    }
}

/// What to say after installing, with the mods that did not work before either.
pub(super) fn installed_text(count: usize, already: &[Problem], cx: &gpui::App) -> String {
    let done = localized_format!(
        cx,
        "Installed {count} files.",
        "Se instalaron {count} archivos."
    );
    let files: std::collections::HashSet<_> = already.iter().map(|p| &p.file).collect();
    match files.len() {
        0 => done,
        broken => localized_format!(
            cx,
            "{done} The game will not open yet: mods that already failed before: {broken}. See them in Mods.",
            "{done} El juego aún no abrirá: mods que ya fallaban antes: {broken}. Míralos en Mods."
        ),
    }
}

/// Titles with their lines, in a list that scrolls. The first section is the warning when
/// `warn` says so.
pub(crate) fn sections_panel(
    sections: &[(String, Vec<String>)],
    note: Option<&str>,
    warn: bool,
    cx: &gpui::App,
) -> Div {
    let p = theme::palette(cx);
    let mut content = div().flex().flex_col().gap_2().p_3().w_full();
    for (index, (title, lines)) in sections.iter().enumerate() {
        content = content.child(
            div()
                .id(("decision-title", index))
                .role(Role::Label)
                .aria_label(title.clone())
                .font_weight(gpui::FontWeight::BOLD)
                .child(title.clone()),
        );
        for (line_index, line) in lines.iter().enumerate() {
            content = content.child(
                div()
                    .id(("decision-line", index * 1000 + line_index))
                    .role(Role::Label)
                    .aria_label(line.clone())
                    .pl_3()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(if warn && index == 0 {
                        p.warning
                    } else {
                        p.text
                    }))
                    .child(line.clone()),
            );
        }
    }
    if let Some(note) = note {
        content = content.child(
            div()
                .id("decision-note")
                .role(Role::Label)
                .aria_label(note.to_owned())
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(note.to_owned()),
        );
    }
    div()
        .debug_selector(|| "decision-panel".into())
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .border_1()
        .border_color(rgb(p.border))
        .overflow_hidden()
        .child(
            div()
                .id("decision-scroll")
                .size_full()
                .overflow_y_scroll()
                .with_scrollbars()
                .child(content),
        )
}

impl DownloadReview {
    pub(super) fn question_panel(question: &Question, cx: &gpui::App) -> Div {
        sections_panel(&question.sections, question.note.as_deref(), true, cx)
    }
    pub(super) fn question_buttons(question: Question, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .flex_shrink_0()
            .child(
                button(
                    "decision-leave",
                    question.leave,
                    false,
                    |this: &mut Self, _, cx| {
                        let _ = this.browser.update(cx, |browser, cx| browser.leave_out(cx));
                    },
                    cx,
                )
                .debug_selector(|| "decision-leave".into()),
            )
            .children(question.change.map(|label| {
                crate::ui::button::accent_button(
                    "decision-change",
                    label,
                    false,
                    |this: &mut Self, _, cx| {
                        let _ = this
                            .browser
                            .update(cx, |browser, cx| browser.change_too(cx));
                    },
                    cx,
                )
                .debug_selector(|| "decision-change".into())
            }))
    }
}

impl ModBrowser {
    /// «No actualizar»: what causes it leaves the list; the rest waits for Install.
    pub(super) fn leave_out(&mut self, cx: &mut Context<Self>) {
        let Some(decision) = self.decision.take().filter(|_| !self.working) else {
            return;
        };
        let left: std::collections::HashSet<ModKey> = decision
            .left_out
            .iter()
            .map(|item| (item.choice.provider, item.choice.project.clone()))
            .collect();
        self.queue
            .retain(|choice| !left.contains(&(choice.provider, choice.project.clone())));
        self.version_names.retain(|key, _| !left.contains(key));
        self.status = None;
        if let Some(plan) = decision.without {
            self.plan = Some(plan);
            self.load_plan_icons(cx);
        } else {
            if self.queue.is_empty() {
                self.reset_selection(cx);
            } else {
                self.prepare_plan(true, cx);
            }
            self.status = Some(tr(cx, "Nothing was changed.", "No se cambió nada."));
        }
        cx.notify();
    }
    /// «Actualizar también»: the plan with which every mod works.
    pub(super) fn change_too(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if let Some(plan) = self.decision.take().and_then(|decision| decision.together) {
            self.plan = Some(plan.clone());
            self.load_plan_icons(cx);
            self.install_plan(plan, cx);
        }
        cx.notify();
    }
    /// Explore: takes back its last install in the chosen instance.
    pub(super) fn undo_install(&mut self, cx: &mut Context<Self>) {
        let Some((name, id)) = self.undo.take().filter(|_| !self.working) else {
            return;
        };
        let mods = noxmera_core::mods::ModStore::new(self.store.clone(), name.clone());
        let game = self.game.clone();
        self.working = true;
        self.status = None;
        self.operation = Some(self.run(
            async move {
                tokio::task::spawn_blocking(move || {
                    let _reservation = game.reserve_modification(&name)?;
                    mods.undo_change(id)
                })
                .await
                .map_err(|e| e.to_string())?
            },
            |this, result, cx| {
                this.working = false;
                this.status = Some(match result {
                    Ok(()) => tr(
                        cx,
                        "The last change was undone.",
                        "Se deshizo el último cambio.",
                    ),
                    Err(error) => crate::i18n::catalog_error(cx, &error),
                });
                this.refresh_installed(cx);
            },
            cx,
        ));
        cx.notify();
    }
    /// The button beside «Se instalaron N archivos», while it still applies.
    pub(super) fn undo_button(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        self.undo
            .as_ref()
            .filter(|(name, _)| *name == self.name && !self.working)?;
        Some(
            button(
                "catalog-undo",
                tr(cx, "Undo", "Deshacer"),
                false,
                |this, _, cx| this.undo_install(cx),
                cx,
            )
            .map(view::compact_action)
            .debug_selector(|| "catalog-undo".into()),
        )
    }
}

#[cfg(test)]
mod tests;
