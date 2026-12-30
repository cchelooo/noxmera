//! Draws the Skins page: the 3D preview and the grids of skins and capes.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Div, ScrollStrategy, canvas, relative, uniform_list};
fn text(cx: &gpui::App, label: &str) -> gpui::SharedString {
    crate::i18n::text(cx, label)
}
/// Narrowest cape and skin cards. The cards of a row stretch to share the pane,
/// so the grids line up with the full-width button rows above them.
const CAPE_MIN_WIDTH: f32 = 88.;
const SKIN_MIN_WIDTH: f32 = 112.;
/// The main window leaves this page no right padding instead of 24 (`Launcher`), so
/// the scroll bar has the same 2 px on both sides; the header and status keep 24 px.
pub(crate) const RIGHT_BLEED: f32 = 24.;
/// Width of each card when `columns` cards share `pane_width` with 8 px gaps.
fn card_width(pane_width: f32, columns: usize, fallback: f32) -> f32 {
    if pane_width <= 0. {
        return fallback;
    }
    let columns = columns.max(1);
    ((pane_width - (columns - 1) as f32 * 8.) / columns as f32).max(1.)
}
/// One equal column of a card row. The card goes inside at full width: a card with
/// more padding (No cape) would otherwise take a wider share of the row.
fn card_cell() -> Div {
    div().flex_1().min_w_0()
}
/// Empty cells that keep the last, shorter row on the same columns.
fn row_fillers(shown: usize, columns: usize) -> impl Iterator<Item = Div> {
    (shown..columns).map(|_| card_cell())
}
// All widths are measured inside the main page, after its outer padding.
#[derive(Clone, Copy)]
struct Layout {
    stacked: bool,
    preview_width: f32,
    pane_width: f32,
    cape_columns: usize,
    skin_columns: usize,
    tool_columns: usize,
}
impl Layout {
    fn new(width: f32) -> Self {
        let stacked = width < 700.;
        let preview_width = if stacked {
            (width * 0.35).clamp(112., 180.)
        } else {
            (width * 0.25).clamp(190., 240.)
        };
        let pane_width = (if stacked {
            width
        } else {
            width - preview_width - 24.
        } - 8.)
            .max(1.);
        Self {
            stacked,
            preview_width,
            pane_width,
            cape_columns: ((pane_width + 8.) / (crate::ui::typography::grow(CAPE_MIN_WIDTH) + 8.))
                .floor()
                .max(1.) as usize,
            skin_columns: ((pane_width + 8.) / (crate::ui::typography::grow(SKIN_MIN_WIDTH) + 8.))
                .floor()
                .max(1.) as usize,
            tool_columns: if pane_width >= 540. {
                3
            } else if pane_width >= 340. {
                2
            } else {
                1
            },
        }
    }
}
fn reflow_scroll(
    handle: &UniformListScrollHandle,
    old_columns: usize,
    columns: usize,
    row_height: f32,
    items: usize,
    anchor: &mut Option<usize>,
) {
    if columns == old_columns || items == 0 {
        return;
    }
    let state = handle.0.borrow();
    let top_row = state
        .deferred_scroll_to_item
        .as_ref()
        .map(|d| d.item_index)
        .unwrap_or_else(|| {
            (-state.base_handle.offset().y.to_f64() as f32 / row_height)
                .floor()
                .max(0.) as usize
        });
    let first = *anchor.get_or_insert((top_row * old_columns).min(items - 1));
    drop(state);
    handle.scroll_to_item_strict(first / columns, ScrollStrategy::Top);
}
// Wheel movement is applied here, with GPUI's automatic list scrolling disabled.
// Decide ownership before changing the offset; empty cells never need a rollback.
#[derive(Clone, Copy)]
struct CardGrid {
    columns: usize,
    items: usize,
    width: f32,
    height: f32,
    include_gaps: bool,
}
impl CardGrid {
    fn contains_card(self, x: f32, y: f32) -> bool {
        if x < 0. || y < 0. {
            return false;
        }
        let column = (x / (self.width + 8.)).floor() as usize;
        let row = (y / (self.height + 8.)).floor() as usize;
        let occupied = |row: usize, column: usize| {
            column < self.columns && row * self.columns + column < self.items
        };
        let horizontal_gap = x % (self.width + 8.) >= self.width;
        let vertical_gap = y % (self.height + 8.) >= self.height;
        occupied(row, column)
            && ((!horizontal_gap && !vertical_gap)
                || (self.include_gaps
                    && (!horizontal_gap || occupied(row, column + 1))
                    && (!vertical_gap || occupied(row + 1, column))
                    && (!(horizontal_gap && vertical_gap) || occupied(row + 1, column + 1))))
    }
}
#[derive(PartialEq, Eq)]
enum GridScroll {
    Outside,
    Edge,
    Moved,
}
fn card_scroll(
    handle: &UniformListScrollHandle,
    event: &gpui::ScrollEvent,
    window: &Window,
    grid: CardGrid,
) -> GridScroll {
    let state = handle.0.borrow();
    let base = &state.base_handle;
    let offset = base.offset();
    let delta = event.delta.pixel_delta(window.line_height());
    let delta_y = if delta.y == px(0.) { delta.x } else { delta.y };
    let origin = base.bounds().origin;
    let over_card = grid.contains_card(
        (event.position.x - origin.x - offset.x).to_f64() as f32,
        (event.position.y - origin.y - offset.y).to_f64() as f32,
    );
    if !over_card {
        return GridScroll::Outside;
    }
    let next = (offset.y + delta_y).clamp(-base.max_offset().y, px(0.));
    if next == offset.y {
        return GridScroll::Edge;
    }
    base.set_offset(gpui::point(offset.x, next));
    GridScroll::Moved
}
impl Skins {
    fn render_slider(&self, axis: usize, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let (value, amount, label) = match axis {
            0 => (
                format!(
                    "{}: {:.0}°",
                    crate::i18n::tr(cx, "Yaw", "Giro"),
                    self.pose.yaw
                ),
                (self.pose.yaw + 180.) / 360.,
                crate::i18n::tr_shared(cx, "Yaw", "Giro"),
            ),
            1 => (
                format!(
                    "{}: {:.0}°",
                    crate::i18n::tr(cx, "Pitch", "Inclinación"),
                    self.pose.pitch
                ),
                (self.pose.pitch + 60.) / 120.,
                crate::i18n::tr_shared(cx, "Pitch", "Inclinación"),
            ),
            _ => (
                text(cx, "Animation").to_string(),
                self.pose.walk.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU,
                text(cx, "Animation"),
            ),
        };
        let entity = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(value)
                    .child(
                        button(
                            ("skin-play", axis),
                            if self.playing == Some(axis) {
                                "Ⅱ"
                            } else {
                                "▷"
                            },
                            false,
                            move |this, _, cx| this.toggle_play(axis, cx),
                            cx,
                        )
                        .w(px(36.))
                        .h(px(36.))
                        .p_0()
                        .flex()
                        .items_center()
                        .justify_center(),
                    ),
            )
            .child(
                div()
                    .id(("skin-slider", axis))
                    .debug_selector(move || format!("skin-track-{axis}"))
                    .relative()
                    .role(Role::Slider)
                    .aria_label(label)
                    .h(px(20.))
                    .w_full()
                    .cursor_pointer()
                    .tab_index(0)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            this.slider(axis, event.position.x, cx)
                        }),
                    )
                    .on_mouse_move(
                        cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.slider(axis, event.position.x, cx);
                            }
                        }),
                    )
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        let direction = match event.keystroke.key.as_str() {
                            "left" => -1.,
                            "right" => 1.,
                            _ => return,
                        };
                        match axis {
                            0 => {
                                this.pose.yaw = (this.pose.yaw + direction * 5.).clamp(-180., 180.)
                            }
                            1 => {
                                this.pose.pitch =
                                    (this.pose.pitch + direction * 5.).clamp(-60., 60.)
                            }
                            _ => this.pose.walk += direction * 0.15,
                        }
                        this.queue_render(cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(8.))
                            .w_full()
                            .h(px(4.))
                            .bg(rgb(p.border)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .left(relative(amount.clamp(0., 1.)))
                            .ml(px(-14. * amount.clamp(0., 1.)))
                            .debug_selector(move || format!("skin-thumb-{axis}"))
                            .size(px(14.))
                            .bg(rgb(p.text)),
                    )
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ =
                                    entity.update(cx, |this, _| this.slider_bounds[axis] = bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .size_full(),
                    ),
            )
    }
    fn render_preview(
        &self,
        layout: Layout,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let changed = self.changed();
        let apply_disabled = self.busy
            || self.refreshing
            || !changed
            || self.appearance.is_none()
            || self.selection_task.is_some();
        let actions = div()
            .flex()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .gap_2()
            .when(width < 340. && layout.stacked, |el| el.flex_col())
            .child(
                button(
                    "skin-reset",
                    text(cx, "Reset"),
                    self.busy || !changed,
                    |this, _, cx| this.reset(cx),
                    cx,
                )
                .text_size(crate::ui::typography::sm())
                .min_w_0(),
            )
            .child(
                button(
                    "skin-apply",
                    text(cx, "Apply changes"),
                    apply_disabled,
                    |this, _, cx| this.apply(cx),
                    cx,
                )
                .flex_1()
                .min_w_0()
                .text_size(crate::ui::typography::sm())
                .truncate()
                .text_color(rgb(if apply_disabled { p.disabled } else { p.action }))
                .bg(rgb(if apply_disabled {
                    p.elevated
                } else {
                    p.action_bg
                })),
            );
        let model_buttons = div()
            .flex()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .gap_2()
            .children(
                [(Model::Classic, "Classic"), (Model::Slim, "Slim")]
                    .into_iter()
                    .map(|(model, label)| {
                        crate::ui::button::choice(
                            label,
                            text(cx, label),
                            self.busy,
                            self.model == model,
                            move |this, _, cx| {
                                this.model = model;
                                this.queue_render(cx);
                                cx.notify();
                            },
                            cx,
                        )
                        .flex_1()
                        .min_w_0()
                        .h(px(36.))
                        .px_1()
                        .py_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::ui::typography::sm())
                        .text_center()
                        .debug_selector(move || format!("skin-model-{label}"))
                    }),
            )
            .child(
                crate::ui::button::choice(
                    "preview-elytra",
                    crate::i18n::tr(cx, "Elytra", "Élitros"),
                    self.busy,
                    self.pose.elytra,
                    |this, _, cx| {
                        this.pose.elytra = !this.pose.elytra;
                        this.queue_render(cx);
                        cx.notify();
                    },
                    cx,
                )
                .aria_description(text(cx, "Preview cape as elytra"))
                .debug_selector(|| "skin-model-Elytra".to_owned())
                .flex_1()
                .min_w_0()
                .h(px(36.))
                .px_1()
                .py_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::ui::typography::sm())
                .text_center(),
            );
        let preview = div()
            .id("skin-preview")
            .role(Role::Image)
            .aria_label(text(cx, "3D skin preview; drag to rotate"))
            .w(px(layout.preview_width))
            .h(px(if layout.stacked { 240. } else { 300. }))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.background))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    this.drag = Some(event.position);
                    cx.notify();
                }),
            )
            .children(
                self.preview
                    .clone()
                    .map(|image| img(image).size_full().object_fit(gpui::ObjectFit::Contain)),
            );
        let sliders = (0..3)
            .map(|axis| self.render_slider(axis, cx))
            .collect::<Vec<_>>();
        let pane = crate::ui::zone::zone(
            div()
                .id("skin-preview-column")
                .min_w_0()
                .flex_shrink_0()
                .flex()
                .gap_3(),
            &self.zones[0],
        );
        if layout.stacked {
            pane.w_full()
                .items_center()
                .when(width < 380., |el| el.flex_col())
                .child(preview)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .flex_1()
                        .min_w_0()
                        .w_full()
                        .child(actions)
                        .child(model_buttons)
                        .children(sliders),
                )
        } else {
            // Short windows still scroll this column, without a visible bar: it looks
            // out of place next to the preview.
            pane.w(px(layout.preview_width))
                .h_full()
                .overflow_y_scroll()
                .flex_col()
                .child(actions)
                .child(preview)
                .child(model_buttons)
                .children(sliders)
        }
    }
    fn render_cape_card(&self, index: usize, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let p = theme::palette(cx);
        if index == 0 {
            return control(
                "no-cape",
                text(cx, "No cape"),
                self.busy,
                |this, _, cx| this.select_cape(None, cx),
                cx,
            )
            .debug_selector(|| "cape-card-0".into())
            .w_full()
            .h(px(128.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .map(|card| crate::ui::motion::card(card, "none", self.cape.is_none(), p.elevated, cx))
            .child("∅")
            .child(text(cx, "No cape"));
        }
        let row = &self.capes[index - 1];
        let id = row.entry.id.clone();
        let selected = self.cape.as_ref() == Some(&id);
        let active = self.active_cape.as_ref() == Some(&id);
        control(
            ("cape", index),
            row.entry.alias.clone(),
            self.busy,
            move |this, _, cx| this.select_cape(Some(id.clone()), cx),
            cx,
        )
        .debug_selector(move || format!("cape-card-{index}"))
        .w_full()
        .h(px(128.))
        .p_2()
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .map(|card| crate::ui::motion::card(card, &row.entry.id, selected, p.elevated, cx))
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(crate::ui::typography::xs())
                .text_center()
                .child(row.entry.alias.clone()),
        )
        .child(
            div()
                .h(px(64.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .children(
                    row.thumbnail
                        .clone()
                        .map(|image| img(image).w(px(40.)).h(px(64.))),
                ),
        )
        .child(
            div()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(if active {
                    text(cx, "Active")
                } else {
                    "".into()
                }),
        )
    }
    fn render_capes(&self, columns: usize, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let rows = (self.capes.len() + 1).div_ceil(columns);
        crate::ui::zone::grid(div(), &self.zones[1], columns)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_2()
            .flex_shrink_0()
            .child(
                control(
                    "toggle-capes",
                    text(cx, "Capes"),
                    false,
                    |this, _, cx| {
                        this.capes_open = !this.capes_open;
                        cx.notify();
                    },
                    cx,
                )
                .border_0()
                // Folding is for the mouse: Tab and arrows go to the capes.
                .tab_stop(false)
                .bg(rgb(p.background))
                .px_0()
                .flex()
                .items_center()
                .gap_2()
                .child(text(cx, "Capes"))
                .child(crate::assets::icon(
                    if self.capes_open {
                        "icons/chevronup.svg"
                    } else {
                        "icons/chevrondown.svg"
                    },
                    16.,
                    p.muted,
                    cx,
                )),
            )
            .when(self.capes_fold.1 > 0., |el| {
                el.child(crate::ui::fold::fold(
                    "capes-fold",
                    self.capes_fold.1,
                    8.,
                    uniform_list(
                        "owned-capes",
                        rows,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .map(|row| {
                                    let cells = row * columns
                                        ..((row + 1) * columns).min(this.capes.len() + 1);
                                    let shown = cells.len();
                                    div()
                                        .h(px(136.))
                                        .pb_2()
                                        .flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_2()
                                        .children(cells.map(|index| {
                                            card_cell().child(this.render_cape_card(index, cx))
                                        }))
                                        .children(row_fillers(shown, columns))
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .with_tracked_scrollbars(&self.cape_scroll)
                    .overflow_hidden()
                    .on_scroll(cx.listener(|this, event, window, cx| {
                        let movement = card_scroll(
                            &this.cape_scroll,
                            event,
                            window,
                            CardGrid {
                                columns: this.cape_columns,
                                items: this.capes.len() + 1,
                                width: card_width(
                                    this.pane_width,
                                    this.cape_columns,
                                    crate::ui::typography::grow(CAPE_MIN_WIDTH),
                                ),
                                height: 128.,
                                include_gaps: true,
                            },
                        );
                        if movement == GridScroll::Moved {
                            this.cape_anchor = None;
                            cx.notify();
                        }
                        if movement != GridScroll::Outside {
                            cx.stop_propagation();
                        }
                    }))
                    .w_full()
                    .min_w_0()
                    .h(px(rows.min(2) as f32 * 136.))
                    .flex_shrink_0(),
                    cx,
                ))
            })
    }
    fn render_gallery(
        &mut self,
        columns: usize,
        tool_columns: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = theme::palette(cx);
        let count = self.rows.len().div_ceil(columns);
        crate::ui::zone::grid(div(), &self.zones[2], tool_columns)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .when(!crate::platform::OWN_TITLEBAR, |el| {
                el.child(div().text_size(crate::ui::typography::lg()).flex_shrink_0().child(text(cx, "Skins")))
            })
            .child({
                // Six buttons: two full rows of three, three of two or one per row.
                let buttons = vec![
                    button(
                        "skin-sort",
                        text(
                            cx,
                            if self.newest {
                                "Newest first"
                            } else {
                                "Oldest first"
                            },
                        ),
                        self.busy,
                        |this, _, cx| {
                            this.newest = !this.newest;
                            this.rows.reverse();
                            this.thumbnail_range = 0..0;
                            this.scroll = UniformListScrollHandle::new();
                            this.skin_anchor = None;
                            cx.notify();
                        },
                        cx,
                    )
                    .debug_selector(|| "skin-sort".into()),
                    button(
                        "skin-file",
                        text(cx, "Add from file"),
                        self.busy,
                        |this, _, cx| this.add_file(cx),
                        cx,
                    ),
                    button(
                        "skin-player",
                        text(cx, "Copy from player"),
                        self.busy,
                        |this, window, cx| this.open_import(window, cx),
                        cx,
                    )
                    .debug_selector(|| "skin-player".into()),
                    button(
                        "skin-folder",
                        text(cx, "Open folder"),
                        false,
                        |this, _, cx| this.open_folder(cx),
                        cx,
                    ),
                    button(
                        "skin-texture-mode",
                        text(
                            cx,
                            if self.texture_mode {
                                "Switch to model"
                            } else {
                                "Switch to texture"
                            },
                        ),
                        false,
                        |this, _, cx| this.toggle_texture(cx),
                        cx,
                    ),
                    button(
                        "skin-refresh",
                        text(cx, "Refrescar"),
                        self.busy,
                        |this, _, cx| this.reload(cx),
                        cx,
                    ),
                ];
                let mut toolbar = div().flex().flex_col().w_full().min_w_0().gap_2();
                let mut row = div().flex().w_full().min_w_0().gap_2();
                let count = buttons.len();
                for (index, button) in buttons.into_iter().enumerate() {
                    row = row.child(button.flex_1().min_w_0().text_size(crate::ui::typography::sm()).truncate().text_center().justify_center());
                    if (index + 1) % tool_columns == 0 || index + 1 == count {
                        let shown = index % tool_columns + 1;
                        toolbar = toolbar.child(row.children(row_fillers(shown, tool_columns)));
                        row = div().flex().w_full().min_w_0().gap_2();
                    }
                }
                toolbar
            })
            .when(self.rows.is_empty(), |el| {
                el.child(
                    div()
                        .p_3()
                        .text_color(rgb(p.muted))
                        .child(text(cx, "Add a skin to start your library.")),
                )
            })
            .child(
                uniform_list(
                    "skin-library",
                    count,
                    cx.processor(move |this, range: Range<usize>, window, cx| {
                        this.visible =
                            range.start * columns..(range.end * columns).min(this.rows.len());
                        cx.defer_in(window, |this, _, cx| {
                            this.thumbnails(this.visible.clone(), cx)
                        });
                        range
                            .map(|row| {
                                let mut line =
                                    div().h(px(156.)).pb_2().flex().w_full().min_w_0().gap_2();
                                let cells =
                                    row * columns..((row + 1) * columns).min(this.rows.len());
                                let shown = cells.len();
                                for index in cells {
                                    let skin = &this.rows[index];
                                    let id = skin.entry.id.clone();
                                    let menu_id = id.clone();
                                    let selected = this.selected.as_ref() == Some(&id);
                                    let active = this.active.as_ref() == Some(&id);
                                    // Its menu keeps it lit wherever the pointer goes.
                                    let held = this.menu.as_ref().is_some_and(|menu| menu.id == id);
                                    line = line.child(card_cell().h_full().child(
                                        control(
                                            ("library-skin", index),
                                            format!(
                                                "{}{}",
                                                skin.entry.name,
                                                if active { " (active)" } else { "" }
                                            ),
                                            this.busy,
                                            move |this, _, cx| this.select_skin(id.clone(), cx),
                                            cx,
                                        )
                                        .tab_stop(false)
                                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                            this.open_skin_menu(menu_id.clone(), event.position, window, cx);
                                            cx.stop_propagation();
                                        }))
                                        .w_full()
                                        .h_full()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_between()
                                        .p_2()
                                        .map(|card| {
                                            let rest = if held { p.hover } else { p.elevated };
                                            crate::ui::motion::card(card, &skin.entry.id, selected, rest, cx)
                                        })
                                        .when(
                                            crate::ui::keyboard_focused(&this.cards_focus, window)
                                                && (selected || (this.selected.is_none() && index == 0)),
                                            |card| card.border_2().border_color(rgb(p.focus)),
                                        )
                                        .child(div().h(px(104.)).flex_shrink_0().children(
                                            skin.thumbnail.clone().map(|image| {
                                                img(image)
                                                    .w(px(80.))
                                                    .h(px(104.))
                                                    .object_fit(gpui::ObjectFit::Contain)
                                            }),
                                        ))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_size(crate::ui::typography::xs())
                                                .text_center()
                                                .truncate()
                                                .child(skin.entry.name.clone()),
                                        )
                                        .when(
                                            active,
                                            |el| {
                                                el.child(
                                                    div()
                                                        .text_size(crate::ui::typography::text(crate::ui::typography::BADGE_SIZE))
                                                        .line_height(px(12.))
                                                        .text_color(rgb(p.action))
                                                        .child(text(cx, "Active")),
                                                )
                                            },
                                        ),
                                    ));
                                }
                                line.children(row_fillers(shown, columns))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .with_tracked_scrollbars(&self.scroll)
                .track_focus(&self.cards_focus)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    this.cards_key(event, window, cx)
                }))
                .overflow_hidden()
                .on_scroll(cx.listener(|this, event, window, cx| {
                    if card_scroll(&this.scroll, event, window, CardGrid {
                        columns: this.skin_columns,
                        items: this.rows.len(),
                        width: card_width(this.pane_width, this.skin_columns, crate::ui::typography::grow(SKIN_MIN_WIDTH)),
                        height: 148.,
                        include_gaps: false,
                    }) == GridScroll::Moved {
                        this.skin_anchor = None;
                        cx.notify();
                        cx.stop_propagation();
                    }
                }))
                .w_full()
                .min_w_0()
                .h(px(count.min(3) as f32 * 156.))
                .flex_shrink_0(),
            )
    }
    fn render_import(&self, cx: &mut Context<Self>) -> Option<gpui::Deferred> {
        let dialog = self.dialog.as_ref()?;
        let p = theme::palette(cx);
        Some(crate::ui::closing::deferred(
            div()
                .id("skin-import-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .child(crate::ui::panels::modal_dim(cx))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::ui::motion::dialog(
                    div()
                        .id("skin-import-dialog")
                        .track_focus(&self.dialog_focus)
                        .w(px(420.))
                        .max_w_full()
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.border))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                            if event.keystroke.key == "escape" && !this.busy {
                                this.dialog = None;
                                this.restore_focus = true;
                                cx.notify();
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            div()
                                .text_size(crate::ui::typography::lg())
                                .child(text(cx, "Copy from player")),
                        )
                        .child(dialog.input.clone())
                        .children(self.message.as_ref().map(|m| {
                            crate::ui::motion::notice(
                                m,
                                div()
                                    .text_size(crate::ui::typography::sm())
                                    .text_color(rgb(p.warning))
                                    .child(text(cx, m)),
                                cx,
                            )
                        }))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    button(
                                        "skin-import-cancel",
                                        text(cx, "Cancelar"),
                                        self.busy,
                                        |this, _, cx| {
                                            this.dialog = None;
                                            this.restore_focus = true;
                                            cx.notify();
                                        },
                                        cx,
                                    )
                                    .debug_selector(|| "skin-import-cancel".into()),
                                )
                                .child(button(
                                    "skin-import-submit",
                                    text(cx, if self.busy { "Loading…" } else { "Add skin" }),
                                    self.busy,
                                    |this, _, cx| this.import_remote(cx),
                                    cx,
                                )),
                        ),
                    cx,
                )),
        ))
    }
}
impl Render for Skins {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pace_frames(window, cx);
        let open = f32::from(u8::from(self.capes_open));
        self.capes_fold.1 = self.capes_fold.0.follow(open, window, cx);
        crate::ui::list_menu::ListMenu::close_if_gone(&mut self.menu, |menu| &menu.position);
        if self.restore_focus {
            self.focus.focus(window, cx);
            self.restore_focus = false;
        }
        let p = theme::palette(cx);
        let width = if self.view_width > 0. {
            self.view_width
        } else {
            (window.bounds().size.width.to_f64() as f32 - 268.).max(1.)
        };
        let layout = Layout::new(width);
        reflow_scroll(
            &self.cape_scroll,
            self.cape_columns,
            layout.cape_columns,
            136.,
            self.capes.len() + 1,
            &mut self.cape_anchor,
        );
        reflow_scroll(
            &self.scroll,
            self.skin_columns,
            layout.skin_columns,
            156.,
            self.rows.len(),
            &mut self.skin_anchor,
        );
        self.cape_columns = layout.cape_columns;
        self.skin_columns = layout.skin_columns;
        self.pane_width = layout.pane_width;
        let pane = cx.entity().downgrade();
        let drag = cx.entity().downgrade();
        let gallery = self.render_gallery(layout.skin_columns, layout.tool_columns, cx);
        div()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let width = bounds.size.width.to_f64() as f32;
                        let _ = pane.update(cx, |this, cx| {
                            if (this.view_width - width).abs() > 1. {
                                this.view_width = width;
                                cx.defer_in(window, |_, _, cx| cx.notify());
                            }
                        });
                    },
                    move |_, _, window, _| {
                        let moving = drag.clone();
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            let _ = moving.update(cx, |this, cx| {
                                if event.pressed_button != Some(MouseButton::Left) {
                                    this.drag = None;
                                    return;
                                }
                                if let Some(previous) = this.drag {
                                    this.pose.yaw = super::wrap_yaw(
                                        this.pose.yaw
                                            + (event.position.x - previous.x).to_f64() as f32 * 0.6,
                                    );
                                    this.pose.pitch = (this.pose.pitch
                                        + (event.position.y - previous.y).to_f64() as f32 * 0.4)
                                        .clamp(-60., 60.);
                                    this.drag = Some(event.position);
                                    this.queue_render(cx);
                                    cx.stop_propagation();
                                }
                            });
                        });
                        let releasing = drag.clone();
                        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let _ = releasing.update(cx, |this, cx| {
                                    if this.drag.take().is_some() {
                                        cx.stop_propagation();
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .relative()
            .min_w_0()
            .min_h_0()
            // A skin PNG dropped from Explorer is added like "Add".
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().iter().find(|path| {
                    path.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                }) {
                    this.import_skin_file(path.clone(), cx);
                    cx.stop_propagation();
                }
            }))
            .track_focus(&self.focus)
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .pr(px(RIGHT_BLEED))
                    .when(!crate::platform::OWN_TITLEBAR, |header| {
                        header.child(
                            div()
                                .text_size(crate::ui::typography::lg())
                                .flex_shrink_0()
                                .child(text(cx, "Skins")),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(p.muted))
                            .child(if self.busy || self.refreshing {
                                text(cx, "Loading…")
                            } else {
                                self.appearance
                                    .as_ref()
                                    .map(|a| a.name.clone().into())
                                    .unwrap_or_else(|| text(cx, "Local library"))
                            }),
                    ),
            )
            .child(
                div()
                    .id("skin-body")
                    .flex()
                    .gap_6()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .when(layout.stacked, |el| el.flex_col().overflow_y_scroll())
                    .child(self.render_preview(layout, width, cx))
                    .child(
                        div()
                            .id("skin-content")
                            .max_w(px(layout.pane_width + 8.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .min_w_0()
                            .p_1()
                            .when(layout.stacked, |el| el.w_full().flex_shrink_0())
                            .when(!layout.stacked, |el| {
                                el.flex_1().h_full().overflow_y_scroll()
                            })
                            .child(self.render_capes(layout.cape_columns, cx))
                            .child(gallery)
                            .with_scrollbars(),
                    )
                    .with_scrollbars(),
            )
            .children(
                self.message
                    .as_ref()
                    .filter(|_| self.dialog.is_none() && self.library_dialog.is_none())
                    .map(|m| {
                        crate::ui::motion::notice(
                            m,
                            div()
                                .id("skin-status")
                                .role(Role::Label)
                                .aria_label(text(cx, m))
                                .text_size(crate::ui::typography::sm())
                                .w_full()
                                .pr(px(RIGHT_BLEED))
                                .min_w_0()
                                .overflow_hidden()
                                .text_color(rgb(p.warning))
                                .child(text(cx, m)),
                            cx,
                        )
                    }),
            )
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(dialog, leaving),
                cx,
                |this, cx| this.render_import(cx),
            ))
            .children(self.render_skin_menu(cx))
            .children(crate::ui::closing::draw(
                self,
                crate::ui::closing::slot!(library_dialog, library_leaving),
                cx,
                |this, cx| this.render_skin_dialog(cx),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct PreviewFixture {
        skins: Entity<Skins>,
        width: f32,
    }
    impl Render for PreviewFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut layout = Layout::new(900.);
            layout.preview_width = self.width;
            div()
                .size_full()
                .text_size(crate::ui::typography::text(
                    crate::ui::typography::BODY_SIZE,
                ))
                .font_family(crate::ui::typography::body(cx))
                .child(
                    self.skins
                        .update(cx, |skins, cx| skins.render_preview(layout, self.width, cx)),
                )
        }
    }
    #[gpui::test]
    fn model_controls_stay_on_one_row_in_narrow_preview_in_both_languages(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::typography::init(cx);
        });
        let skins = cx.update(|cx| fixture(cx, root.path()));
        for language in [
            crate::theme::Language::English,
            crate::theme::Language::Spanish,
        ] {
            cx.update(|cx| cx.global_mut::<crate::theme::Theme>().language = language);
            for width in [190., 220., 240.] {
                let handle =
                    cx.open_window(gpui::size(px(width), px(700.)), |_, _| PreviewFixture {
                        skins: skins.clone(),
                        width,
                    });
                cx.update_window(handle.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
                let buttons: Vec<_> =
                    ["skin-model-Classic", "skin-model-Slim", "skin-model-Elytra"]
                        .iter()
                        .map(|label| visual.debug_bounds(label).unwrap())
                        .collect();
                for button in &buttons {
                    assert_eq!(button.size.height, px(36.));
                    assert_eq!(button.top(), buttons[0].top());
                    assert!(button.left() >= px(0.) && button.right() <= px(width));
                    assert!(button.size.width >= px(58.));
                }
                for end in [-180., 180.] {
                    handle
                        .update(cx, |fixture, _, cx| {
                            fixture.skins.update(cx, |skins, _| skins.pose.yaw = end);
                            cx.notify();
                        })
                        .unwrap();
                    cx.update_window(handle.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                    })
                    .unwrap();
                    let track = visual.debug_bounds("skin-track-0").unwrap();
                    let thumb = visual.debug_bounds("skin-thumb-0").unwrap();
                    assert!(
                        thumb.left() >= track.left() && thumb.right() <= track.right(),
                        "{thumb:?} vs {track:?}"
                    );
                    if end < 0. {
                        assert_eq!(thumb.left(), track.left());
                    } else {
                        assert_eq!(thumb.right(), track.right());
                    }
                }
            }
        }
    }
    fn fixture(cx: &mut gpui::App, root: &std::path::Path) -> Entity<Skins> {
        let paths = noxmera_core::LauncherPaths::new(root);
        let runtime = NetworkRuntime::new().unwrap();
        let account = AccountStore::new(paths.clone());
        let accounts = cx.new(|cx| Accounts::fixture(account.clone(), runtime.clone(), cx));
        cx.new(|cx| {
            let mut skins = Skins::new(SkinStore::new(&paths), account, accounts, runtime, cx);
            skins.refresh_task = None;
            skins.preview_task = None;
            skins
        })
    }
    #[gpui::test]
    fn copy_from_player_blocks_background_clicks_until_closed(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let skins = cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(temp.path()));
            crate::ui::input::init(cx);
            crate::ui::typography::init(cx);
            fixture(cx, temp.path())
        });
        let window = cx.update(|cx| {
            let skins = skins.clone();
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(960.), px(640.)),
                    ))),
                    ..Default::default()
                },
                move |_, _| skins,
            )
        });
        let window = crate::window_state::finish(cx, window);
        let click = |cx: &mut gpui::TestAppContext, selector| {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
        };
        let newest = skins.read_with(cx, |skins, _| skins.newest);
        click(cx, "skin-player");
        assert!(skins.read_with(cx, |skins, _| skins.dialog.is_some()));
        click(cx, "skin-sort");
        assert_eq!(skins.read_with(cx, |skins, _| skins.newest), newest);
        click(cx, "skin-import-cancel");
        assert!(skins.read_with(cx, |skins, _| skins.dialog.is_none()));
        click(cx, "skin-sort");
        assert_ne!(skins.read_with(cx, |skins, _| skins.newest), newest);
    }

    struct CapeScrollFixture {
        skins: Entity<Skins>,
        page: gpui::ScrollHandle,
    }
    impl Render for CapeScrollFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("page")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .with_tracked_scrollbars(&self.page)
                .p_4()
                .child(
                    // Three 96 px cards and two gaps: the positions below.
                    div()
                        .w(px(304.))
                        .flex_shrink_0()
                        .child(self.skins.update(cx, |skins, cx| skins.render_capes(3, cx))),
                )
                .child(div().h(px(1000.)).flex_shrink_0())
        }
    }
    #[gpui::test]
    fn wheel_on_cards_scrolls_capes_and_background_scrolls_page(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(temp.path())));
        let skins = cx.update(|cx| fixture(cx, temp.path()));
        skins.update(cx, |skins, _| {
            skins.cape_columns = 3;
            skins.pane_width = 304.;
            skins.capes = (0..7)
                .map(|i| CapeRow {
                    entry: Cape {
                        id: i.to_string(),
                        alias: i.to_string(),
                        url: String::new(),
                        state: String::new(),
                    },
                    texture: None,
                    thumbnail: None,
                })
                .collect();
        });
        let page = gpui::ScrollHandle::new();
        let list = skins.read_with(cx, |s, _| s.cape_scroll.clone());
        let window = cx.open_window(gpui::size(px(360.), px(340.)), |_, _| CapeScrollFixture {
            skins,
            page: page.clone(),
        });
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
        };
        draw(cx);
        {
            // No cape has more padding than the other cards and must not take a wider
            // share of its row: every card the same width, one column per position.
            let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
            let cards: Vec<_> = [
                "cape-card-0",
                "cape-card-1",
                "cape-card-2",
                "cape-card-3",
                "cape-card-4",
                "cape-card-5",
            ]
            .iter()
            .map(|name| visual.debug_bounds(name).unwrap())
            .collect();
            for card in &cards {
                assert_eq!(card.size.width, px(96.));
            }
            assert_eq!(cards[3].left(), cards[0].left());
            assert_eq!(cards[4].left(), cards[1].left());
        }
        let origin = list.0.borrow().base_handle.bounds().origin;
        let wheel = |cx: &mut gpui::TestAppContext, x: f32, y: f32, dy: f32| {
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                        position: origin + gpui::point(px(x), px(y)),
                        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .unwrap();
            draw(cx);
        };
        wheel(cx, 30., 20., -40.);
        assert_eq!(list.0.borrow().base_handle.offset().y, px(-40.));
        assert_eq!(page.offset().y, px(0.));
        // Horizontal/vertical gaps and their intersections belong to real neighbours.
        for (x, y) in [(100., 20.), (30., 132.), (100., 132.)] {
            list.0
                .borrow()
                .base_handle
                .set_offset(gpui::point(px(0.), px(0.)));
            page.set_offset(gpui::point(px(0.), px(0.)));
            draw(cx);
            wheel(cx, x, y, -40.);
            assert_eq!(list.0.borrow().base_handle.offset().y, px(-40.));
            assert_eq!(page.offset().y, px(0.));
            wheel(cx, x, y, 40.);
            assert_eq!(list.0.borrow().base_handle.offset().y, px(0.));
            assert_eq!(page.offset().y, px(0.));
        }
        // Exterior margins belong to the page, even with the inner list mid-scroll.
        for (x, y) in [(-8., 20.), (320., 20.)] {
            list.0
                .borrow()
                .base_handle
                .set_offset(gpui::point(px(0.), px(-40.)));
            page.set_offset(gpui::point(px(0.), px(0.)));
            draw(cx);
            wheel(cx, x, y, 40.);
            assert_eq!(list.0.borrow().base_handle.offset().y, px(-40.));
            wheel(cx, x, y, -40.);
            assert_eq!(
                list.0.borrow().base_handle.offset().y,
                px(-40.),
                "background x={x}, y={y}"
            );
            assert_eq!(page.offset().y, px(-40.));
        }
        // Last row: two cards and an empty cell to their right.
        list.0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.), px(-136.)));
        page.set_offset(gpui::point(px(0.), px(0.)));
        draw(cx);
        wheel(cx, 220., 156., -40.);
        assert_eq!(list.0.borrow().base_handle.offset().y, px(-136.));
        assert_eq!(page.offset().y, px(-40.));
        wheel(cx, 220., 156., 40.);
        assert_eq!(
            list.0.borrow().base_handle.offset().y,
            px(-136.),
            "empty cell must not scroll back through capes"
        );
        assert_eq!(page.offset().y, px(0.));
        page.set_offset(gpui::point(px(0.), px(0.)));
        draw(cx);
        wheel(cx, 30., 20., -40.);
        assert_eq!(page.offset().y, px(0.), "cape boundary must not move page");
        list.0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.), px(0.)));
        page.set_offset(gpui::point(px(0.), px(-40.)));
        draw(cx);
        wheel(cx, 30., 20., 40.);
        assert_eq!(list.0.borrow().base_handle.offset().y, px(0.));
        assert_eq!(
            page.offset().y,
            px(-40.),
            "cape boundary must not move page upwards"
        );
    }
    fn shown(
        cx: &mut gpui::TestAppContext,
        root: &std::path::Path,
    ) -> (Entity<Skins>, gpui::AnyWindowHandle) {
        let skins = cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root));
            crate::ui::input::init(cx);
            crate::ui::typography::init(cx);
            fixture(cx, root)
        });
        let window = cx.update(|cx| {
            let skins = skins.clone();
            cx.open_window(Default::default(), move |_, _| skins)
        });
        let window = crate::window_state::finish(cx, window);
        (skins, window.into())
    }
    /// Draws, delivers one display frame and lets the render finish. Returns
    /// how many frame callbacks ran.
    fn frame(cx: &mut gpui::TestAppContext, window: gpui::AnyWindowHandle) -> usize {
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let ran = cx
            .update_window(window, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
        ran
    }
    #[gpui::test]
    fn preview_coalesces_pointer_burst_and_stops_when_idle(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let (skins, window) = shown(cx, temp.path());
        frame(cx, window);
        frame(cx, window);
        skins.update(cx, |skins, cx| {
            for yaw in 0..1000 {
                skins.pose.yaw = yaw as f32;
                skins.queue_render(cx);
            }
            assert!(
                skins.preview_task.is_none(),
                "renders wait for a display frame"
            );
        });
        frame(cx, window);
        frame(cx, window);
        skins.read_with(cx, |skins, _| {
            assert!(skins.preview.is_some());
            assert!(skins.preview_task.is_none());
            assert_eq!(skins.pose.yaw, 999.);
            let expected = skin_render::bgra(skin_render::render(
                &skins.skin,
                None,
                skins.model,
                skins.pose,
                256,
                352,
            ));
            assert_eq!(
                skins.preview.as_ref().unwrap().as_bytes(0),
                Some(expected.as_raw().as_slice())
            );
        });
        frame(cx, window);
        assert_eq!(frame(cx, window), 0, "no frames while nothing changes");
        assert!(skins.read_with(cx, |skins, _| !skins.frame_requested));
    }
    #[gpui::test]
    fn playback_follows_display_frames_pauses_and_stops_while_hidden(
        cx: &mut gpui::TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let (skins, window) = shown(cx, temp.path());
        frame(cx, window);
        skins.update(cx, |skins, cx| skins.toggle_play(0, cx));
        let mut images = vec![];
        for _ in 0..4 {
            assert_eq!(frame(cx, window), 1);
            images.push(skins.read_with(cx, |skins, _| skins.preview.clone().unwrap()));
        }
        // Every display frame publishes a new image: the rate is the display's.
        assert!(
            images
                .windows(2)
                .all(|pair| !Arc::ptr_eq(&pair[0], &pair[1]))
        );
        skins.update(cx, |skins, cx| skins.visible(false, cx));
        skins.read_with(cx, |skins, _| {
            assert!(skins.preview.is_none(), "a hidden page frees its images");
            assert_eq!(skins.playing, Some(0));
        });
        frame(cx, window);
        assert_eq!(frame(cx, window), 0, "a hidden page asks for no frames");
        skins.update(cx, |skins, cx| skins.visible(true, cx));
        frame(cx, window);
        frame(cx, window);
        assert!(skins.read_with(cx, |skins, _| skins.preview.is_some()));
        skins.update(cx, |skins, cx| {
            skins.toggle_play(0, cx);
            assert!(skins.animation_time.is_none());
        });
        frame(cx, window);
        frame(cx, window);
        assert_eq!(frame(cx, window), 0, "a paused preview asks for no frames");
    }
    #[gpui::test]
    fn returning_to_skins_redraws_cape_thumbnails(cx: &mut gpui::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let (skins, window) = shown(cx, temp.path());
        skins.update(cx, |skins, cx| {
            skins.capes.push(CapeRow {
                entry: noxmera_core::skins::Cape {
                    id: "cape".into(),
                    url: String::new(),
                    alias: "Cape".into(),
                    state: String::new(),
                },
                texture: Some(Arc::new(image::RgbaImage::new(64, 32))),
                thumbnail: None,
            });
            skins.visible(false, cx);
            assert!(skins.capes[0].thumbnail.is_none());
            skins.visible(true, cx);
            assert!(
                skins.capes[0].thumbnail.is_some(),
                "capes come back with the page"
            );
        });
        frame(cx, window);
    }
    #[test]
    fn yaw_stays_in_the_slider_range() {
        assert_eq!(super::wrap_yaw(372.), 12.);
        assert_eq!(super::wrap_yaw(-190.), 170.);
        let mut pose = Pose::default();
        for _ in 0..100 {
            advance_pose(&mut pose, 0, Duration::from_millis(250));
            assert!((-180.0..180.0).contains(&pose.yaw), "{}", pose.yaw);
        }
    }
    #[test]
    fn playback_speed_is_independent_of_frame_rate_and_late_frames() {
        for axis in 0..3 {
            let mut smooth = Pose::default();
            let mut slow = smooth;
            let mut uneven = smooth;
            for _ in 0..60 {
                advance_pose(&mut smooth, axis, Duration::from_nanos(1_000_000_000 / 60));
            }
            for _ in 0..8 {
                advance_pose(&mut slow, axis, Duration::from_millis(125));
            }
            for millis in [7, 200, 33, 400, 60, 300] {
                advance_pose(&mut uneven, axis, Duration::from_millis(millis));
            }
            for pose in [smooth, uneven] {
                assert!((pose.yaw - slow.yaw).abs() < 0.001);
                assert!((pose.pitch - slow.pitch).abs() < 0.001);
                assert!((pose.walk - slow.walk).abs() < 0.001);
            }
            assert!((slow.walk - 1.44).abs() < 0.001);
            if axis == 0 {
                assert!((slow.yaw - 70.5).abs() < 0.001);
            }
        }
    }
    #[test]
    fn cape_gaps_require_existing_neighbours_and_exclude_unfilled_cells() {
        let grid = CardGrid {
            columns: 4,
            items: 6,
            width: 96.,
            height: 128.,
            include_gaps: true,
        };
        for (x, y) in [
            (20., 20.),
            (100., 20.),
            (20., 132.),
            (100., 132.),
            (20., 150.),
            (100., 150.),
        ] {
            assert!(grid.contains_card(x, y), "{x},{y}");
        }
        for (x, y) in [
            (-1., 20.),
            (420., 20.),
            (220., 150.),
            (320., 150.),
            (220., 132.),
            (204., 132.),
            (20., 264.),
            (204., 150.),
        ] {
            assert!(!grid.contains_card(x, y), "{x},{y}");
        }
        assert!(
            !CardGrid {
                include_gaps: false,
                ..grid
            }
            .contains_card(100., 20.)
        );
    }
    #[test]
    fn narrow_and_wide_layouts_keep_cards_inside_padded_pane() {
        for width in [200., 300., 425., 550., 699., 700., 900., 1200., 1600.] {
            let layout = Layout::new(width);
            for (columns, tile) in [
                (
                    layout.cape_columns,
                    crate::ui::typography::grow(CAPE_MIN_WIDTH),
                ),
                (
                    layout.skin_columns,
                    crate::ui::typography::grow(SKIN_MIN_WIDTH),
                ),
            ] {
                assert!(
                    columns as f32 * tile + (columns - 1) as f32 * 8. <= layout.pane_width,
                    "cards exceed the pane at width={width}"
                );
            }
            if !layout.stacked {
                assert!(layout.preview_width + 24. + layout.pane_width + 8. <= width);
            }
        }
        assert!(Layout::new(425.).stacked);
        assert!(!Layout::new(1200.).stacked);
    }
    #[test]
    fn repeated_reflow_preserves_the_same_cape_anchor_until_user_scrolls() {
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item_strict(5, ScrollStrategy::Top);
        let mut anchor = None;
        reflow_scroll(&scroll, 2, 4, 136., 30, &mut anchor);
        assert_eq!(anchor, Some(10));
        assert_eq!(
            scroll
                .0
                .borrow()
                .deferred_scroll_to_item
                .unwrap()
                .item_index,
            2
        );
        reflow_scroll(&scroll, 4, 9, 136., 30, &mut anchor);
        reflow_scroll(&scroll, 9, 2, 136., 30, &mut anchor);
        assert_eq!(
            scroll
                .0
                .borrow()
                .deferred_scroll_to_item
                .unwrap()
                .item_index,
            5
        );
        // A new user scroll establishes a new anchor for the next resize.
        anchor = None;
        scroll.scroll_to_item_strict(2, ScrollStrategy::Top);
        reflow_scroll(&scroll, 2, 4, 136., 30, &mut anchor);
        assert_eq!(anchor, Some(4));
    }
}
