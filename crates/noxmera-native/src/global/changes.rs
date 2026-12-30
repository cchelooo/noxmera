//! The list of changes to choose from before publishing to Global.
use super::*;
use crate::ui::sift::{Layout, View};
use global::ChangeCategory;
use std::collections::BTreeSet;

/// Rows the change list shows before it scrolls on its own.
const VISIBLE_CHANGE_ROWS: usize = 10;
const CHANGE_ROW: f32 = 32.;
/// How tall the list is with so many rows.
fn changes_height(rows: usize) -> f32 {
    rows.min(VISIBLE_CHANGE_ROWS) as f32 * CHANGE_ROW
}

/// One line of the grouped change list.
#[derive(Clone, Copy)]
pub(super) enum Row {
    Group(ChangeCategory),
    Change(usize),
}

fn category_label(category: ChangeCategory, cx: &gpui::App) -> String {
    let (english, spanish) = match category {
        ChangeCategory::Loader => ("Loader", "Loader"),
        ChangeCategory::Mods => ("Mods", "Mods"),
        ChangeCategory::ResourcePacks => ("Resource packs", "Packs de recursos"),
        ChangeCategory::Shaders => ("Shaders", "Shaders"),
        ChangeCategory::Servers => ("Servers", "Servidores"),
        ChangeCategory::Config => ("Configuration", "Configuración"),
        ChangeCategory::DefaultConfigs => ("Default configuration", "Configuración por defecto"),
        ChangeCategory::Scripts => ("Scripts", "Scripts"),
        ChangeCategory::Datapacks => ("Datapacks", "Datapacks"),
        ChangeCategory::Other => ("Other files", "Otros archivos"),
    };
    tr(cx, english, spanish).to_string()
}

