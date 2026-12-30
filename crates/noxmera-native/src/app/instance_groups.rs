//! Collapsible, virtualized group rows and native card drag and drop.
use super::instance_actions::PlayState;
use super::{Launcher, MenuOn, instance_icon, library_icon};
use crate::{assets::icon, theme, ui::button::control};
use gpui::{
    Context, Div, MouseButton, Render, Role, ScrollHandle, UniformListScrollHandle, Window, div,
    list, prelude::*, px, rgb,
};
use noxmera_core::{
    InstancePage,
    instances::DEFAULT_GROUP,
    launcher_settings::{CardSize, LibraryLayout, LibrarySort},
};
use std::collections::BTreeMap;

pub(super) const CARD: f32 = 140.;
pub(super) const STEP: f32 = 152.;
/// Card edge, distance between cards and icon edge for a card size.
pub(super) fn metrics(size: CardSize) -> (f32, f32, f32) {
    match size {
        CardSize::Small => (108., 118., 52.),
        CardSize::Medium => (CARD, STEP, 72.),
        CardSize::Large => (184., 198., 104.),
    }
}
/// The last card of a vertical row may reach into the right padding (24 px)
/// by this much: a row wraps near the window edge, not at the padding.
const RIGHT_SLACK: f32 = 16.;
/// Cards per row in the vertical layout for the cards area `width`.
pub(super) fn vertical_columns(width: gpui::Pixels, size: CardSize) -> usize {
    let (card, step, _) = metrics(size);
    (((f32::from(width) + RIGHT_SLACK + step - card) / step).floor() as usize).max(1)
}
/// Width of the cards area (window minus sidebar and padding), as drawn.
pub(super) fn cards_width(window: &Window, size: CardSize) -> gpui::Pixels {
    (window.viewport_size().width - px(268.)).max(px(metrics(size).0))
}
pub(super) struct InstanceGroup {
    pub name: String,
    pub indices: Vec<usize>,
}
impl Launcher {
    pub(super) fn set_page(&mut self, page: InstancePage) {
        if self
            .hovered_instance
            .as_ref()
            .is_some_and(|name| !page.instances.iter().any(|i| &i.name == name))
        {
            self.hovered_instance = None;
        }
        let previous_recent = self
            .page
            .instances
            .first()
            .map(|instance| instance.name.clone());
        let previous_first: std::collections::HashMap<_, _> = self
            .groups
            .iter()
            .filter_map(|group| {
                Some((
                    group.name.clone(),
                    self.page
                        .instances
                        .get(*group.indices.first()?)?
                        .name
                        .clone(),
                ))
            })
            .collect();
        self.page = page;
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, instance) in self.page.instances.iter().enumerate() {
            groups
                .entry(instance.group.as_deref().unwrap_or(DEFAULT_GROUP).into())
                .or_default()
                .push(index);
        }
        self.groups = Vec::new();
        if let Some(indices) = groups.remove(DEFAULT_GROUP) {
            self.groups.push(InstanceGroup {
                name: DEFAULT_GROUP.into(),
                indices,
            });
        }
        self.groups.extend(
            groups
                .into_iter()
                .map(|(name, indices)| InstanceGroup { name, indices }),
        );
        let names: std::collections::HashSet<&str> = self
            .groups
            .iter()
            .map(|group| group.name.as_str())
            .collect();
        self.collapsed_groups
            .retain(|name| names.contains(name.as_str()));
        self.group_scroll
            .retain(|name, _| names.contains(name.as_str()));
        self.group_folds
            .retain(|name, _| names.contains(name.as_str()));
        for group in &self.groups {
            let current = group
                .indices
                .first()
                .map(|&index| &self.page.instances[index].name);
            if previous_first.get(&group.name) != current
                && let Some(scroll) = self.group_scroll.get(&group.name)
            {
                let mut offset = scroll.offset();
                offset.x = px(0.);
                scroll.set_offset(offset);
            }
        }
        self.sort_groups();
        self.library_indices = (0..self.page.instances.len()).collect();
        if self.page.instances.first().map(|instance| &instance.name) != previous_recent.as_ref() {
            self.scroll = UniformListScrollHandle::new();
        }
        if previous_first.len() == self.groups.len()
            && self
                .groups
                .iter()
                .all(|g| previous_first.contains_key(&g.name))
        {
            self.cards_scroll.remeasure_items(0..self.groups.len());
        } else {
            self.cards_scroll.reset(self.groups.len());
        }
    }
    /// Card order inside each group: as listed (most recent first) or by name.
    pub(super) fn sort_groups(&mut self) {
        let by_name = self.library.sort == LibrarySort::Name;
        let instances = &self.page.instances;
        for group in &mut self.groups {
            group.indices.sort_by_cached_key(|&index| {
                (
                    if by_name {
                        instances[index].name.to_lowercase()
                    } else {
                        String::new()
                    },
                    index,
                )
            });
        }
    }
    fn move_to_group(&mut self, name: String, group: String, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.menu = None;
        self.job(
            move || {
                store.set_group(&name, &group).map_err(|e| e.to_string())?;
                Self::library_page(&store)
            },
            |this, (page, total, times), _| {
                this.total_play_time = total;
                this.instance_times = times;
                this.set_page(page);
            },
            cx,
        );
    }
    /// Moves the groups that are folding; the list measures them again.
    pub(super) fn follow_folds(&mut self, window: &Window, cx: &mut Context<Self>) {
        for (index, group) in self.groups.iter().enumerate() {
            let open = !self.collapsed_groups.contains(&group.name);
            let (fold, level) = self.group_folds.entry(group.name.clone()).or_default();
            let now = fold.follow(f32::from(u8::from(open)), window, cx);
            if *level != now {
                *level = now;
                self.cards_scroll.remeasure_items(index..index + 1);
            }
        }
    }
    pub(super) fn render_instances(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let width = cards_width(window, self.library.card_size);
        if self.library_indices.is_empty() {
            return div().flex_1().child(if self.busy {
                div().mt_4().child(crate::ui::progress::loading(
                    "instances-loading",
                    crate::i18n::text(cx, "Cargando instancias…"),
                    cx,
                ))
            } else {
                div()
                    .mt_4()
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, "No hay instancias todavía."))
            });
        }
        // One tab stop for every card: arrows move inside (see `launcher_keys`).
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.cards_zone(width, cx))
    }
    fn cards_zone(&self, width: gpui::Pixels, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        div()
            .id("instance-cards")
            .debug_selector(|| "instance-cards".into())
            .track_focus(&self.cards_focus)
            .tab_index(0)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.cards_key(event, window, cx)
            }))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(crate::ui::glide::over("cards-glide", &self.cards_scroll))
            .child(
                list(
                    self.cards_scroll.clone(),
                    cx.processor(move |this, group_index: usize, window, cx| {
                        let p = theme::palette(cx);

                        let group_name = this.groups[group_index].name.clone();
                        let collapsed = this.collapsed_groups.contains(&group_name);
                        // Its cards go on until it is shut.
                        let level = this.group_folds.get(&group_name);
                        let level = level.map_or(f32::from(u8::from(!collapsed)), |fold| fold.1);
                        let handle = this
                            .group_scroll
                            .entry(group_name.clone())
                            .or_insert_with(ScrollHandle::new)
                            .clone();
                        let group = &this.groups[group_index];
                        let (card_edge, step, icon_edge) = metrics(this.library.card_size);
                        let vertical = this.library.layout == LibraryLayout::Vertical;
                        // A drop or resize can shorten a row while its old offset is retained.
                        // Clamp before choosing visible cards, so the row cannot render empty.
                        let mut offset = handle.offset();
                        let max = (px(group.indices.len() as f32 * step) - width).max(px(0.));
                        offset.x = offset.x.clamp(-max, px(0.));
                        handle.set_offset(offset);
                        // Vertical rows draw every card of the group (they wrap, no sideways scroll).
                        let (start, end) = if vertical {
                            (0, group.indices.len())
                        } else {
                            let start = ((-offset.x / px(step)).floor() as usize)
                                .saturating_sub(1)
                                .min(group.indices.len());
                            let end = (start + (width / px(step)).ceil() as usize + 3)
                                .min(group.indices.len());
                            (start, end)
                        };
                        let mut cards: Vec<gpui::AnyElement> = Vec::new();
                        let visible = if level > 0. { end } else { start };
                        for (column, &index) in
                            group.indices.iter().enumerate().take(visible).skip(start)
                        {
                            let instance = &this.page.instances[index];
                            let name = instance.name.clone();
                            let menu_name = name.clone();
                            let hover_name = name.clone();
                            let held = this.holds_menu(&name, MenuOn::Card);
                            let drag = DraggedInstance {
                                name: name.clone(),
                                group: group_name.clone(),
                                loader: instance.loader.clone(),
                                icon: instance.icon.clone(),
                            };
                            let full = name.clone();
                            let waiting = crate::global::launch_gate::waiting(&instance.name, cx);
                            let label =
                                if crate::global::launch_gate::needs_update(&instance.name, cx) {
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Update and launch instance {name}",
                                        "Actualizar y lanzar instancia {name}",
                                        name = name
                                    )
                                } else {
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Launch instance {name}",
                                        "Lanzar instancia {name}",
                                        name = name
                                    )
                                };
                            cards.push(
                                crate::ui::tooltip::full_name(
                                    crate::ui::motion::chosen(
                                        control(
                                            gpui::ElementId::Name(
                                                format!("instance-card-{name}").into(),
                                            ),
                                            label,
                                            this.busy || this.creation.is_some() || waiting,
                                            move |this, _, cx| this.launch(name.clone(), cx),
                                            cx,
                                        ),
                                        held,
                                        rgb(p.hover),
                                        cx,
                                    )
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered {
                                            this.hovered_instance = Some(hover_name.clone());
                                        } else if this.hovered_instance.as_deref()
                                            == Some(hover_name.as_str())
                                        {
                                            this.hovered_instance = None;
                                        } else {
                                            return;
                                        }
                                        cx.notify();
                                    }))
                                    .when(!this.busy && this.creation.is_none(), |card| {
                                        card.on_drag(drag, |drag, _, _, cx| {
                                            cx.new(|_| drag.clone())
                                        })
                                    })
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                let menu = crate::ui::list_menu::ListMenu::on_cards(
                                                    event.position,
                                                    &this.cards_scroll,
                                                );
                                                this.open_menu(
                                                    menu_name.clone(),
                                                    MenuOn::Card,
                                                    menu,
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            },
                                        ),
                                    )
                                    .when(!vertical, |card| {
                                        card.absolute().left(px(column as f32 * step)).top_0()
                                    })
                                    .size(px(card_edge))
                                    .p_2()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .bg(rgb(if held { p.hover } else { p.panel }))
                                    .when(
                                        this.global.read(cx).needs_update(&instance.name, cx),
                                        |card| {
                                            card.aria_description(crate::i18n::localized_format!(
                                                cx,
                                                "Update available",
                                                "Actualización disponible"
                                            ))
                                            .child(crate::global::update_dot(cx))
                                        },
                                    )
                                    .when(waiting, |card| {
                                        card.aria_description(crate::i18n::localized_format!(
                                            cx,
                                            "Looking for updates",
                                            "Buscando actualizaciones"
                                        ))
                                    })
                                    .child(library_icon(instance, icon_edge, cx))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .map(crate::ui::typography::title(
                                                crate::ui::typography::DISPLAY_CARD,
                                                14.,
                                                cx,
                                            ))
                                            .text_ellipsis()
                                            .child(instance.name.clone()),
                                    )
                                    // The play state always shows; version and loader only if wanted.
                                    .when(
                                        this.library.details
                                            || this.play_state(&instance.name) != PlayState::Idle,
                                        |card| {
                                            card.child({
                                                let state = this.play_state(&instance.name);
                                                let label =
                                                    super::instance_actions::play_label(state, cx);
                                                div()
                                                    .w_full()
                                                    .text_center()
                                                    .text_size(crate::ui::typography::xs())
                                                    .text_color(rgb(
                                                        if state == PlayState::Running {
                                                            p.action
                                                        } else {
                                                            p.muted
                                                        },
                                                    ))
                                                    .text_ellipsis()
                                                    .child(label.unwrap_or_else(|| {
                                                        format!(
                                                            "{} {}",
                                                            instance.version,
                                                            instance
                                                                .loader
                                                                .as_deref()
                                                                .unwrap_or("Vanilla")
                                                        )
                                                    }))
                                            })
                                        },
                                    )
                                    .when_some(
                                        match this.play_state(&instance.name) {
                                            state @ PlayState::Preparing(_) => Some(state),
                                            _ => None,
                                        },
                                        |card, state| {
                                            card.child(
                                                div()
                                                    .absolute()
                                                    .left_3()
                                                    .right_3()
                                                    .bottom_2()
                                                    .child(
                                                        crate::ui::progress::bar(
                                                            format!(
                                                                "instance-card-progress-{}",
                                                                instance.name
                                                            ),
                                                            super::instance_actions::play_fraction(
                                                                state,
                                                            ),
                                                            cx,
                                                        )
                                                        .h(px(4.)),
                                                    ),
                                            )
                                        },
                                    )
                                    .when(
                                        this.play_state(&instance.name) == PlayState::Running,
                                        |card| card.border_1().border_color(rgb(p.action)),
                                    )
                                    .tab_stop(false)
                                    .when(this.card_ring(&instance.name, window), |card| {
                                        card.border_1().border_color(rgb(p.focus))
                                    }),
                                    &full,
                                    15,
                                )
                                .into_any_element(),
                            );
                        }
                        let gap = step - card_edge;
                        let columns = vertical_columns(width, this.library.card_size);
                        let rows = group.indices.len().div_ceil(columns).max(1);
                        let body_height = if vertical {
                            rows as f32 * card_edge + (rows - 1) as f32 * gap
                        } else {
                            card_edge + 8.
                        };
                        let body: gpui::AnyElement = if vertical {
                            // Explicit rows keep each group's height exact for the list.
                            let mut grid = div().w_full().flex().flex_col().gap(px(gap));
                            let mut cards = cards.into_iter();
                            loop {
                                let row: Vec<_> = cards.by_ref().take(columns).collect();
                                if row.is_empty() {
                                    break;
                                }
                                grid = grid.child(div().flex().gap(px(gap)).children(row));
                            }
                            grid.into_any_element()
                        } else {
                            div()
                                .relative()
                                .h(px(card_edge))
                                .w(px(group.indices.len() as f32 * step).max(width))
                                .children(cards)
                                .into_any_element()
                        };
                        let mut header = div()
                            .flex()
                            .h(px(28.))
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .debug_selector(move || format!("group-name-{group_index}"))
                                    .max_w(px(240.))
                                    .text_size(crate::ui::typography::sm())
                                    .text_ellipsis()
                                    .child(group_label(&group_name, cx)),
                            )
                            .child(div().flex_1().h(px(1.)).bg(rgb(p.border)));
                        if !vertical && !collapsed && px(group.indices.len() as f32 * step) > width
                        {
                            for (direction, asset, label) in [
                                (1., "icons/arrowsmallleft.svg", "Instancias anteriores"),
                                (-1., "icons/arrowsmallright.svg", "Instancias siguientes"),
                            ] {
                                let handle = handle.clone();
                                let max =
                                    (px(group.indices.len() as f32 * step) - width).max(px(0.));
                                let disabled = if direction > 0. {
                                    handle.offset().x >= px(0.)
                                } else {
                                    -handle.offset().x >= max
                                };
                                header = header.child(
                                    control(
                                        gpui::ElementId::Name(
                                            format!("group-pan-{group_index}-{direction}").into(),
                                        ),
                                        format!("{label}: {group_name}"),
                                        disabled || this.creation.is_some(),
                                        move |_: &mut Self, _, cx| {
                                            let mut offset = handle.offset();
                                            offset.x = (offset.x + width * (direction * 0.8))
                                                .clamp(-handle.max_offset().x, px(0.));
                                            handle.set_offset(offset);
                                            cx.notify();
                                        },
                                        cx,
                                    )
                                    .tab_stop(false)
                                    .size(px(24.))
                                    .p_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(
                                        asset,
                                        14.,
                                        if disabled { p.disabled } else { p.text },
                                        cx,
                                    )),
                                );
                            }
                        }
                        let toggle_name = group_name.clone();
                        header = header.child(
                            control(
                                ("collapse-group", group_index),
                                if collapsed {
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Expand group {group_name}",
                                        "Mostrar grupo {group_name}",
                                        group_name = group_name
                                    )
                                } else {
                                    crate::i18n::localized_format!(
                                        cx,
                                        "Collapse group {group_name}",
                                        "Ocultar grupo {group_name}",
                                        group_name = group_name
                                    )
                                },
                                this.creation.is_some(),
                                move |this, _, cx| {
                                    this.hovered_instance = None;
                                    if !this.collapsed_groups.remove(&toggle_name) {
                                        this.collapsed_groups.insert(toggle_name.clone());
                                    }
                                    this.cards_scroll.splice(group_index..group_index + 1, 1);
                                    cx.notify();
                                },
                                cx,
                            )
                            .tab_stop(false)
                            .size(px(24.))
                            .p_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_0()
                            .child(icon(
                                if collapsed {
                                    "icons/chevrondown.svg"
                                } else {
                                    "icons/chevronup.svg"
                                },
                                14.,
                                p.muted,
                                cx,
                            )),
                        );
                        let drop_name = group_name.clone();
                        let busy = this.busy;
                        div()
                            .id(("group-drop", group_index))
                            .can_drop(move |value, _, _| !busy && value.is::<DraggedInstance>())
                            .drag_over::<DraggedInstance>(move |style, _, _, _| {
                                style.bg(rgb(p.action_bg))
                            })
                            .on_drop(cx.listener(move |this, drag: &DraggedInstance, _, cx| {
                                if drag.group != drop_name {
                                    this.move_to_group(drag.name.clone(), drop_name.clone(), cx);
                                }
                            }))
                            .h(px(44. + (body_height + 4.) * level))
                            .when(level < 1., |group| group.overflow_hidden())
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .pb_4()
                            .child(header.when(level < 1., |header| header.flex_shrink_0()))
                            .when(level > 0., |row| {
                                row.child(
                                    div()
                                        .id(("group-row", group_index))
                                        .when(level < 1., |row| row.flex_shrink_0().opacity(level))
                                        .debug_selector(move || format!("group-row-{group_index}"))
                                        .role(Role::Group)
                                        .aria_label(crate::i18n::localized_format!(
                                            cx,
                                            "Instances in {group_name}",
                                            "Instancias de {group_name}",
                                            group_name = group_name
                                        ))
                                        .w_full()
                                        .h(px(body_height))
                                        .min_w_0()
                                        .when(!vertical, |row| {
                                            row.overflow_x_scroll()
                                                .track_scroll(&handle)
                                                .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                                        })
                                        .child(body)
                                        .when(!vertical, |row| {
                                            row.child(crate::ui::glide::over("row-glide", &handle))
                                        }),
                                )
                            })
                            .into_any_element()
                    }),
                )
                .flex_1()
                .min_h_0(),
            )
    }
}

#[derive(Clone)]
struct DraggedInstance {
    name: String,
    group: String,
    loader: Option<String>,
    icon: Option<String>,
}
impl Render for DraggedInstance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        div()
            .w(px(CARD))
            .p_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .border_1()
            .border_color(rgb(p.action))
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .child(instance_icon(
                self.icon.as_deref(),
                self.loader.as_deref(),
                32.,
                cx,
            ))
            .child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_ellipsis()
                    .child(self.name.clone()),
            )
    }
}

/// A group as the user reads it: the default one has a fixed stored name.
pub(super) fn group_label(name: &str, cx: &gpui::App) -> String {
    if name == DEFAULT_GROUP {
        crate::i18n::localized_format!(cx, "ungrouped", "Sin grupo")
    } else {
        name.to_owned()
    }
}
