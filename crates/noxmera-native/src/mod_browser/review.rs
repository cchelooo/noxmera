//! A compact, independently movable confirmation window; the browser owns the network work.
use super::*;
use crate::ui::button::checkbox;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Render, Role, WeakEntity, div, px, rgb, uniform_list};
use std::collections::HashSet;
pub struct DownloadReview {
    browser: WeakEntity<ModBrowser>,
    focus: FocusHandle,
    dependencies: bool,
    omitted: HashSet<ModKey>,
    expanded: HashSet<ModKey>,
    scroll: UniformListScrollHandle,
    _observer: Subscription,
}
#[derive(Clone)]
struct ReviewRow {
    key: ModKey,
    title: String,
    version: String,
    depth: usize,
    children: bool,
    installed: bool,
}
impl Focusable for DownloadReview {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl DownloadReview {
    pub fn new(browser: &Entity<ModBrowser>, cx: &mut Context<Self>) -> Self {
        let observer = cx.observe(browser, |_, _, cx| cx.notify());
        Self {
            browser: browser.downgrade(),
            focus: cx.focus_handle(),
            dependencies: true,
            omitted: HashSet::new(),
            expanded: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            _observer: observer,
        }
    }
    fn rows(&self, browser: &ModBrowser) -> Vec<ReviewRow> {
        if let Some(plan) = &browser.plan {
            fn walk(
                plan: &InstallPlan,
                index: usize,
                depth: usize,
                expanded: &HashSet<ModKey>,
                path: &mut HashSet<ModKey>,
                rows: &mut Vec<ReviewRow>,
            ) {
                if rows.len() >= 256 || depth > 8 {
                    return;
                }
                let item = &plan.files[index];
                let key = (item.choice.provider, item.choice.project.clone());
                if !path.insert(key.clone()) {
                    return;
                }
                rows.push(ReviewRow {
                    key: key.clone(),
                    title: item.choice.title.clone(),
                    version: item.version_name.clone(),
                    depth,
                    children: !item.required.is_empty(),
                    installed: item.installed.is_some(),
                });
                if expanded.contains(&key) {
                    for required in &item.required {
                        if let Some(index) = plan.files.iter().position(|file| {
                            (file.choice.provider, &file.choice.project)
                                == (required.0, &required.1)
                        }) {
                            walk(plan, index, depth + 1, expanded, path, rows);
                        }
                    }
                }
                path.remove(&key);
            }
            let mut rows = vec![];
            for (index, item) in plan.files.iter().enumerate() {
                if !item.dependency {
                    walk(
                        plan,
                        index,
                        0,
                        &self.expanded,
                        &mut HashSet::new(),
                        &mut rows,
                    );
                }
            }
            rows
        } else {
            browser
                .queue
                .iter()
                .map(|choice| {
                    let key = (choice.provider, choice.project.clone());
                    ReviewRow {
                        version: browser.version_names.get(&key).cloned().unwrap_or_default(),
                        key,
                        title: choice.title.clone(),
                        depth: 0,
                        children: false,
                        installed: false,
                    }
                })
                .collect()
        }
    }
    fn toggle(&mut self, key: ModKey, cx: &mut Context<Self>) {
        if !self.omitted.remove(&key) {
            self.omitted.insert(key);
        }
        cx.notify();
    }
}
impl Render for DownloadReview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let show_version =
            f32::from(window.viewport_size().width) >= crate::ui::typography::grow(600.);
        let browser = self.browser.upgrade();
        let data = browser.as_ref().map(|browser| browser.read(cx));
        let rows = data.map(|browser| self.rows(browser)).unwrap_or_default();
        let working = data.is_some_and(|browser| browser.working);
        let can_abort = data.is_some_and(|browser| browser.can_abort_download());
        let planning = data.is_some_and(|browser| browser.planning);
        let selection = data
            .and_then(|browser| browser.plan.as_ref())
            .map(|plan| plan.with_selection(self.dependencies, &self.omitted));
        let status = data.and_then(|browser| {
            if browser.installing {
                browser.status.clone()
            } else {
                browser
                    .plan_error
                    .clone()
                    .or_else(|| browser.status.clone())
            }
        });
        // Prism-like: mods install with Minecraft open, but only load at the next start.
        let live_mods = data.is_some_and(|browser| {
            browser.plan.as_ref().is_some_and(|plan| {
                plan.compatibility.kind == ContentKind::Mod
                    && matches!(
                        browser.game.state(plan.target()),
                        Some(noxmera_core::game::GameState::Running { .. })
                    )
            })
        });
        let missing = selection.as_ref().is_some_and(|selected| {
            data.and_then(|browser| browser.plan.as_ref())
                .is_some_and(|plan| {
                    plan.files.iter().any(|item| {
                        item.dependency
                            && item.installed.is_none()
                            && !selected.files.iter().any(|file| {
                                file.choice.provider == item.choice.provider
                                    && file.choice.project == item.choice.project
                            })
                    })
                })
        });
        let mut root = div()
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .font_family(crate::ui::typography::body(cx))
            .on_action(|_: &crate::CloseWindow, window, cx| {
                window.remove_window();
                cx.stop_propagation();
            })
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| {
                crate::ui::zone::focus_previous(window, cx)
            })
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            })
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::lg())
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(crate::i18n::text(cx, "Confirmar descarga")),
                )
            })
            .child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(if let Some(plan) = &selection {
                        crate::i18n::localized_format!(
                            cx,
                            "{} files to download | {:.1} MiB | {} already installed",
                            "{} archivos por descargar | {:.1} MiB | {} ya instalados",
                            plan.download_count(),
                            plan.download_bytes() as f64 / 1048576.,
                            plan.files
                                .iter()
                                .filter(|item| item.installed.is_some())
                                .count()
                        )
                    } else {
                        crate::i18n::localized_format!(
                            cx,
                            "{} files selected",
                            "{} archivos seleccionados",
                            rows.len()
                        )
                    }),
            );
        let row_count = rows.len();
        let list = uniform_list(
            "review-tree",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let p = theme::palette(cx);
                let browser = this.browser.upgrade();
                range
                    .map(|index| {
                        let row = &rows[index];
                        let key = row.key.clone();
                        let expanded = this.expanded.contains(&key);
                        let enabled = !working
                            && !planning
                            && !row.installed
                            && (row.depth == 0 || this.dependencies);
                        // Shared dependencies use the same checkbox key under every requesting mod.
                        let checked = !row.installed
                            && !this.omitted.contains(&key)
                            && (row.depth == 0 || this.dependencies);
                        let image = browser
                            .as_ref()
                            .and_then(|browser| browser.read(cx).review_icons.get(&key));
                        let icon = crate::images::catalog_tile(&row.title, image, px(28.), cx);
                        let arrow = if row.children {
                            let key = key.clone();
                            control(
                                ("review-expand", index),
                                crate::i18n::localized_format!(
                                    cx,
                                    "{} dependencies of {}",
                                    "{} dependencias de {}",
                                    crate::i18n::text(
                                        cx,
                                        if expanded { "Contraer" } else { "Expandir" }
                                    ),
                                    row.title
                                ),
                                working,
                                move |this, _, cx| {
                                    if !this.expanded.remove(&key) {
                                        this.expanded.insert(key.clone());
                                    }
                                    this.scroll = UniformListScrollHandle::new();
                                    cx.notify();
                                },
                                cx,
                            )
                            .size(px(20.))
                            .p_0()
                            .border_0()
                            .bg(rgb(if row.depth == 0 {
                                p.background
                            } else {
                                p.elevated
                            }))
                            .child(if expanded { "▾" } else { "▸" })
                            .into_any_element()
                        } else {
                            div().size(px(20.)).flex_shrink_0().into_any_element()
                        };
                        let check_key = key.clone();
                        div()
                            .id(("review-row", index))
                            .w_full()
                            .h(px(46.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .pl(px(8. + row.depth as f32 * 16.))
                            .pr_2()
                            .border_b_1()
                            .border_color(rgb(p.border))
                            .bg(rgb(if row.depth == 0 {
                                p.background
                            } else {
                                p.elevated
                            }))
                            .child(arrow)
                            .child(
                                control(
                                    ("review-check", index),
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Download {}",
                                        "Descargar {}",
                                        row.title
                                    ),
                                    !enabled,
                                    move |this, _, cx| this.toggle(check_key.clone(), cx),
                                    cx,
                                )
                                .role(Role::CheckBox)
                                .aria_description(crate::i18n::text(
                                    cx,
                                    if row.installed {
                                        "Ya instalado: no se descargará"
                                    } else if checked {
                                        "Seleccionado"
                                    } else {
                                        "Excluido"
                                    },
                                ))
                                .size(px(20.))
                                .p_0()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if checked {
                                    "✓"
                                } else {
                                    ""
                                }),
                            )
                            .child(icon)
                            .child(
                                div()
                                    .id(("review-name", index))
                                    .role(Role::Label)
                                    .aria_label(format!(
                                        "{} | {} | {}",
                                        row.title,
                                        row.version,
                                        crate::i18n::text(
                                            cx,
                                            if row.installed {
                                                "Ya instalado"
                                            } else if row.depth > 0 {
                                                "Dependencia requerida"
                                            } else {
                                                "Seleccionado"
                                            }
                                        )
                                    ))
                                    .flex_1()
                                    .min_w_0()
                                    .text_ellipsis()
                                    .child(row.title.clone()),
                            )
                            .when(show_version, |row_view| {
                                row_view.child(
                                    div()
                                        .w(px(130.))
                                        .min_w_0()
                                        .text_ellipsis()
                                        .text_size(crate::ui::typography::xs())
                                        .text_color(rgb(p.muted))
                                        .child(row.version.clone()),
                                )
                            })
                            .child(
                                div()
                                    .w(px(80.))
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(if row.installed { p.action } else { p.muted }))
                                    .child(crate::i18n::text(
                                        cx,
                                        if row.installed {
                                            "Ya instalado"
                                        } else if !checked {
                                            "Excluido"
                                        } else {
                                            "Descargar"
                                        },
                                    )),
                            )
                    })
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0()
        .with_tracked_scrollbars(&self.scroll);
        root = root.child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .border_1()
                .border_color(rgb(p.border))
                .rounded_none()
                .overflow_hidden()
                .child(list),
        );
        if planning {
            root = root.child(
                div()
                    .id("review-loading")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(
                        cx,
                        "Comprobando dependencias y mods instalados…",
                    ))
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(crate::i18n::text(
                        cx,
                        "Comprobando dependencias y mods instalados…",
                    ))
                    .child(crate::ui::progress::bar("review-loading-bar", None, cx)),
            );
        }
        if let Some(progress) = data.and_then(|browser| browser.download_panel(cx)) {
            root = root.child(progress);
        }
        if let Some(status) = status {
            root = root.child(
                div()
                    .id("review-status")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, status.as_str()))
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::text(cx, status)),
            );
        }
        if live_mods {
            root = root.child(
                div()
                    .id("review-live-warning")
                    .debug_selector(|| "review-live-warning".into())
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::localized_format!(
                        cx,
                        "Minecraft is running: new mods load when you restart the game, and changing files while it runs may cause errors.",
                        "Minecraft está abierto: los mods nuevos se cargan al reiniciar el juego y cambiar archivos con el juego abierto puede causar errores."
                    )),
            );
        }
        if missing {
            root = root.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::text(
                        cx,
                        "Hay dependencias excluidas. Los mods pueden no funcionar sin ellas.",
                    )),
            );
        }
        let disabled = working
            || planning
            || (self.dependencies && data.is_some_and(|browser| browser.plan_error.is_some()))
            || selection.as_ref().is_none_or(|plan| plan.files.is_empty());
        root.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .flex_shrink_0()
                .child(checkbox(
                    "review-dependencies",
                    crate::i18n::text(cx, "Descargar dependencias"),
                    self.dependencies,
                    working,
                    |this, _, cx| {
                        this.dependencies = !this.dependencies;
                        cx.notify();
                    },
                    cx,
                ))
                .child(div().flex_1())
                .child(button(
                    "review-cancel",
                    crate::i18n::text(cx, if working { "Abort" } else { "Cancelar" }),
                    working && !can_abort,
                    |this, window, cx| {
                        let downloading = this
                            .browser
                            .upgrade()
                            .is_some_and(|browser| browser.read(cx).installing);
                        if downloading {
                            let _ = this
                                .browser
                                .update(cx, |browser, cx| browser.abort_download(cx));
                        } else {
                            window.remove_window();
                        }
                    },
                    cx,
                ))
                .child(crate::ui::button::accent_button(
                    "review-install",
                    crate::i18n::text(cx, "Instalar"),
                    disabled,
                    |this, _, cx| {
                        let omitted = this.omitted.clone();
                        let dependencies = this.dependencies;
                        let _ = this.browser.update(cx, move |browser, cx| {
                            browser.install(dependencies, &omitted, cx)
                        });
                    },
                    cx,
                )),
        )
        .map(|body| {
            crate::platform::window_frame(
                crate::i18n::text(cx, "Confirmar descarga"),
                None,
                body,
                window,
                cx,
            )
        })
    }
}
