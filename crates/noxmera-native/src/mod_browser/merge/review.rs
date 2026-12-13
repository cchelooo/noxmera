//! The review of a combination: mods grouped by what happens to them, the version choice
//! for a mod both have, and a one-line summary of configuration files.
use super::*;
use gpui::{RenderImage, img};
use mod_catalog::modpack::merge::{Issue, ModItem, ModStatus, Review};

pub(super) const ROW_HEIGHT: f32 = 40.;
const ICON: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Section {
    Choices,
    New,
    Installed,
    Files,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Row {
    Section(Section),
    Mod(usize),
    Added(usize),
    Kept(usize),
}

/// The visible rows. Installed mods and configuration files stay folded until asked.
pub(super) fn rows(review: &Review, installed: bool, files: bool) -> Vec<Row> {
    let mut rows = vec![];
    let groups = [
        (Section::Choices, true),
        (Section::New, true),
        (Section::Installed, installed),
    ];
    for (section, open) in groups {
        let members: Vec<usize> = review
            .mods
            .iter()
            .enumerate()
            .filter(|(_, item)| in_section(&item.status) == section)
            .map(|(index, _)| index)
            .collect();
        if members.is_empty() {
            continue;
        }
        rows.push(Row::Section(section));
        if open {
            rows.extend(members.into_iter().map(Row::Mod));
        }
    }
    if !review.added_files.is_empty() || !review.kept_files.is_empty() {
        rows.push(Row::Section(Section::Files));
        if files {
            rows.extend((0..review.added_files.len()).map(Row::Added));
            rows.extend((0..review.kept_files.len()).map(Row::Kept));
        }
    }
    rows
}
fn in_section(status: &ModStatus) -> Section {
    match status {
        ModStatus::Choice { .. } => Section::Choices,
        ModStatus::New => Section::New,
        ModStatus::Installed { .. } => Section::Installed,
    }
}

pub(super) fn issue_text(cx: &gpui::App, issue: &Issue) -> String {
    match issue {
        Issue::NoSolution => crate::i18n::localized_format!(
            cx,
            "No set of these mods satisfies every dependency",
            "Ninguna combinación de estos mods cumple todas las dependencias"
        ),
        Issue::Missing { id } => crate::i18n::localized_format!(
            cx,
            "A mod needs {id}, and neither your instance nor the pack has it",
            "Un mod necesita {id} y ni tu instancia ni el pack lo tienen"
        ),
        Issue::Requires {
            by,
            version,
            id,
            found,
            incompatible: true,
            ..
        } => crate::i18n::localized_format!(
            cx,
            "{by} {version} doesn't work with {id} {found}",
            "{by} {version} no funciona con {id} {found}"
        ),
        Issue::Requires {
            by,
            version,
            id,
            range,
            found,
            ..
        } => {
            let range = range.join(" | ");
            crate::i18n::localized_format!(
                cx,
                "{by} {version} needs {id} {range} and would get {found}",
                "{by} {version} necesita {id} {range} y tendría {found}"
            )
        }
        Issue::Duplicate { id } => crate::i18n::localized_format!(
            cx,
            "Two files would load the mod {id}",
            "Dos archivos cargarían el mod {id}"
        ),
        Issue::Text(text) => crate::i18n::catalog_error(cx, text),
    }
}

impl ModBrowser {
    /// Decodes the icons of the reviewed mods off the UI thread, once per review.
    pub(super) fn load_merge_icons(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self
            .merge
            .as_ref()
            .and_then(|session| session.plan.as_ref())
            .and_then(|plan| plan.review.as_ref())
        else {
            return;
        };
        let wanted: Vec<(usize, std::path::PathBuf, String)> = review
            .mods
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let (jar, entry) = item.icon.clone()?;
                Some((index, jar, entry))
            })
            .collect();
        let count = review.mods.len();
        let work = cx.background_executor().spawn(async move {
            wanted
                .into_iter()
                .filter_map(|(index, jar, entry)| {
                    let bytes = noxmera_core::mods::jar_icon(&jar, &entry)?;
                    let image = crate::images::decode_icon(bytes, ICON as u32 * 2).ok()?;
                    Some((index, image))
                })
                .collect::<Vec<_>>()
        });
        if let Some(session) = &mut self.merge {
            session.icons = vec![None; count];
            session.icon_task = Some(cx.spawn(async move |this, cx| {
                let decoded = work.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(session) = &mut this.merge else {
                        return;
                    };
                    for (index, image) in decoded {
                        if let Some(slot) = session.icons.get_mut(index) {
                            *slot = Some(Arc::new(RenderImage::new([image::Frame::new(image)])));
                        }
                    }
                    session.icon_task = None;
                    cx.notify();
                });
            }));
        }
    }

    pub(super) fn rebuild_merge_rows(&mut self) {
        if let Some(session) = &mut self.merge {
            session.rows = session
                .plan
                .as_ref()
                .and_then(|plan| plan.review.as_ref())
                .map(|review| rows(review, session.show_installed, session.show_files))
                .unwrap_or_default();
        }
    }

    fn choose_merge_version(&mut self, index: usize, pack: bool, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.choose(index, pack);
            cx.notify();
        }
    }
    fn skip_merge_mod(&mut self, index: usize, skip: bool, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.skip(index, skip);
            cx.notify();
        }
    }
    fn choose_all_merge_versions(&mut self, pack: bool, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if let Some(plan) = self.merge.as_mut().and_then(|s| s.plan.as_mut()) {
            plan.choose_all(pack);
            cx.notify();
        }
    }
    fn toggle_merge_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.merge {
            match section {
                Section::Installed => session.show_installed = !session.show_installed,
                Section::Files => session.show_files = !session.show_files,
                _ => return,
            }
        }
        self.rebuild_merge_rows();
        cx.notify();
    }

    /// Summary, warnings and the grouped list under the instance header.
    pub(super) fn merge_review(&self, mut panel: Div, cx: &mut Context<Self>) -> Div {
        let session = self.merge.as_ref().unwrap();
        let Some(plan) = &session.plan else {
            return panel;
        };
        let p = theme::palette(cx);
        let Some(review) = &plan.review else {
            return panel;
        };
        let choices = review.count(|s| matches!(s, ModStatus::Choice { .. }));
        let new = review
            .mods
            .iter()
            .filter(|item| matches!(item.status, ModStatus::New) && !item.skip)
            .count();
        let installed = review.count(|s| matches!(s, ModStatus::Installed { .. }));
        let mut summary = vec![crate::i18n::localized_format!(
            cx,
            "{new} new mods",
            "{new} mods nuevos"
        )];
        if choices > 0 {
            summary.push(crate::i18n::localized_format!(
                cx,
                "{choices} in another version",
                "{choices} en otra versión"
            ));
        }
        summary.push(crate::i18n::localized_format!(
            cx,
            "{installed} already installed",
            "{installed} ya instalados"
        ));
        summary.push(crate::i18n::localized_format!(
            cx,
            "{count} new configuration files",
            "{count} archivos de configuración nuevos",
            count = review.added_files.len()
        ));
        panel = panel.child(
            div()
                .debug_selector(|| "pack-merge-summary".into())
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(summary.join(" | ")),
        );
        if let Some((before, after)) = &review.loader {
            panel = panel.child(div().text_size(crate::ui::typography::xs()).child(
                crate::i18n::localized_format!(
                    cx,
                    "Modloader: {before} → {after}",
                    "Modloader: {before} → {after}"
                ),
            ));
        }
        for error in &plan.errors {
            panel = panel.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.danger))
                    .child(crate::i18n::catalog_error(cx, error)),
            );
        }
        if review.issue.is_some() {
            panel = panel.child(self.merge_conflicts_line(review, cx));
        }
        panel.child(
            uniform_list(
                "pack-merge-review",
                session.rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let Some(session) = &this.merge else {
                        return vec![];
                    };
                    let Some(review) = session.plan.as_ref().and_then(|p| p.review.as_ref()) else {
                        return vec![];
                    };
                    range
                        .filter_map(|index| {
                            let row = *session.rows.get(index)?;
                            Some(this.merge_row(index, row, review, cx))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .with_tracked_scrollbars(&session.scroll)
            .flex_1()
            .min_h_0(),
        )
    }

    fn merge_row(
        &self,
        index: usize,
        row: Row,
        review: &Review,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = theme::palette(cx);
        let base = div()
            .h(px(ROW_HEIGHT))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rgb(p.border));
        match row {
            Row::Section(section) => self.merge_section(index, section, review, cx),
            Row::Mod(item) => self.merge_mod_row(base, item, &review.mods[item], cx),
            Row::Added(file) | Row::Kept(file) => {
                let (path, note) = match row {
                    Row::Added(_) => (
                        &review.added_files[file],
                        crate::i18n::localized_format!(cx, "Added", "Se añade"),
                    ),
                    _ => (
                        &review.kept_files[file],
                        crate::i18n::localized_format!(cx, "Yours stays", "Se queda el tuyo"),
                    ),
                };
                base.pl(px(ICON + 12.))
                    .text_size(crate::ui::typography::xs())
                    .child(div().flex_1().min_w_0().truncate().child(path.clone()))
                    .child(div().flex_shrink_0().text_color(rgb(p.muted)).child(note))
                    .into_any_element()
            }
        }
    }

    fn merge_section(
        &self,
        index: usize,
        section: Section,
        review: &Review,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = theme::palette(cx);
        let session = self.merge.as_ref().unwrap();
        let count = review
            .mods
            .iter()
            .filter(|item| in_section(&item.status) == section)
            .count();
        let title = match section {
            Section::Choices => crate::i18n::localized_format!(
                cx,
                "Same mod, another version: choose one ({count})",
                "Mismo mod en otra versión: elige una ({count})"
            ),
            Section::New => {
                crate::i18n::localized_format!(cx, "New mods ({count})", "Mods nuevos ({count})")
            }
            Section::Installed => crate::i18n::localized_format!(
                cx,
                "Already in your instance ({count})",
                "Ya están en tu instancia ({count})"
            ),
            Section::Files => crate::i18n::localized_format!(
                cx,
                "Configuration: {added} new files from the pack | {kept} of yours stay as they are",
                "Configuración: {added} archivos nuevos del pack | {kept} tuyos se quedan como están",
                added = review.added_files.len(),
                kept = review.kept_files.len()
            ),
        };
        let row = div()
            .h(px(ROW_HEIGHT))
            .w_full()
            .min_w_0()
            .flex()
            .items_end()
            .pb_1()
            .gap_2()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::ui::typography::sm())
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(title),
            );
        let foldable = match section {
            Section::Installed => Some(session.show_installed),
            Section::Files => Some(session.show_files),
            _ => None,
        };
        if let Some(open) = foldable {
            return row
                .child(
                    crate::ui::button::bare_control(
                        ("pack-merge-fold", index),
                        if open {
                            crate::i18n::localized_format!(cx, "Hide", "Ocultar")
                        } else {
                            crate::i18n::localized_format!(cx, "Show", "Mostrar")
                        },
                        false,
                        move |this: &mut Self, _, cx| this.toggle_merge_section(section, cx),
                        cx,
                    )
                    .debug_selector(move || format!("pack-merge-fold-{index}"))
                    .px_2()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(if open {
                        crate::i18n::localized_format!(cx, "Hide", "Ocultar")
                    } else {
                        crate::i18n::localized_format!(cx, "Show", "Mostrar")
                    })
                    .child(crate::assets::icon(
                        if open {
                            "icons/chevronup.svg"
                        } else {
                            "icons/chevrondown.svg"
                        },
                        12.,
                        p.muted,
                        cx,
                    )),
                )
                .into_any_element();
        }
        if section == Section::Choices && count > 1 {
            let working = self.working;
            let choices = || {
                review.mods.iter().filter_map(|item| match item.status {
                    ModStatus::Choice { use_pack, .. } => Some(use_pack),
                    _ => None,
                })
            };
            let all_mine = choices().all(|pack| !pack);
            let all_pack = choices().all(|pack| pack);
            // Same width as the row choices, so each sits above its column.
            return row
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .gap_1()
                        .child(choice_button(
                            "pack-merge-keep-all",
                            crate::i18n::localized_format!(
                                cx,
                                "Keep all mine",
                                "Mantener todos los míos"
                            ),
                            all_mine,
                            working,
                            |this, _, cx| this.choose_all_merge_versions(false, cx),
                            cx,
                        ))
                        .child(choice_button(
                            "pack-merge-pack-all",
                            crate::i18n::localized_format!(
                                cx,
                                "Use all from the pack",
                                "Usar todos los del pack"
                            ),
                            all_pack,
                            working,
                            |this, _, cx| this.choose_all_merge_versions(true, cx),
                            cx,
                        )),
                )
                .into_any_element();
        }
        row.into_any_element()
    }

    fn merge_mod_row(
        &self,
        base: Div,
        index: usize,
        item: &ModItem,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = theme::palette(cx);
        let session = self.merge.as_ref().unwrap();
        let icon = match session.icons.get(index).cloned().flatten() {
            Some(image) => img(image).size(px(ICON)).flex_shrink_0().into_any_element(),
            None => div()
                .size(px(ICON))
                .flex_shrink_0()
                .rounded_sm()
                .border_1()
                .border_color(rgb(p.border))
                .bg(rgb(p.panel))
                .into_any_element(),
        };
        let mut notes = vec![];
        if !matches!(item.status, ModStatus::Choice { .. }) && !item.pack.version.is_empty() {
            notes.push(item.pack.version.clone());
        }
        if item.server_only {
            notes.push(crate::i18n::localized_format!(
                cx,
                "server only",
                "solo servidor"
            ));
        }
        if item.unchecked {
            notes.push(crate::i18n::localized_format!(
                cx,
                "dependencies not checked",
                "dependencias sin revisar"
            ));
        }
        if item.replaced {
            notes.push(crate::i18n::localized_format!(
                cx,
                "replaced by a downloaded version",
                "reemplazado por una versión descargada"
            ));
        }
        let name = div()
            .id(("pack-merge-mod-name", index))
            .flex_1()
            .min_w_0()
            .flex()
            .items_baseline()
            .gap_2()
            .overflow_hidden()
            .child(div().min_w_0().truncate().child(item.name.clone()))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(notes.join(" | ")),
            );
        let name = crate::ui::tooltip::full_name(name, &item.pack.path, 0);
        let row = base
            .debug_selector(move || format!("pack-merge-mod-{index}"))
            .child(icon)
            .child(name);
        let trailing = match &item.status {
            ModStatus::New => {
                let skip = item.skip;
                crate::ui::button::checkbox(
                    ("pack-merge-add", index),
                    crate::i18n::localized_format!(cx, "Add", "Añadir"),
                    !skip,
                    self.working,
                    move |this: &mut Self, _, cx| this.skip_merge_mod(index, !skip, cx),
                    cx,
                )
                .debug_selector(move || format!("pack-merge-add-{index}"))
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .into_any_element()
            }
            ModStatus::Installed { disabled } => div()
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(if *disabled {
                    crate::i18n::localized_format!(cx, "Stays disabled", "Sigue desactivado")
                } else {
                    crate::i18n::localized_format!(cx, "Installed", "Instalado")
                })
                .into_any_element(),
            ModStatus::Choice { mine, use_pack } => {
                let label = |version: &str, file: &str| {
                    if version.is_empty() {
                        file.to_owned()
                    } else {
                        version.to_owned()
                    }
                };
                let mine_label = mine
                    .first()
                    .map(|side| label(&side.version, side.file_name()))
                    .unwrap_or_default();
                let pack_label = label(&item.pack.version, item.pack.file_name());
                let working = self.working;
                let keep = crate::i18n::localized_format!(
                    cx,
                    "Keep {mine_label}",
                    "Mantener {mine_label}"
                );
                let take =
                    crate::i18n::localized_format!(cx, "Use {pack_label}", "Usar {pack_label}");
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(choice_button(
                        ("pack-merge-keep", index),
                        keep,
                        !use_pack,
                        working,
                        move |this, _, cx| this.choose_merge_version(index, false, cx),
                        cx,
                    ))
                    .child(choice_button(
                        ("pack-merge-use", index),
                        take,
                        *use_pack,
                        working,
                        move |this, _, cx| this.choose_merge_version(index, true, cx),
                        cx,
                    ))
                    .into_any_element()
            }
        };
        row.child(trailing).into_any_element()
    }
}

