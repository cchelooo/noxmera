//! The question before some changes: Minecraft is open, other mods need what leaves, or
//! dependencies stay behind with nobody using them. One dialog tells all of it.
use super::{status::LiveChange, *};
use crate::{
    i18n::{localized_format, message, tr},
    ui::button::{checkbox, checkbox_with},
};
use noxmera_core::mods::{Aftermath, review::Trouble, toggle_unused};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Question {
    pub(super) change: LiveChange,
    /// Minecraft was open when it was asked.
    running: bool,
    /// Tell what changing files with Minecraft open means.
    warn: bool,
    /// Do not tell it again.
    pub(super) hide: bool,
    after: Aftermath,
    /// The mods it names, for their names and icons.
    pub(super) entries: Vec<ModEntry>,
    /// Turn off the mods that would not load.
    disable: bool,
    focus: FocusHandle,
    focused: bool,
}
impl Question {
    pub(super) fn new(
        change: LiveChange,
        running: bool,
        warn: bool,
        after: Aftermath,
        cx: &mut gpui::App,
    ) -> Self {
        Self {
            change,
            running,
            warn,
            hide: false,
            after,
            entries: vec![],
            disable: true,
            focus: cx.focus_handle(),
            focused: false,
        }
    }
}
/// What a change would leave behind, and the mods to name.
#[derive(Default)]
pub(super) struct Ahead {
    pub(super) after: Aftermath,
    entries: Vec<ModEntry>,
}
/// `1.7.3`: what follows the "+" says how it was built.
fn short(version: &str) -> &str {
    version.split('+').next().unwrap_or(version)
}

impl ModManager {
    /// Finds out what `change` would leave behind. Only mods need each other.
    pub(super) fn look_ahead(
        &mut self,
        change: LiveChange,
        done: impl FnOnce(&mut Self, LiveChange, Ahead, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        self.job(
            move || {
                let (names, after) = match &change {
                    LiveChange::Remove { names, .. } => (names, store.after_removing(names)),
                    LiveChange::Status { names, .. } => (names, store.after_disabling(names)),
                    LiveChange::Add(_) => return Ok((change, Ahead::default())),
                };
                // The change itself does not depend on this answer.
                let after = after.unwrap_or_else(|error| {
                    log::warn!("Could not check which mods need others: {error}");
                    Aftermath::default()
                });
                if after.is_empty() {
                    return Ok((change, Ahead::default()));
                }
                let mut files = after.broken_files();
                files.extend(after.unused.iter().map(|item| item.file.clone()));
                files.extend(names.first().filter(|_| names.len() == 1).cloned());
                let page = store.list_named_page(&files, 0);
                let entries = page.map(|page| page.entries).unwrap_or_default();
                Ok((change, Ahead { after, entries }))
            },
            |this, (change, ahead), cx| done(this, change, ahead, cx),
            cx,
        );
    }

    /// Runs `change`, or asks first when there is something to tell.
    pub(super) fn ask_or_run(&mut self, change: LiveChange, ahead: Ahead, cx: &mut Context<Self>) {
        if !self.can_change_files() {
            return;
        }
        let running = self.game_running();
        let warn = running && self.warns_live_changes(cx);
        if warn || !ahead.after.is_empty() {
            let mut question = Question::new(change, running, warn, ahead.after, cx);
            question.entries = ahead.entries;
            self.question = Some(question);
            self.load_icons(self.icon_range.clone(), cx);
            cx.notify();
        } else {
            self.run_change(change, running, false, cx);
        }
    }

    pub(super) fn confirm_question(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self.question.take() else {
            return;
        };
        if self.can_change_files() {
            let mut change = question.change;
            let broken = if question.disable {
                question.after.broken_files()
            } else {
                vec![]
            };
            match &mut change {
                LiveChange::Remove { names, disable } => {
                    let unused = question.after.unused.into_iter();
                    names.extend(unused.filter(|item| item.chosen).map(|item| item.file));
                    *disable = broken;
                }
                // Turning several back on one by one would be a chore: this can be undone.
                LiveChange::Status { names, .. } if !broken.is_empty() && !question.running => {
                    names.extend(broken);
                    self.disable_together(std::mem::take(names), cx);
                    return;
                }
                LiveChange::Status { names, .. } => names.extend(broken),
                LiveChange::Add(_) => {}
            }
            self.run_change(change, question.running, question.hide, cx);
        }
        cx.notify();
    }
    fn disable_together(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        self.mutate(
            move |store| {
                let count = store.disable_change(names)?;
                let change = store.last_change().ok().flatten();
                Ok((count, change.map(|change| change.id)))
            },
            |this, (count, undo), cx| {
                this.undo = undo;
                this.message = Some(localized_format!(
                    cx,
                    "Mods disabled: {count}.",
                    "Mods desactivados: {count}."
                ));
            },
            false,
            false,
            cx,
        );
    }
    fn close_question(&mut self, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The keyboard goes back to the list.
        self.rows_focus.focus(window, cx);
        if confirm {
            self.confirm_question(cx);
        } else {
            self.question = None;
        }
        cx.notify();
    }
    /// The dialog takes the keyboard when it appears.
    pub(super) fn focus_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(question) = &mut self.question
            && !question.focused
        {
            question.focused = true;
            question.focus.focus(window, cx);
        }
    }

