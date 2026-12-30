//! The sidebar: navigation entries, the hint when options are hidden below and the account
//! row.
use super::*;

impl Launcher {
    /// In a short window the Recents list squeezes the navigation; when options are
    /// hidden below, a small bar says so and scrolls there on click.
    pub(super) fn navigation_with_hint(
        &self,
        navigation: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = theme::palette(cx);
        let max = self.nav_scroll.max_offset().y;
        let more_below = max > px(1.) && self.nav_scroll.offset().y > px(1.) - max;
        div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .flex_shrink(1.)
            .min_h_0()
            .child(navigation)
            .when(more_below, |container| {
                container.child(
                    control(
                        "sidebar-more",
                        crate::i18n::text(cx, "More options below"),
                        false,
                        |this, _, cx| {
                            this.nav_scroll.scroll_to_bottom();
                            cx.notify();
                        },
                        cx,
                    )
                    .debug_selector(|| "sidebar-more".into())
                    .tab_stop(false)
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .border_0()
                    .border_t_1()
                    .border_color(rgb(palette.border))
                    .bg(rgb(palette.panel))
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .child(crate::assets::icon(
                        "icons/chevrondown.svg",
                        12.,
                        palette.muted,
                        cx,
                    ))
                    .child(crate::i18n::text(cx, "More options")),
                )
            })
    }
    /// A sidebar entry: clicking and the keyboard both go through `activate_nav`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn nav_entry(
        &self,
        item: NavItem,
        id: &'static str,
        label: impl Into<gpui::SharedString>,
        disabled: bool,
        selected: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let palette = theme::palette(cx);
        crate::ui::button::menu_entry(
            id,
            label,
            disabled,
            selected,
            move |this, window, cx| this.activate_nav(item, window, cx),
            cx,
        )
        .tab_stop(false)
        .w_full()
        .border_0()
        .when(self.nav_ring(item, window), |entry| {
            entry.border_1().border_color(rgb(palette.focus))
        })
    }
    pub(super) fn render_profile(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let account = self.accounts.read(cx);
        let name = account
            .name()
            .unwrap_or(if account.busy() {
                if crate::i18n::is_english(cx) {
                    "Loading…"
                } else {
                    "Cargando…"
                }
            } else {
                if crate::i18n::is_english(cx) {
                    "Sign in"
                } else {
                    "Iniciar sesión"
                }
            })
            .to_owned();
        let signed_in = account.name().is_some();
        let error = account.error().map(str::to_owned);
        let head = account.head();
        let mut avatar = div()
            .size(px(26.0))
            .flex_shrink_0()
            .rounded_none()
            .overflow_hidden()
            .bg(rgb(palette.selection))
            .flex()
            .items_center()
            .justify_center();
        avatar = if let Some(head) = head {
            avatar.child(img(head).size_full())
        } else {
            avatar
        };
        let mut profile = div().flex().flex_col().gap_2().flex_shrink_0().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    control(
                        "profile-account",
                        crate::i18n::localized_format!(
                            cx,
                            "Account: {name}",
                            "Cuenta: {name}",
                            name = name
                        ),
                        self.creation.is_some(),
                        |this, _, cx| this.open_account(cx),
                        cx,
                    )
                    .tab_stop(false)
                    .when(self.nav_ring(NavItem::Account, window), |c| {
                        c.border_color(rgb(palette.focus))
                    })
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(44.0))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_2()
                    .py_0()
                    .when(signed_in, |view| view.child(avatar))
                    .child(
                        div()
                            .min_w_0()
                            .text_center()
                            .map(crate::ui::typography::title(
                                crate::ui::typography::DISPLAY_TINY,
                                16.,
                                cx,
                            ))
                            .text_ellipsis()
                            .child(name),
                    ),
                )
                .child(
                    control(
                        "open-settings",
                        crate::i18n::text(cx, "Ajustes"),
                        self.creation.is_some(),
                        |this: &mut Self, _, cx| this.open_settings(cx),
                        cx,
                    )
                    .aria_label(crate::i18n::text(cx, "Ajustes"))
                    .tab_stop(false)
                    .when(self.nav_ring(NavItem::Settings, window), |c| {
                        c.border_color(rgb(palette.focus))
                    })
                    .w(px(44.0))
                    .h(px(44.0))
                    .p_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::assets::icon(
                        "icons/gear.svg",
                        18.,
                        palette.text,
                        cx,
                    )),
                ),
        );
        if let Some(error) = error {
            profile = profile.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.danger))
                    .child(crate::i18n::text(cx, error)),
            );
        }
        profile
    }
}

