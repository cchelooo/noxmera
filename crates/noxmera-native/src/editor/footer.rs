//! The editor footer: Launch/Kill and play time, the search field of each list and its
//! select-all and delete shortcuts.
use super::*;

impl InstanceEditor {
    pub(super) fn render_actions(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let p = theme::palette(cx);
        let running = matches!(self.game.state(&self.name), Some(GameState::Running { .. }));
        // Last in the Tab order: list, search, buttons (group 2), these (3).
        let actions = crate::ui::zone::zone(div(), &self.game_focus)
            .tab_group()
            .tab_index(3)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .child(
                crate::ui::button::compact_button(
                    "editor-launch",
                    crate::i18n::text(cx, crate::global::launch_gate::launch_label(&self.name, cx)),
                    self.busy
                        || self.launching
                        || self.game.is_active(&self.name)
                        || crate::global::launch_gate::waiting(&self.name, cx),
                    |this, _, cx| this.launch(cx),
                    cx,
                )
                .debug_selector(|| "editor-launch".into()),
            )
            .child(
                crate::ui::button::compact_button(
                    "editor-kill",
                    crate::i18n::text(cx, "Terminar"),
                    !running || self.killing,
                    |this, _, cx| this.kill(cx),
                    cx,
                )
                .debug_selector(|| "editor-kill".into())
                .text_color(rgb(if running && !self.killing {
                    p.danger
                } else {
                    p.disabled
                })),
            )
            .child(
                crate::ui::button::compact_button(
                    "editor-close",
                    crate::i18n::text(cx, "Cerrar"),
                    false,
                    |_, window, _| window.remove_window(),
                    cx,
                )
                .debug_selector(|| "editor-close".into()),
            );
        div()
            .id("editor-game-actions")
            .w(px(self.columns.actions))
            .justify_end()
            .role(Role::Group)
            .aria_label(crate::i18n::text(cx, "Controles de Minecraft"))
            .h(px(crate::ui::button::COMPACT_HEIGHT))
            .flex()
            .flex_shrink_0()
            .items_center()
            .child(actions)
    }
    pub(super) fn render_played(&self, cx: &gpui::App) -> gpui::Stateful<Div> {
        let show = self.editor.as_ref().is_some_and(|editor| {
            cx.global::<crate::settings::Preferences>()
                .0
                .resolve_launch(&editor.document.instance.launch_settings)
                .time()
                .show
        });
        div()
            .id("editor-played")
            .debug_selector(|| "editor-played".into())
            .line_height(crate::ui::typography::text(16.))
            .w_full()
            .min_w_0()
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(theme::palette(cx).muted))
            .when(show, |label| {
                label.child(crate::i18n::localized_format!(
                    cx,
                    "Played: {}",
                    "Tiempo jugado: {}",
                    crate::ui::panels::format_duration(
                        self.play_time,
                        cx.global::<crate::settings::Preferences>()
                            .0
                            .minecraft
                            .always_hours
                    )
                ))
            })
    }
    pub(super) fn footer_search(
        &self,
        cx: &gpui::App,
    ) -> Option<(&'static str, Entity<TextInput>)> {
        let (selector, input) = match self.section {
            Section::Mods => ("mods-search", self.mods.read(cx).footer_search()),
            Section::Resources => (
                "mods-search",
                self.resources
                    .as_ref()
                    .and_then(|v| v.read(cx).footer_search()),
            ),
            Section::Shaders => (
                "mods-search",
                self.shaders
                    .as_ref()
                    .and_then(|v| v.read(cx).footer_search()),
            ),
            Section::Worlds => (
                "worlds-search",
                self.worlds
                    .as_ref()
                    .and_then(|v| v.read(cx).footer_search()),
            ),
            Section::Schematics => (
                "schematics-search",
                self.schematics
                    .as_ref()
                    .and_then(|v| v.read(cx).footer_search()),
            ),
            Section::Servers => (
                "servers-search",
                self.servers
                    .as_ref()
                    .and_then(|v| v.read(cx).footer_search()),
            ),
            Section::Screenshots => (
                "screenshots-search",
                self.screenshots
                    .as_ref()
                    .and_then(|v| v.read(cx).footer_search()),
            ),
            _ => return None,
        };
        input.map(|input| (selector, input))
    }
    pub(super) fn focus_footer_search(
        &mut self,
        _: &crate::ui::list_search::FocusSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, input)) = self.footer_search(cx) {
            input.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            cx.propagate();
        }
    }
    pub(super) fn select_list_all(
        &mut self,
        action: &crate::ui::list_search::SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.section {
            Section::Mods => self
                .mods
                .update(cx, |view, cx| view.select_all(action, window, cx)),
            Section::Resources => {
                if let Some(view) = &self.resources {
                    view.update(cx, |view, cx| view.select_all(action, window, cx));
                }
            }
            Section::Shaders => {
                if let Some(view) = &self.shaders {
                    view.update(cx, |view, cx| view.select_all(action, window, cx));
                }
            }
            Section::Worlds => {
                if let Some(view) = &self.worlds {
                    view.update(cx, |view, cx| view.select_all(action, window, cx));
                }
            }
            Section::Schematics => {
                if let Some(view) = &self.schematics {
                    view.update(cx, |view, cx| view.select_all(action, window, cx));
                }
            }
            Section::Servers => {
                if let Some(view) = &self.servers {
                    view.update(cx, |view, cx| view.select_all(action, window, cx));
                }
            }
            Section::Screenshots => {
                if let Some(view) = &self.screenshots {
                    view.update(cx, |view, cx| view.select_all(action, window, cx));
                }
            }
            _ => cx.propagate(),
        }
    }
    pub(super) fn delete_list_selection(
        &mut self,
        action: &crate::ui::list_search::DeleteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.section {
            Section::Mods => self
                .mods
                .update(cx, |view, cx| view.delete_selection(action, window, cx)),
            Section::Resources => {
                if let Some(view) = &self.resources {
                    view.update(cx, |view, cx| view.delete_selection(action, window, cx));
                }
            }
            Section::Shaders => {
                if let Some(view) = &self.shaders {
                    view.update(cx, |view, cx| view.delete_selection(action, window, cx));
                }
            }
            Section::Worlds => {
                if let Some(view) = &self.worlds {
                    view.update(cx, |view, cx| view.delete_selection(action, window, cx));
                }
            }
            Section::Schematics => {
                if let Some(view) = &self.schematics {
                    view.update(cx, |view, cx| view.delete_selection(action, window, cx));
                }
            }
            Section::Servers => {
                if let Some(view) = &self.servers {
                    view.update(cx, |view, cx| view.delete_selection(action, window, cx));
                }
            }
            Section::Screenshots => {
                if let Some(view) = &self.screenshots {
                    view.update(cx, |view, cx| view.delete_selection(action, window, cx));
                }
            }
            _ => cx.propagate(),
        }
    }
    pub(super) fn render_game_footer(&self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let search = self.footer_search(cx);
        let status = div()
            .flex_1()
            .min_w_0()
            .when_some(self.message.as_ref(), |view, message| {
                let label = crate::i18n::text(cx, message);
                view.child(
                    div()
                        .id("editor-status")
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .truncate()
                        .child(label),
                )
            })
            // Saving, applying or checking in the background: show it is still working.
            .when(self.busy, |view| {
                view.flex().items_center().gap_2().child(
                    div()
                        .w(px(72.))
                        .flex_shrink_0()
                        .child(crate::ui::progress::bar("editor-busy", None, cx)),
                )
            });
        div()
            .debug_selector(|| "editor-footer".into())
            .h(px(crate::ui::button::COMPACT_HEIGHT + 16.))
            .flex_shrink_0()
            .w_full()
            .flex()
            .child(
                div()
                    .w(px(self.columns.navigation))
                    .h_full()
                    .flex_shrink_0()
                    .px_3()
                    .pb_4()
                    .bg(rgb(p.panel))
                    .border_r_1()
                    .border_color(rgb(p.border))
                    .flex()
                    .items_center()
                    .child(self.render_played(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_4()
                    .pb_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(if let Some((selector, input)) = search {
                        // A group like the list's pane (index 0): the search
                        // ties with the rows and follows them, before the
                        // buttons (group 2 inside the pane) and Launch (3).
                        let search_box = div()
                            .tab_group()
                            .debug_selector(move || selector.to_owned())
                            .flex_1()
                            .min_w_0()
                            .h(px(crate::ui::button::COMPACT_HEIGHT));
                        if let Some(action) = self.pack_update_action(cx) {
                            search_box
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w_0().h_full().child(input))
                                .child(action)
                        } else {
                            search_box.child(input)
                        }
                    } else {
                        status
                    })
                    .child(self.render_actions(cx)),
            )
    }
}