pub(super) const CHOICE_WIDTH: f32 = 172.;

/// One side of a version choice. Fixed width so rows line up and nothing moves when the
/// choice changes; the chosen side takes the action colors, like the main buttons.
fn choice_button(
    id: impl Into<gpui::ElementId>,
    text: String,
    selected: bool,
    disabled: bool,
    action: impl Fn(&mut ModBrowser, &mut Window, &mut Context<ModBrowser>) + 'static,
    cx: &mut Context<ModBrowser>,
) -> gpui::Stateful<Div> {
    let p = theme::palette(cx);
    let id = id.into();
    let selector = format!("{id}");
    let button = crate::ui::button::control_with_colors(
        id,
        text.clone(),
        disabled,
        action,
        if selected {
            (p.action_bg, p.action_hover)
        } else {
            (p.elevated, p.hover)
        },
        cx,
    )
    .debug_selector(move || selector.clone())
    .aria_selected(selected)
    .w(px(CHOICE_WIDTH))
    .h(px(28.))
    .px_2()
    .flex()
    .items_center()
    .justify_center()
    .text_size(crate::ui::typography::xs())
    .border_color(rgb(if selected { p.action } else { p.border }))
    .when(selected && !disabled, |button| {
        button.text_color(rgb(p.action))
    })
    .child(div().min_w_0().truncate().child(text.clone()));
    crate::ui::tooltip::full_name(button, &text, 26)
}

/// Releases the decoded icons of a closed review.
pub(super) fn release_icons(icons: Vec<Option<Arc<RenderImage>>>, cx: &mut gpui::App) {
    for image in icons.into_iter().flatten() {
        crate::images::release(image, cx);
    }
}