impl Launcher {
    /// Navigation, Recents and the account row.
    pub(super) fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let palette = theme::palette(cx);
        let navigation = div()
            .id("sidebar-navigation")
            .debug_selector(|| "sidebar-navigation".into())
            .flex()
            .flex_col()
            .w_full()
            .flex_shrink(1.)
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.nav_scroll)
            // Re-render so the "more options" hint follows the scroll position.
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .gap_1()
            .when(!crate::platform::OWN_TITLEBAR, |navigation| navigation.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .map(crate::ui::typography::title(crate::ui::typography::DISPLAY_TITLE, 24., cx))
                    .py_3()
                    .child(crate::assets::app_logo(18., window, cx))
                    .child("Noxmera"),
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .mb_1()
                    .debug_selector(|| "sidebar-label-minecraft".into())
                    .child("MINECRAFT"),
            )
            .child(
                self.nav_entry(
                    NavItem::Instances,
                    "instances-page",
                    crate::i18n::text(cx, "Instancias"),
                    self.busy || self.creation.is_some(),
                    matches!(self.screen, Screen::Instances),
                    window,
                    cx,
                )
                .debug_selector(|| "sidebar-instances".into()),
            )
            .child(self.nav_entry(
                NavItem::Skins,
                "open-skins",
                crate::i18n::text(cx, "Skins"),
                self.busy || self.creation.is_some(),
                matches!(self.screen, Screen::Skins(_)),
                window,
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .mt_3()
                    .child(crate::i18n::text(cx, "CONTENT")),
            )
            .children(
                [Provider::Modrinth, Provider::CurseForge]
                    .into_iter()
                    .map(|provider| {
                        let selected = matches!(&self.screen,
                            Screen::Catalog(catalog) if catalog.read(cx).catalog_provider() == provider);
                        self.nav_entry(
                            NavItem::Catalog(provider),
                            provider.label(),
                            provider.label(),
                            self.busy || self.creation.is_some(),
                            selected,
                            window,
                            cx,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .mt_3()
                    .child("GLOBAL"),
            )
            .child({
                let count = self.global.read(cx).pending_updates(cx);
                let label = if crate::i18n::is_english(cx) {
                    "Global instances"
                } else {
                    "Instancias globales"
                };
                let label = if count > 0 {
                    format!("{label} ({count})")
                } else {
                    label.into()
                };
                self.nav_entry(
                    NavItem::Global,
                    "global-instances",
                    label,
                    self.creation.is_some(),
                    matches!(self.screen, Screen::Global),
                    window,
                    cx,
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .mt_3()
                    .child(crate::i18n::text(cx, "FILES")),
            )
            .child(self.nav_entry(
                NavItem::Import,
                "files-import",
                crate::i18n::text(cx, "Import"),
                self.creation.is_some(),
                matches!(self.screen, Screen::Import(_)),
                window,
                cx,
            ))
            .child(
                self.nav_entry(
                    NavItem::Sync,
                    "files-sync",
                    crate::i18n::text(cx, "Sync"),
                    self.creation.is_some(),
                    matches!(self.screen, Screen::Sync(_)),
                    window,
                    cx,
                )
                .debug_selector(|| "sidebar-sync".into()),
            );
        let mut sidebar = div()
            .id("sidebar")
            .debug_selector(|| "sidebar".into())
            .track_focus(&self.nav_focus)
            .tab_index(0)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.nav_key(event, window, cx)
            }))
            .flex()
            .flex_col()
            .w(px(crate::ui::typography::grow(
                crate::platform::SIDEBAR_WIDTH,
            )))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(palette.panel))
            .border_r_1()
            .border_color(rgb(palette.border))
            .p_4()
            .gap_1()
            .child(self.navigation_with_hint(navigation, cx))
            .child(
                div()
                    .mt_3()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(cx, "RECIENTES")),
            );
        if self.library_indices.is_empty() {
            sidebar = sidebar.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(
                        cx,
                        if self.busy {
                            if crate::i18n::is_english(cx) {
                                "Loading…"
                            } else {
                                "Cargando…"
                            }
                        } else {
                            "Sin instancias"
                        },
                    )),
            );
        }
        sidebar = sidebar.child(
            uniform_list(
                "instance-list",
                self.library_indices.len(),
                cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                    let palette = theme::palette(cx);
                    range
                        .map(|index| {
                            let ring = this.nav_ring(NavItem::Recent(index), window);
                            let instance = &this.page.instances[this.library_indices[index]];
                            let name = instance.name.clone();
                            let menu_name = name.clone();
                            let held = this.holds_menu(&name, MenuOn::Recent);
                            let full = name.clone();
                            div()
                                .h(px(43.0))
                                .w_full()
                                .child(crate::ui::tooltip::full_name(
                                    crate::ui::motion::chosen(
                                        control(
                                            ("instance", index),
                                            name.clone(),
                                            this.busy
                                                || this.creation.is_some()
                                                || crate::global::launch_gate::waiting(
                                                    &instance.name,
                                                    cx,
                                                ),
                                            move |this, _, cx| this.launch(name.clone(), cx),
                                            cx,
                                        ),
                                        held,
                                        rgb(palette.hover),
                                        cx,
                                    )
                                    .when(held, |row| row.bg(rgb(palette.hover)))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                let menu = crate::ui::list_menu::ListMenu::on_list(
                                                    event.position,
                                                    &this.scroll,
                                                );
                                                this.open_menu(
                                                    menu_name.clone(),
                                                    MenuOn::Recent,
                                                    menu,
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            },
                                        ),
                                    )
                                    .tab_stop(false)
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .border_0()
                                    .when(ring, |row| {
                                        row.border_1().border_color(rgb(palette.focus))
                                    })
                                    .child(library_icon(instance, 20.0, cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_ellipsis()
                                            .child(instance.name.clone()),
                                    )
                                    .map(|row| match this.play_state(&instance.name) {
                                        PlayState::Idle => row,
                                        PlayState::Running => row.child(
                                            div()
                                                .id(("instance-running", index))
                                                .role(gpui::Role::Status)
                                                .aria_label(
                                                    instance_actions::play_label(
                                                        PlayState::Running,
                                                        cx,
                                                    )
                                                    .unwrap_or_default(),
                                                )
                                                .flex_shrink_0()
                                                .size(px(8.))
                                                .rounded_full()
                                                .bg(rgb(palette.action)),
                                        ),
                                        state @ PlayState::Preparing(_) => row.relative().child(
                                            div().absolute().left_2().right_2().bottom_0().child(
                                                crate::ui::progress::bar(
                                                    format!("instance-row-progress-{index}"),
                                                    instance_actions::play_fraction(state),
                                                    cx,
                                                )
                                                .h(px(3.)),
                                            ),
                                        ),
                                    })
                                    .bg(rgb(palette.panel)),
                                    &full,
                                    22,
                                ))
                        })
                        .collect()
                }),
            )
            .flex_1()
            .min_h(px(43. * self.library_indices.len().min(3) as f32))
            .track_scroll(&self.scroll),
        );
        sidebar = sidebar
            .child(crate::ui::glide::over("nav-glide", &self.nav_scroll))
            .child(crate::ui::glide::over(
                "recent-glide",
                &self.scroll.0.borrow().base_handle.clone(),
            ))
            .child(self.render_profile(window, cx));
        sidebar
    }
}
