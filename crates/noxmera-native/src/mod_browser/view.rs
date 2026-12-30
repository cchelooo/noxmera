//! Draws the catalog: results, project page and downloads.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Div, Render, Role, div, img, px, rgb, uniform_list};
const RESULT_ROW_HEIGHT: f32 = 72.;
pub(super) fn compact_action(button: gpui::Stateful<Div>) -> gpui::Stateful<Div> {
    button
        .h(px(32.))
        .py_0()
        .flex()
        .items_center()
        .justify_center()
        .line_height(crate::ui::typography::text(20.))
        .text_size(crate::ui::typography::text(
            crate::ui::typography::COMPACT_SIZE,
        ))
        .flex_shrink_0()
}
/// What a download is doing now, in one line.
pub(crate) fn progress_label(value: &mod_catalog::DownloadProgress, cx: &gpui::App) -> String {
    let fraction = value.fraction();
    if value.phase == mod_catalog::DownloadPhase::Installing {
        crate::i18n::localized_format!(
            cx,
            "Installing | {file} | {percent:.0}%",
            "Instalando | {file} | {percent:.0}%",
            file = value.file,
            percent = fraction * 100.
        )
    } else if value.phase == mod_catalog::DownloadPhase::Matching {
        crate::i18n::tr(
            cx,
            "Checking that all mods work together…",
            "Comprobando que todos los mods funcionen juntos…",
        )
    } else if matches!(
        value.phase,
        mod_catalog::DownloadPhase::CheckingLocal | mod_catalog::DownloadPhase::Reusing
    ) {
        crate::i18n::localized_format!(
            cx,
            "Checking/reusing local files {index}/{count} | {file} | {percent:.0}%",
            "Comprobando/reutilizando archivos locales {index}/{count} | {file} | {percent:.0}%",
            index = value.file_index,
            count = value.file_count,
            file = value.file,
            percent = fraction * 100.
        )
    } else {
        crate::i18n::localized_format!(
            cx,
            "Downloading {index}/{count} | {file} | {percent:.0}%",
            "Descargando {index}/{count} | {file} | {percent:.0}%",
            index = value.file_index,
            count = value.file_count,
            file = value.file,
            percent = fraction * 100.
        )
    }
}
impl ModBrowser {
    pub(super) fn bottom_controls(
        &self,
        footer: Div,
        install: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = theme::palette(cx);
        // Keep the controls together below the results, with the version next to its action.
        div()
            .debug_selector(|| "catalog-bottom-controls".into())
            .flex()
            .flex_wrap()
            .items_end()
            .gap_2()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .debug_selector(|| "catalog-sort-field".into())
                    .w(px(200.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(crate::i18n::text(cx, "Ordenar por")),
                    )
                    .child(self.sort_select.clone()),
            )
            .when(install, |row| {
                row.child(self.selection_status(cx).w(px(110.)).flex_shrink_0().pb_2())
            })
            .child(
                div()
                    .debug_selector(|| "catalog-version-field".into())
                    .flex_1()
                    .min_w(px(150.))
                    .max_w(px(400.))
                    .ml_auto()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(crate::i18n::text(cx, "Versión seleccionada")),
                    )
                    .child(self.version_select.clone()),
            )
            .child(crate::ui::zone::zone(
                footer
                    .debug_selector(|| "catalog-download-actions".into())
                    .min_h(px(32.)),
                &self.zones.actions,
            ))
    }

    /// Shared native content pane; creating a view does not allocate another browser/cache.
    pub(super) fn browse_content(
        &self,
        stacked: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(div().flex_1().min_w_0().child(self.query.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .gap_3()
                    .when(stacked, |panes| panes.flex_col())
                    .child(
                        self.results(cx)
                            .when(stacked, |pane| pane.min_h(px(RESULT_ROW_HEIGHT * 3. + 4.))),
                    )
                    .child(crate::ui::zone::skipped(
                        self.readme(window, cx)
                            .when(stacked, |pane| pane.min_h(px(200.))),
                        &self.zones.page,
                    )),
            )
    }
    pub(super) fn results(&self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let mut pane = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border))
            .rounded_none()
            .overflow_hidden()
            .track_focus(&self.zones.results)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.results_key(event, window, cx)
            }));
        // Row indices on screen: all of them, or those not installed (rows not
        // loaded yet stay, so scrolling keeps requesting pages).
        let shown = self.shown_rows();
        if !self.rows.is_empty() && shown.is_empty() {
            pane = pane.child(
                div()
                    .debug_selector(|| "download-all-installed".into())
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::localized_format!(
                        cx,
                        "Everything found is already installed.",
                        "Todo lo encontrado ya está instalado."
                    )),
            );
        } else if self.rows.is_empty() {
            pane = pane.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(p.muted))
                    .child(
                        if self.loading || self.debounce_task.is_some() || self.observed_composing {
                            crate::ui::progress::loading(
                                "download-search-loading",
                                crate::i18n::text(cx, "Buscando archivos…"),
                                cx,
                            )
                            .into_any_element()
                        } else {
                            crate::i18n::text(cx, "No se encontraron archivos").into_any_element()
                        },
                    ),
            );
        } else {
            pane = pane.child(
                uniform_list(
                    "download-results",
                    shown.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let p = theme::palette(cx);
                        let today = details::today();
                        let range = match (
                            shown.get(range.start),
                            range.end.checked_sub(1).and_then(|last| shown.get(last)),
                        ) {
                            (Some(&first), Some(&last)) => first..last + 1,
                            _ => 0..0,
                        };
                        this.visible_range = range.clone();
                        cx.defer_in(window, |this, _, cx| {
                            if let Some(offset) = this.rows.request(this.visible_range.clone()) {
                                this.fetch_page(offset, cx);
                            }
                            this.load_icons(cx);
                        });
                        range
                            .filter(|index| shown.binary_search(index).is_ok())
                            .map(|index| {
                                let Some(row) = this.rows.get(index) else {
                                    return div()
                                        .h(px(RESULT_ROW_HEIGHT))
                                        .w_full()
                                        .p_3()
                                        .text_color(rgb(p.muted))
                                        .child(crate::i18n::text(cx, "Cargando…"))
                                        .into_any_element();
                                };
                                let selected = this
                                    .selected
                                    .as_ref()
                                    .is_some_and(|project| project.id == row.project.id);
                                let queued = this.queue.iter().any(|choice| {
                                    choice.provider == this.provider
                                        && choice.project == row.project.id
                                });
                                let installed = this.installed_projects.contains(&row.project.id);
                                let pack_installed =
                                    this.explorer.as_ref().is_some_and(|explorer| {
                                        explorer.kind == BrowseType::Modpack
                                            && explorer
                                                .installed_packs
                                                .get(&this.provider)
                                                .is_some_and(|projects| {
                                                    projects.contains(&row.project.id)
                                                })
                                    });
                                let check_key = row.project.id.clone();
                                let check_label = row.project.title.clone();
                                let mut icon = div()
                                    .size(px(40.))
                                    .flex_shrink_0()
                                    .rounded_none()
                                    .overflow_hidden()
                                    .bg(rgb(p.selection))
                                    .flex()
                                    .items_center()
                                    .justify_center();
                                let arrived = row.image.is_some();
                                let logo = div().flex().child(if let Some(image) = &row.image {
                                    img(image.clone()).size(px(40.)).into_any_element()
                                } else {
                                    let letter = row.project.title.chars().next();
                                    letter.unwrap_or('?').to_string().into_any_element()
                                });
                                icon = icon.child(crate::ui::motion::arrive(
                                    format!("logo {}", row.project.id),
                                    arrived,
                                    logo,
                                    cx,
                                ));
                                let backgrounds = if pack_installed {
                                    (p.action_bg, p.action_hover)
                                } else if queued {
                                    (p.action_bg, p.queued_result_hover)
                                } else if installed {
                                    (p.installed_result, p.hover)
                                } else {
                                    (p.elevated, p.hover)
                                };
                                let view = crate::ui::button::control_with_colors(
                                    ("download-result", index),
                                    row.project.title.clone(),
                                    this.working,
                                    move |this, _, cx| this.select(index, cx),
                                    backgrounds,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, event: &gpui::ClickEvent, _, cx| {
                                        if event.click_count() >= 2 {
                                            this.select_latest(index, cx);
                                        }
                                    },
                                ))
                                .w_full()
                                .h(px(RESULT_ROW_HEIGHT))
                                .flex()
                                .items_center()
                                .gap_2()
                                .rounded_none()
                                .border_0()
                                .border_b_1()
                                .map(|view| match pack_installed {
                                    false => crate::ui::motion::underlined(
                                        view,
                                        &row.project.id,
                                        selected,
                                        cx,
                                    ),
                                    true => view.border_l_2().border_color(rgb(if selected {
                                        p.focus
                                    } else {
                                        p.action
                                    })),
                                })
                                .tab_stop(false)
                                .when(this.result_ring(index, window), |row| {
                                    row.border_1().border_color(rgb(p.focus))
                                })
                                .aria_description(crate::i18n::localized_format!(
                                    cx,
                                    "{}{}Double-click to select the latest compatible version.",
                                    "{}{}Doble clic para seleccionar la última versión compatible.",
                                    if installed || pack_installed {
                                        if crate::i18n::is_english(cx) {
                                            "Installed. "
                                        } else {
                                            "Instalado. "
                                        }
                                    } else {
                                        ""
                                    },
                                    if queued {
                                        if crate::i18n::is_english(cx) {
                                            "Selected for download. "
                                        } else {
                                            "Seleccionado para descargar. "
                                        }
                                    } else {
                                        ""
                                    }
                                ))
                                .when(
                                    this.explorer.is_none() || this.installs_to_instance(),
                                    |row| {
                                        row.child(
                                            crate::ui::button::bare_control(
                                                ("download-check", index),
                                                check_label.clone(),
                                                this.working,
                                                move |this: &mut Self, _, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_result(index, cx);
                                                },
                                                cx,
                                            )
                                            .debug_selector(move || {
                                                format!("download-check-{index}")
                                            })
                                            .role(gpui::Role::CheckBox)
                                            .tab_stop(false)
                                            .size(px(18.))
                                            .p_0()
                                            .flex_shrink_0()
                                            .border_0()
                                            .child(
                                                crate::ui::tick::tick(
                                                    check_key.clone(),
                                                    queued,
                                                    crate::ui::tick::Tone::Item,
                                                )
                                                .disabled(this.working)
                                                .size(18.),
                                            ),
                                        )
                                    },
                                )
                                .child(icon)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_ellipsis()
                                                        .child(row.project.title.clone()),
                                                )
                                                .child(this.result_facts(&row.project, today, cx))
                                                .when(pack_installed, |title| {
                                                    title.child(
                                                        div()
                                                            .debug_selector(move || {
                                                                format!("installed-pack-{index}")
                                                            })
                                                            .flex_shrink_0()
                                                            .text_size(crate::ui::typography::xs())
                                                            .text_color(rgb(p.action))
                                                            .child(crate::i18n::text(
                                                                cx,
                                                                "Installed",
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::ui::typography::xs())
                                                .text_color(rgb(p.muted))
                                                .text_ellipsis()
                                                .child(row.project.summary.clone()),
                                        ),
                                );
                                this.arriving.place(&row.project.id, view)
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .with_tracked_scrollbars(&self.scroll),
            );
        }
        pane = pane.when(self.installed_error.is_some(), |pane| {
            let message = crate::i18n::localized_format!(
                cx,
                "Could not check which files are installed.",
                "No se pudo comprobar qué archivos están instalados."
            );
            pane.child(
                div()
                    .id("installed-check-error")
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(crate::i18n::shown(cx, &message)),
                    )
                    .child(
                        button(
                            "retry-installed",
                            crate::i18n::text(cx, "Reintentar"),
                            self.working,
                            |this, _, cx| this.refresh_installed(cx),
                            cx,
                        )
                        .map(compact_action),
                    ),
            )
        });
        pane.when(self.rows.retry().is_some(), |pane| {
            pane.child(div().p_2().flex_shrink_0().child(button(
                "download-retry",
                crate::i18n::text(cx, "Reintentar"),
                self.loading,
                |this, _, cx| {
                    if let Some(offset) = this.rows.retry() {
                        this.fetch_page(offset, cx);
                    }
                },
                cx,
            )))
        })
    }
    pub(super) fn download_panel(&self, cx: &gpui::App) -> Option<Div> {
        if !self.installing {
            return None;
        }
        let p = theme::palette(cx);
        let value = self.download_progress.as_ref();
        let fraction = value.map_or(0., mod_catalog::DownloadProgress::fraction);
        let label = if self
            .download_control
            .as_ref()
            .is_some_and(DownloadControl::is_aborted)
        {
            crate::i18n::text(cx, "Cancelando descarga…").to_string()
        } else if let Some(value) = value {
            progress_label(value, cx)
        } else {
            crate::i18n::text(cx, "Preparando descarga…").to_string()
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .flex_shrink_0()
                .min_w_0()
                .child(
                    div()
                        .id("download-progress-label")
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .truncate()
                        .child(label),
                )
                .when_some(value.filter(|value| value.phase != mod_catalog::DownloadPhase::Matching), |panel, value| {
                    let stats = crate::i18n::localized_format!(cx,
                        "Downloaded: {downloaded:.1} MiB | Reused: {reused:.1} MiB | Total: {total:.1} MiB",
                        "Descargados: {downloaded:.1} MiB | Reutilizados: {reused:.1} MiB | Total: {total:.1} MiB",
                        downloaded = value.downloaded_bytes as f64 / 1048576.,
                        reused = value.reused_bytes as f64 / 1048576.,
                        total = value.total_bytes as f64 / 1048576.);
                    panel.child(div().id("download-progress-stats").role(Role::Label).aria_label(stats.clone()).text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).truncate().child(stats))
                })
                .child(crate::ui::progress::bar(
                    "download-progress-bar",
                    value
                        .is_none_or(|value| value.phase != mod_catalog::DownloadPhase::Matching)
                        .then_some(fraction),
                    cx,
                )),
        )
    }
    /// A single-line status slot keeps progress from changing the action layout.
    pub(super) fn selection_status(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let label = if self.planning {
            crate::i18n::text(cx, "Comprobando dependencias…").to_string()
        } else {
            crate::i18n::localized_format!(
                cx,
                "{} files selected",
                "{} archivos seleccionados",
                self.queue.len()
            )
        };
        div()
            .id("selection-status")
            .flex_1()
            .min_w_0()
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(theme::palette(cx).muted))
            .truncate()
            .role(Role::Label)
            .aria_label(label.clone())
            .child(label)
    }
    /// The editor and Content keep selection in the same footer as review/cancel.
    pub(super) fn selection_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let queued = self.selected.as_ref().is_some_and(|project| {
            self.queue.iter().any(|choice| {
                choice.provider == self.provider
                    && choice.project == project.id
                    && Some(&choice.version) == self.version.as_ref()
            })
        });
        let can_select = !self.working
            && self
                .compatibility
                .as_ref()
                .is_some_and(Compatibility::can_install)
            && self
                .selected_release()
                .is_some_and(|release| release.file.is_some());
        button(
            id,
            crate::i18n::text(
                cx,
                if queued {
                    "Quitar de la descarga"
                } else {
                    "Seleccionar para descargar"
                },
            ),
            !can_select,
            |this, _, cx| this.toggle_selection(cx),
            cx,
        )
        .map(compact_action)
    }
    pub(super) fn readme(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let mut pane = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border))
            .rounded_none()
            .p_3()
            .gap_2();
        if let Some(project) = &self.selected {
            pane = pane.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(crate::ui::motion::appear(
                        format!("project {}", project.id),
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(project.title.clone()),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .child(format!(
                                        "{} | {}",
                                        project.author,
                                        self.provider.label()
                                    )),
                            ),
                        cx,
                    ))
                    .child(
                        button(
                            "download-project",
                            crate::i18n::text(cx, "Ver en el sitio"),
                            false,
                            |this, _, cx| {
                                if let Some(project) = &this.selected {
                                    let valid = mod_catalog::safe_project_link(&project.url);
                                    if valid {
                                        cx.open_url(&project.url);
                                    } else {
                                        this.status =
                                            Some("El enlace del proyecto no es válido".into());
                                        cx.notify();
                                    }
                                }
                            },
                            cx,
                        )
                        .flex_shrink_0(),
                    ),
            );
            pane = pane
                .children(self.dependency_line(cx))
                .child(self.detail_tabs(window, cx));
        }
        if self.selected.is_some()
            && !self.loading_details
            && self.shown_tab() == details::Tab::Mods
        {
            let mods = self.mods_panel(cx);
            return pane.child(self.tab_page(mods, cx));
        }
        let mut body = div()
            .id("download-readme")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .overflow_x_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(crate::ui::typography::sm());
        if self.loading_details {
            body = body.child(crate::ui::progress::loading(
                "download-details-loading",
                crate::i18n::text(cx, "Cargando descripción y versiones…"),
                cx,
            ));
        } else if self.selected.is_some() && self.shown_tab() != details::Tab::Description {
            body = self.detail_body(body, window, cx);
        } else if let Some(description) = &self.description {
            if description.blocks.is_empty() {
                body = body.child(crate::i18n::text(
                    cx,
                    "Este proyecto no incluye una descripción.",
                ));
            }
            let mut blocks = description.blocks.iter().enumerate().peekable();
            while let Some((index, block)) = blocks.next() {
                if let Some(picture) = &block.image {
                    let mut row = div()
                        .id(("readme-image-row", index))
                        .debug_selector(move || format!("readme-image-row-{index}"))
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .flex_shrink_0();
                    row = match picture.alignment {
                        description::Alignment::Start => row.justify_start(),
                        description::Alignment::Center => row.justify_center(),
                        description::Alignment::End => row.justify_end(),
                    };
                    let mut any = false;
                    if let Some(image) = self.readme_picture(index, block, cx) {
                        row = row.child(image);
                        any = true;
                    }
                    while blocks.peek().is_some_and(|(_, next)| {
                        next.image
                            .as_ref()
                            .is_some_and(|next| next.row == picture.row)
                    }) {
                        let (index, block) = blocks.next().unwrap();
                        if let Some(image) = self.readme_picture(index, block, cx) {
                            row = row.child(image);
                            any = true;
                        }
                    }
                    if any {
                        body = body.child(row);
                    }
                    continue;
                }
                let mut line = div()
                    .id(("readme-block", index))
                    .role(Role::Label)
                    .aria_label(block.text.clone())
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(block.text.clone());
                if block.heading {
                    line = line
                        .text_size(crate::ui::typography::lg())
                        .font_weight(gpui::FontWeight::BOLD);
                }
                if block.code {
                    line = line
                        .font_family(crate::ui::typography::code(cx))
                        .text_size(crate::ui::typography::xs())
                        .p_2()
                        .rounded_none()
                        .bg(rgb(p.elevated));
                }
                body = body.child(line);
            }
            if description.truncated {
                body = body.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(crate::i18n::text(
                            cx,
                            "Se muestran hasta 500 versiones compatibles.",
                        )),
                );
            }
            if description.versions.is_empty() {
                body = body.child(div().text_color(rgb(p.warning)).child(crate::i18n::text(
                    cx,
                    "No hay versiones compatibles con esta instancia.",
                )));
            } else if self
                .selected_release()
                .is_some_and(|release| release.file.is_none())
            {
                body=body.child(div().text_color(rgb(p.warning)).child(crate::i18n::text(cx, "El autor no permite descargar este archivo desde el launcher. Usa Ver en el sitio.")));
            }
        } else {
            body = body.child(crate::i18n::text(
                cx,
                "Selecciona un elemento para leer su descripción.",
            ));
        }
        pane.child(self.tab_page(body.with_tracked_scrollbars(&self.zones.readme), cx))
    }
}