    /// A mod of the question; its own row in the list when it was not read for it.
    fn asked_entry<'a>(&'a self, question: &'a Question, file: &str) -> Option<&'a ModEntry> {
        let rows = self.rows.iter().map(|row| &row.entry);
        let mut known = question.entries.iter().chain(rows);
        known.find(|entry| entry.file_name == file)
    }
    /// The logo, the name and one more line of a mod.
    fn mod_cell(
        &self,
        (file, name, version): (&str, &str, &str),
        note: Option<String>,
        question: &Question,
        cx: &gpui::App,
    ) -> gpui::Div {
        let p = theme::palette(cx);
        let image = self
            .asked_entry(question, file)
            .and_then(|entry| self.cached_icon(entry));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(images::catalog_tile(name, image, px(28.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_baseline()
                            .child(div().truncate().child(name.to_owned()))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .child(short(version).to_owned()),
                            ),
                    )
                    .children(note.map(|note| {
                        div()
                            .truncate()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(note)
                    })),
            )
    }

    pub(super) fn render_question(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let question = self.question.as_ref()?;
        let p = theme::palette(cx);
        let leaving: &[String] = match &question.change {
            LiveChange::Remove { names, .. }
            | LiveChange::Status {
                names,
                enabled: false,
            } => names,
            _ => &[],
        };
        let only = match leaving {
            [file] => self.asked_entry(question, file),
            _ => None,
        };
        let name = only
            .map(|entry| entry.name.as_str())
            .or(leaving.first().map(String::as_str))
            .filter(|_| leaving.len() == 1);
        let removing = matches!(question.change, LiveChange::Remove { .. });
        let title = match name {
            _ if leaving.is_empty() => tr(cx, "Minecraft is running", "Minecraft está abierto"),
            name if removing => crate::ui::delete_prompt::title(name, leaving.len(), cx),
            Some(name) => localized_format!(cx, "Disable “{name}”?", "¿Desactivar «{name}»?"),
            None => localized_format!(
                cx,
                "Disable {count} mods?",
                "¿Desactivar {count} mods?",
                count = leaving.len()
            ),
        };
        let confirm = if removing {
            crate::i18n::text(cx, "Eliminar")
        } else if leaving.is_empty() {
            tr(cx, "Continue", "Continuar").into()
        } else {
            crate::i18n::text(cx, "Desactivar")
        };
        let header = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_3()
            .children(only.map(|entry| {
                images::catalog_tile(&entry.name, self.cached_icon(entry), px(40.), cx)
            }))
            .child(
                div()
                    .id("question-title")
                    .role(Role::Label)
                    .aria_label(title.clone())
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::ui::typography::text(16.))
                    .child(title.clone()),
            );