impl InstanceEditor {
    /// Ctrl+C, Ctrl+V and F2 when the editor (not the list) has focus: the
    /// visible list runs the same action as its right-click menu.
    pub(super) fn list_action(
        &mut self,
        action: crate::ui::list_menu::ListAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.section {
            Section::Mods => self
                .mods
                .update(cx, |view, cx| view.run_list_action(action, window, cx)),
            Section::Resources | Section::Shaders => {
                let pane = if self.section == Section::Resources {
                    &self.resources
                } else {
                    &self.shaders
                };
                if let Some(view) = pane {
                    view.update(cx, |view, cx| view.run_list_action(action, window, cx));
                }
            }
            Section::Worlds => {
                if let Some(view) = &self.worlds {
                    view.update(cx, |view, cx| view.run_list_action(action, window, cx));
                }
            }
            Section::Schematics => {
                if let Some(view) = &self.schematics {
                    view.update(cx, |view, cx| view.run_list_action(action, window, cx));
                }
            }
            Section::Servers => {
                if let Some(view) = &self.servers {
                    view.update(cx, |view, cx| view.run_list_action(action, window, cx));
                }
            }
            Section::Screenshots => {
                if let Some(view) = &self.screenshots {
                    view.update(cx, |view, cx| view.run_list_action(action, window, cx));
                }
            }
            _ => cx.propagate(),
        }
    }
}