impl GlobalPanel {
    /// After the first publication, config changes start unchecked until the
    /// user checks them (`ChangeCategory::unchecked_by_default`).
    fn unchecked_by_default(&self, key: &str) -> bool {
        self.data.details.is_some()
            && ChangeCategory::of(key).unchecked_by_default()
            && !self.publish_opted_in.contains(key)
    }
    fn change_locked(&self, key: &str) -> bool {
        self.data.content_supported != Some(true)
            && (key.starts_with("resourcepacks/") || key.starts_with("servers/"))
    }
    fn set_change_checked(&mut self, key: &str, checked: bool) {
        let excluded = self.publish_excluded.get_or_insert_with(Default::default);
        if checked {
            excluded.remove(key);
            if ChangeCategory::of(key).unchecked_by_default() {
                self.publish_opted_in.insert(key.to_owned());
            }
        } else {
            excluded.insert(key.to_owned());
            self.publish_opted_in.remove(key);
        }
    }
    /// "Fabric Loader 0.19.5 → 0.20.1": from the published version to the local one.
    pub(super) fn loader_change_label(&self) -> Option<String> {
        let local = &self.data.snapshot.as_ref()?.manifest;
        let published = self.data.details.as_ref().map(|d| &d.manifest);
        let (from, to) = global::loader_change(local, published)?;
        let name = match local.loader.as_deref()? {
            "fabric" => "Fabric Loader",
            "quilt" => "Quilt Loader",
            "forge" => "Forge",
            "neoforge" => "NeoForge",
            other => other,
        };
        Some(format!("{name} {from} → {to}"))
    }
    /// Group headers followed by their changes (hidden when collapsed).
    fn change_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut current = None;
        for (index, change) in self.data.changes.iter().enumerate() {
            let category = ChangeCategory::of(&change.key);
            if current != Some(category) {
                current = Some(category);
                rows.push(Row::Group(category));
            }
            if !self.collapsed_categories.contains(&category) {
                rows.push(Row::Change(index));
            }
        }
        rows
    }
    pub(super) fn pack_selection_supported(&self) -> bool {
        self.data.pack_supported == Some(true)
            || !self.data.changes.iter().any(|change| {
                change.key != global::LOADER
                    && !change.key.starts_with("mods/")
                    && !change.key.starts_with("resourcepacks/")
                    && !change.key.starts_with("servers/")
                    && !self
                        .publish_excluded
                        .as_ref()
                        .is_some_and(|excluded| excluded.contains(&change.key))
            })
    }
    pub(super) fn effective_exclusions(&self) -> BTreeSet<String> {
        let mut excluded = self.publish_excluded.clone().unwrap_or_default();
        if self.data.content_supported != Some(true) {
            excluded.extend(
                self.data
                    .changes
                    .iter()
                    .filter(|c| {
                        c.key.starts_with("resourcepacks/") || c.key.starts_with("servers/")
                    })
                    .map(|c| c.key.clone()),
            );
        }
        excluded.extend(
            self.data
                .changes
                .iter()
                .filter(|c| self.unchecked_by_default(&c.key))
                .map(|c| c.key.clone()),
        );
        excluded
    }
    pub(super) fn has_selected_changes(&self) -> bool {
        let excluded = self.effective_exclusions();
        self.data
            .changes
            .iter()
            .any(|change| !excluded.contains(&change.key))
    }
    pub(super) fn changes_view(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        if self.data.snapshot.is_none() {
            return div()
                .w_full()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(if self.busy {
                    crate::ui::progress::loading(
                        "global-changes-loading",
                        tr(cx, "Checking local files…", "Comprobando archivos locales…"),
                        cx,
                    )
                    .into_any_element()
                } else {
                    tr(
                        cx,
                        "Changes could not be checked. Refresh to try again.",
                        "No se pudieron comprobar los cambios. Actualiza para reintentar.",
                    )
                    .into_any_element()
                });
        }
        let excluded = self.effective_exclusions();
        let selected = self
            .data
            .changes
            .iter()
            .filter(|c| !excluded.contains(&c.key))
            .count();
        let can_edit = self
            .data
            .snapshot
            .as_ref()
            .is_some_and(|s| s.binding.is_none())
            && self
                .data
                .identity
                .as_ref()
                .zip(self.data.status.as_ref())
                .is_some_and(|(actor, status)| {
                    status.schema == 1
                        && (status.publisher_uuid == actor.uuid
                            || self.data.capabilities.can_publish)
                })
            || self
                .data
                .identity
                .as_ref()
                .zip(self.data.details.as_ref())
                .is_some_and(|(identity, details)| {
                    details
                        .access
                        .can_publish(&details.manifest.instance_id, &identity.uuid)
                        .is_ok()
                });
        let mut view=div().w_full().min_h_0().flex_shrink_0().flex().flex_col().gap_1()
            .child(div().text_size(crate::ui::typography::sm()).child(format!("{} | {selected}/{}",tr(cx,"Changes to publish","Cambios para publicar"),self.data.changes.len())))
            .child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(cx,"Uncheck a change to keep its published version. After the first publication, configuration changes start unchecked: they are usually personal preferences. Resource packs must be ZIP files.","Desmarca un cambio para conservar su versión publicada. Tras la primera publicación, los cambios de configuración vienen desmarcados porque suelen ser preferencias personales. Los packs de recursos deben ser archivos ZIP.")));
        if self.data.content_supported == Some(false) {
            view = view.child(
                div()
                    .id("global-content-unsupported")
                    .debug_selector(|| "global-content-unsupported".into())
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(tr(
                        cx,
                        "This Global service does not support sharing servers and resource packs.",
                        "Este servicio Global no admite compartir servidores y packs de recursos.",
                    )),
            );
        }
        if self.data.pack_supported == Some(false) && !self.pack_selection_supported() {
            view = view.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.warning)).child(tr(
                cx,
                "Sharing modpack configuration requires the Global service update.",
                "Compartir la configuración del modpack requiere actualizar el servicio Global.",
            )));
        }
        if self.data.changes.is_empty() {
            return view.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(tr(
                        cx,
                        "No file or server changes.",
                        "No hay cambios de archivos ni servidores.",
                    )),
            );
        }
        let rows = self.change_rows();
        // Past ten rows the list scrolls on its own: the wheel over it must not also
        // scroll the editor page behind (GPUI scrolls every container under the mouse).
        let overflowing = rows.len() > VISIBLE_CHANGE_ROWS;
        let excluded = self.effective_exclusions();
        let gone = self.changes_sift.gone(|row| {
            let view = self.change_row(*row, 0, can_edit, &excluded, cx);
            view.unwrap_or_else(|| div().into_any_element())
        });
        view.child(
            div()
                .id("global-publish-changes-area")
                .w_full()
                .when(overflowing, |area| {
                    area.on_scroll(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                })
                .relative()
                .overflow_hidden()
                .children(gone)
                .child(self.change_list(rows.len(), can_edit, cx)),
        )
    }

    fn change_list(
        &self,
        count: usize,
        can_edit: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        uniform_list(
            "global-publish-changes",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let excluded = this.effective_exclusions();
                let rows = this.change_rows();
                range
                    .filter_map(|position| {
                        let row = *rows.get(position)?;
                        let view = this.change_row(row, position, can_edit, &excluded, cx)?;
                        Some(this.changes_sift.place(&this.row_key(row), view))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .with_tracked_scrollbars(&self.changes_scroll)
        .h(px(self.changes_height.1))
        .w_full()
    }

    /// A group's header or one of its changes; `None` if it is no longer there.
    fn change_row(
        &self,
        row: Row,
        position: usize,
        can_edit: bool,
        excluded: &BTreeSet<String>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let p = theme::palette(cx);
        let editable = |this: &Self, key: &str| {
            !(this.busy || this.confirm.is_some() || !can_edit || this.change_locked(key))
        };
        match row {
            Row::Group(category) => {
                let keys: Vec<String> = self
                    .data
                    .changes
                    .iter()
                    .filter(|c| ChangeCategory::of(&c.key) == category)
                    .map(|c| c.key.clone())
                    .collect();
                let selected = keys.iter().filter(|k| !excluded.contains(*k)).count();
                let toggleable: Vec<String> =
                    keys.iter().filter(|k| editable(self, k)).cloned().collect();
                let all = selected == keys.len();
                let collapsed = self.collapsed_categories.contains(&category);
                let label = format!(
                    "{} | {selected}/{}",
                    category_label(category, cx),
                    keys.len()
                );
                Some(
                    div()
                        .h(px(32.))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            crate::ui::button::control(
                                ("global-change-group-fold", position),
                                if collapsed {
                                    tr(cx, "Expand", "Desplegar")
                                } else {
                                    tr(cx, "Collapse", "Plegar")
                                },
                                false,
                                move |this: &mut Self, _, cx| {
                                    this.fold_changes(category, cx);
                                    cx.notify();
                                },
                                cx,
                            )
                            .debug_selector(move || format!("global-change-group-fold-{position}"))
                            .p_0()
                            .w(px(26.))
                            .h(px(26.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            // Drawn, not a font glyph (its size and baseline vary):
                            // down when open, pointing right when folded.
                            .child(
                                crate::assets::icon("icons/chevrondown.svg", 14., p.text, cx).when(
                                    collapsed,
                                    |icon| {
                                        icon.with_transformation(gpui::Transformation::rotate(
                                            gpui::radians(-std::f32::consts::FRAC_PI_2),
                                        ))
                                    },
                                ),
                            ),
                        )
                        .child(
                            crate::ui::button::checkbox(
                                ("global-change-group", position),
                                label,
                                all,
                                toggleable.is_empty(),
                                move |this: &mut Self, _, cx| {
                                    for key in &toggleable {
                                        this.set_change_checked(key, !all);
                                    }
                                    cx.notify();
                                },
                                cx,
                            )
                            .debug_selector(move || format!("global-change-group-{position}"))
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                        )
                        .into_any_element(),
                )
            }
            Row::Change(index) => {
                let change = self.data.changes.get(index)?;
                let (sign, status, color) = match change.kind {
                    global::ChangeKind::Added => ("+", tr(cx, "Added", "Añadido"), p.action),
                    global::ChangeKind::Modified => ("~", tr(cx, "Modified", "Modificado"), p.text),
                    global::ChangeKind::Removed => ("−", tr(cx, "Removed", "Eliminado"), p.danger),
                };
                let key = change.key.clone();
                let label = if key == "resourcepacks/order" {
                    tr(
                        cx,
                        "Resource pack activation and order",
                        "Activación y orden de packs",
                    )
                } else if key == global::LOADER {
                    self.loader_change_label().unwrap_or_else(|| key.clone())
                } else {
                    key.clone()
                };
                let checked = !excluded.contains(&key);
                let disabled = !editable(self, &key);
                Some(
                    div()
                        .h(px(32.))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl(px(34.))
                        .child(div().w(px(18.)).text_color(rgb(color)).child(sign))
                        .child(
                            crate::ui::button::checkbox(
                                gpui::ElementId::Name(format!("global-change-{key}").into()),
                                format!("{status}: {label}"),
                                checked,
                                disabled,
                                move |this: &mut Self, _, cx| {
                                    this.set_change_checked(&key, !checked);
                                    cx.notify();
                                },
                                cx,
                            )
                            .debug_selector(move || format!("global-change-{index}"))
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .overflow_hidden(),
                        )
                        .into_any_element(),
                )
            }
        }
    }
    fn row_key(&self, row: Row) -> String {
        match row {
            Row::Group(category) => format!("group {category:?}"),
            Row::Change(index) => self
                .data
                .changes
                .get(index)
                .map(|change| change.key.clone())
                .unwrap_or_default(),
        }
    }
    fn keyed_rows(&self) -> impl Iterator<Item = (String, Row)> + '_ {
        let rows = self.change_rows().into_iter();
        rows.map(|row| (self.row_key(row), row))
    }
    /// Folds a group or opens it again: its changes go out and the rest closes the gap.
    fn fold_changes(&mut self, category: ChangeCategory, cx: &mut Context<Self>) {
        let was = View::of(&self.changes_scroll);
        let old: Vec<_> = self.keyed_rows().collect();
        if !self.collapsed_categories.remove(&category) {
            self.collapsed_categories.insert(category);
        }
        let new: Vec<_> = self.keyed_rows().map(|(key, _)| key).collect();
        let is = was.tall(changes_height(new.len()));
        let layout = Layout::rows(CHANGE_ROW);
        self.changes_sift.turn(layout, (was, old), (is, new), cx);
    }
    /// Moves what a fold left moving; once per frame.
    pub(super) fn follow_changes(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.changes_sift.tick(window, cx);
        let goal = changes_height(self.change_rows().len());
        let (height, now) = &mut self.changes_height;
        *now = height.follow(goal, window, cx);
    }
}