        let warning = question.warn.then(|| {
            div().flex_shrink_0().text_size(crate::ui::typography::sm()).child(localized_format!(
                cx,
                "Changing files while Minecraft is running may cause errors or crashes. Mods already loaded stay active until you restart the game. Continue?",
                "Cambiar archivos con Minecraft abierto puede causar errores o cierres inesperados. Los mods ya cargados siguen activos hasta reiniciar el juego. ¿Continuar?"
            ))
        });
        let sections: Vec<_> = self
            .broken_section(question, leaving, cx)
            .into_iter()
            .chain(self.unused_section(question, cx))
            .collect();
        // Only the lists give way in a small window: the choices and the buttons stay in
        // sight.
        let lists = (!sections.is_empty()).then(|| {
            div()
                .debug_selector(|| "question-lists".into())
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("status-warning-scroll")
                        .min_h_0()
                        .overflow_y_scroll()
                        .with_scrollbars()
                        .child(div().flex().flex_col().gap_3().w_full().children(sections)),
                )
        });
        let broken = question.after.broken_files().len();
        let disable = (broken > 0).then(|| {
            let label = if broken == 1 {
                tr(cx, "Disable that mod too", "Desactivar también ese mod")
            } else {
                localized_format!(
                    cx,
                    "Disable those {broken} mods too",
                    "Desactivar también esos {broken} mods"
                )
            };
            checkbox(
                "question-disable",
                label,
                question.disable,
                false,
                |this: &mut Self, _, cx| {
                    if let Some(question) = &mut this.question {
                        question.disable = !question.disable;
                    }
                    cx.notify();
                },
                cx,
            )
            .debug_selector(|| "question-disable".into())
        });
        let hide = question.warn.then(|| {
            checkbox(
                "status-warning-hide",
                tr(cx, "Don't show again", "No volver a mostrar"),
                question.hide,
                false,
                |this: &mut Self, _, cx| {
                    if let Some(question) = &mut this.question {
                        question.hide = !question.hide;
                    }
                    cx.notify();
                },
                cx,
            )
            .debug_selector(|| "status-warning-hide".into())
        });
        // What will happen, beside the buttons.
        let result = if broken > 0 && !question.disable {
            Some((
                p.warning,
                tr(
                    cx,
                    "Minecraft will not open while they are on.",
                    "Minecraft no se abrirá mientras sigan activados.",
                ),
            ))
        } else if removing {
            let unused = question.after.unused.iter().filter(|item| item.chosen);
            Some((
                p.muted,
                localized_format!(
                    cx,
                    "{} file(s) will be moved to the {trash}.",
                    "Se moverán {} archivo(s) a la {trash}.",
                    leaving.len() + unused.count(),
                    trash = crate::platform::trash(cx)
                ),
            ))
        } else {
            None
        };
        let cancel = button(
            "status-warning-cancel",
            crate::i18n::text(cx, "Cancelar"),
            false,
            |this: &mut Self, window, cx| this.close_question(false, window, cx),
            cx,
        )
        .debug_selector(|| "status-warning-cancel".into());
        let confirm = button(
            "status-warning-confirm",
            confirm,
            false,
            |this: &mut Self, window, cx| this.close_question(true, window, cx),
            cx,
        )
        .debug_selector(|| "status-warning-confirm".into());
        let dialog = div()
            .id("status-warning")
            .debug_selector(|| "status-warning".into())
            .role(Role::Dialog)
            .aria_label(title)
            .track_focus(&question.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close_question(false, window, cx);
                    cx.stop_propagation();
                }
            }))
            .max_w(px(560.))
            .max_h_full()
            .w_full()
            .p_4()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.border))
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .children(warning)
            .children(lists)
            .children(disable.map(|view| view.flex_shrink_0()))
            .children(hide.map(|view| view.flex_shrink_0()))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .children(result.map(|(color, text)| {
                        div()
                            .id("question-result")
                            .role(Role::Label)
                            .aria_label(text.clone())
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(color))
                            .child(text)
                    }))
                    .child(cancel)
                    .child(confirm),
            );
        Some(crate::ui::closing::untouchable(
            crate::ui::panels::modal_blocker(|_, _, _| {}, cx)
                .child(crate::ui::panels::modal_dim(cx))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(crate::ui::motion::dialog(dialog, cx)),
        ))
    }

    /// The mods that would not load. Each says what it needs only when it is not simply
    /// the one mod that leaves.
    fn broken_section(
        &self,
        question: &Question,
        leaving: &[String],
        cx: &gpui::App,
    ) -> Option<gpui::Div> {
        let files = question.after.broken_files();
        if files.is_empty() {
            return None;
        }
        let title = if files.len() == 1 {
            tr(cx, "Another mod needs it:", "Otro mod lo necesita:")
        } else {
            localized_format!(
                cx,
                "{count} other mods need it:",
                "Otros {count} mods lo necesitan:",
                count = files.len()
            )
        };
        let cells = files.iter().enumerate().map(|(index, file)| {
            let problems = question.after.broken.iter().filter(|p| p.file == *file);
            let mut notes: Vec<String> = vec![];
            let (mut name, mut version) = ("", "");
            for problem in problems {
                (name, version) = (&problem.name, &problem.version);
                let note = match &problem.trouble {
                    Trouble::Without { file, .. } if leaving == [file.as_str()] => continue,
                    Trouble::Without { id, file } => {
                        let entry = self.asked_entry(question, file);
                        let needed = entry.map_or(id.as_str(), |entry| &entry.name);
                        localized_format!(cx, "Needs {needed}", "Necesita {needed}")
                    }
                    _ => message(cx, problem),
                };
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            let note = (!notes.is_empty()).then(|| notes.join(" · "));
            let label = note
                .as_ref()
                .map_or_else(|| name.to_owned(), |note| format!("{name} | {note}"));
            self.mod_cell((file, name, version), note, question, cx)
                .id(("question-broken", index))
                .role(Role::ListItem)
                .aria_label(label)
                // Two columns, or one where they do not fit.
                .flex_basis(px(210.))
                .p_1()
        });
        let cells: Vec<_> = cells.collect();
        Some(section(title, div().flex().flex_wrap().children(cells), cx))
    }

    /// The dependencies that nobody else uses, each with its own choice.
    fn unused_section(&self, question: &Question, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if question.after.unused.is_empty() {
            return None;
        }
        let mut list = div().flex().flex_col();
        for (index, item) in question.after.unused.iter().enumerate() {
            let note = if item.brought {
                tr(
                    cx,
                    "Noxmera installed it for another mod",
                    "Noxmera lo instaló para otro mod",
                )
            } else {
                tr(
                    cx,
                    "Library: it only serves other mods",
                    "Biblioteca: solo sirve a otros mods",
                )
            };
            let label = format!("{} | {note}", item.name);
            let content = self.mod_cell(
                (&item.file, &item.name, &item.version),
                Some(note),
                question,
                cx,
            );
            list = list.child(
                checkbox_with(
                    ("question-unused", index),
                    label.into(),
                    content,
                    item.chosen,
                    false,
                    move |this: &mut Self, _, cx| {
                        if let Some(question) = &mut this.question {
                            toggle_unused(&mut question.after.unused, index);
                        }
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(move || format!("question-unused-{index}")),
            );
        }
        let title = tr(
            cx,
            "No other mod says it uses these. Check the ones to delete too:",
            "Ningún otro mod dice usar estos. Marca los que también quieras eliminar:",
        );
        Some(section(title, list, cx))
    }
}
fn section(title: String, list: gpui::Div, cx: &gpui::App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_size(crate::ui::typography::sm()).child(title))
        .child(
            list.p_1()
                .border_1()
                .border_color(rgb(theme::palette(cx).border)),
        )
}