impl Render for ModBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.query_changed(cx); // Also resumes a query typed while an installation was busy.
        self.arriving.tick(window, cx);
        if self.explorer.is_some() {
            return self.render_explorer(window, cx).into_any_element();
        }
        let p = theme::palette(cx);
        let stacked = f32::from(window.viewport_size().width) < crate::ui::typography::grow(680.);
        self.sort_select
            .update(cx, |select, cx| select.set_disabled(self.working, cx));
        self.version_select.update(cx, |select, cx| {
            select.set_disabled(self.working || self.loading_details, cx)
        });
        let mut root = div()
            .id("download-browser-window")
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .bg(rgb(p.background))
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .text_color(rgb(p.text))
            .on_action(cx.listener(|this, _: &crate::CloseWindow, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.cancel(cx);
                    cx.stop_propagation();
                } else if event.keystroke.key == "enter"
                    && this.query.focus_handle(cx).is_focused(window)
                {
                    this.search(0, cx);
                    cx.stop_propagation();
                }
            }))
            .when(!crate::platform::OWN_TITLEBAR, |view| {
                view.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_size(crate::ui::typography::xl())
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(crate::i18n::localized_format!(
                                    cx,
                                    "Download {} | {}",
                                    "Descargar {} | {}",
                                    crate::i18n::text(cx, self.kind.label()),
                                    self.name
                                )),
                        )
                        .child(button(
                            "download-close",
                            "×",
                            false,
                            |this, _, cx| this.cancel(cx),
                            cx,
                        )),
                )
            });
        if let Some(compat) = &self.compatibility
            && !compat.can_install()
        {
            root = root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.warning)).child(
                crate::i18n::localized_format!(cx,
                    "Minecraft {} | Vanilla: create an instance with Fabric, Forge, NeoForge or Quilt to install mods.",
                    "Minecraft {} | Vanilla: crea una instancia con Fabric, Forge, NeoForge o Quilt para instalar mods.",
                    compat.minecraft),
            ));
        }
        {
            let sidebar =
                crate::ui::zone::zone(div(), &self.zones.providers)
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .flex_shrink_0()
                    .children([Provider::Modrinth, Provider::CurseForge].into_iter().map(
                        |provider| {
                            crate::ui::button::choice(
                                provider.label(),
                                provider.label(),
                                self.working,
                                self.provider == provider,
                                move |this, _, cx| this.provider(provider, cx),
                                cx,
                            )
                        },
                    ));
            root = root.child(sidebar);
            if self.browse_type().is_some() {
                root = root.child(crate::ui::zone::zone(
                    self.catalog_filter_controls(f32::from(window.viewport_size().width) - 32., cx),
                    &self.zones.filters,
                ));
            }
            root = root.child(self.browse_content(stacked, window, cx));
        }
        if let Some(progress) = self.download_panel(cx) {
            root = root.child(progress);
        }
        root = root.children(self.render_pack_success(cx));
        if let Some(status) = &self.status {
            root = root.child(crate::ui::motion::notice(
                status,
                div()
                    .id("download-status")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, status.as_str()))
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(if self.working { p.muted } else { p.warning }))
                    .child(crate::i18n::text(cx, status.as_str())),
                cx,
            ));
        }
        let footer = div().flex().items_center().gap_2().flex_shrink_0().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(self.selection_button("download-select", cx))
                .child(
                    button(
                        "download-cancel",
                        crate::i18n::text(cx, if self.installing { "Abort" } else { "Cancelar" }),
                        self.installing && !self.can_abort_download(),
                        |this, _, cx| this.cancel(cx),
                        cx,
                    )
                    .map(compact_action),
                )
                .child(
                    button(
                        "download-review",
                        crate::i18n::text(cx, "Revisar e instalar"),
                        self.queue.is_empty() || self.working,
                        |this, _, cx| this.review(cx),
                        cx,
                    )
                    .map(compact_action),
                ),
        );
        let footer = self.bottom_controls(footer, true, cx);
        let content = root.child(footer);
        let content = if stacked || f32::from(window.viewport_size().height) < 620. {
            div()
                .id("download-browser-scroll")
                .size_full()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    // Bound both inner scroll panes even when a long README is loaded.
                    // An automatic height lets the README expand the whole dialog.
                    content.h(px(if stacked { 960. } else { 620. })),
                )
        } else {
            div()
                .id("download-browser-scroll")
                .size_full()
                .child(content)
        };
        crate::platform::window_frame(
            crate::i18n::localized_format!(
                cx,
                "Download {} | {}",
                "Descargar {} | {}",
                crate::i18n::text(cx, self.kind.label()),
                self.name
            )
            .into(),
            None,
            content.with_scrollbars(),
            window,
            cx,
        )
    }
}
