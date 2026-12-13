//! Column titles of the file table: a click orders the list by that column and
//! a second click reverses it. The header is one tab stop: Left/Right move
//! between titles and Enter/Space order by the marked one. The order is shared
//! by every editor list and saved in the launcher settings.
use super::{ModManager, Row};
use crate::theme;
use gpui::{Context, Window, div, prelude::*, px, rgb};
use noxmera_core::launcher_settings::{ContentColumn, ContentOrder, LauncherSettings};
use std::sync::{Arc, Mutex};

/// The order a list opens with: the one saved last, A→Z by name otherwise.
pub(super) fn saved_order(cx: &gpui::App) -> Option<ContentOrder> {
    cx.try_global::<crate::settings::Preferences>()
        .map(|preferences| preferences.0.content_order)
}

/// Widths shared by the titles and the rows.
pub(super) const STATUS_WIDTH: f32 = 55.;
/// Fits its title with a wide interface font too.
pub(super) const ICON_WIDTH: f32 = 48.;
pub(super) const VERSION_WIDTH: f32 = 105.;
pub(super) const DATE_WIDTH: f32 = 94.;
pub(super) const AUTHOR_WIDTH: f32 = 108.;

/// A column width for the chosen text size.
pub(super) fn width(width: f32) -> f32 {
    crate::ui::typography::grow(width)
}

/// Serializes the background saves so the last click is the one on disk.
#[derive(Clone, Default)]
pub(super) struct OrderSaver {
    latest: Arc<Mutex<ContentOrder>>,
    writing: Arc<Mutex<()>>,
}

impl ModManager {
    /// Columns shown at the current width, left to right (the icon has no order).
    pub(super) fn sort_columns(version: bool, date: bool, author: bool) -> Vec<ContentColumn> {
        let mut columns = vec![ContentColumn::Status, ContentColumn::Name];
        columns.extend(version.then_some(ContentColumn::Version));
        columns.extend(date.then_some(ContentColumn::Date));
        columns.extend(author.then_some(ContentColumn::Author));
        columns
    }

    /// A click on a title (or Enter on the marked one).
    pub(super) fn sort_by(&mut self, column: ContentColumn, cx: &mut Context<Self>) {
        self.order = self.order.clicked(column);
        self.save_order(cx);
        if self.loading || self.search.pending || self.rows.len() < self.total {
            // Rows still to come would arrive in the old order: read them again.
            self.refresh(0, cx);
        } else {
            self.resort(cx);
        }
        cx.notify();
    }

    /// Orders the rows already read, without touching the disk. The selection,
    /// search and icons stay; the view follows the keyboard row, or goes to
    /// the top when there is none.
    fn resort(&mut self, cx: &mut Context<Self>) {
        let name_at = |rows: &[Row], index: Option<usize>| {
            index
                .and_then(|i| rows.get(i))
                .map(|row| row.entry.file_name.clone())
        };
        // A right-click menu belongs to a row index that is about to move.
        self.menu = None;
        let anchor = name_at(&self.rows, self.anchor);
        let cursor = name_at(&self.rows, self.cursor);
        let order = self.order;
        self.rows
            .sort_by(|a, b| noxmera_core::mods::compare_entries(&a.entry, &b.entry, order));
        self.search.names = Arc::new(
            self.rows
                .iter()
                .map(|row| row.entry.file_name.clone())
                .collect(),
        );
        let position = |name: Option<String>, rows: &[Row]| {
            name.and_then(|name| rows.iter().position(|row| row.entry.file_name == name))
        };
        self.anchor = position(anchor, &self.rows);
        self.cursor = position(cursor, &self.rows);
        match self.cursor.or(self.anchor) {
            Some(index) => self
                .scroll
                .scroll_to_item(index, gpui::ScrollStrategy::Nearest),
            None => self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top),
        }
        // Thumbnails follow their rows; reload only the ones now missing.
        self.cancel_icons();
        self.update_detail(cx);
        self.load_icons(self.icon_range.clone(), cx);
    }

    /// Every open list follows the new order; the file is written in the
    /// background, and an error is shown in the list.
    fn save_order(&mut self, cx: &mut Context<Self>) {
        if let Some(preferences) = cx.try_global::<crate::settings::Preferences>() {
            let mut preferences = preferences.clone();
            preferences.0.content_order = self.order;
            cx.set_global(preferences);
        }
        *self
            .order_saver
            .latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = self.order;
        let saver = self.order_saver.clone();
        let root = self.instances.paths().root().to_owned();
        let work = cx.background_executor().spawn(async move {
            let _writing = saver
                .writing
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let order = *saver
                .latest
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let mut settings = LauncherSettings::load(&root)?;
            if settings.content_order == order {
                return Ok(());
            }
            settings.content_order = order;
            settings.save(&root)
        });
        self.order_task = Some(cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                let _ = this.update(cx, |this, cx| {
                    this.message = Some(error);
                    cx.notify();
                });
            }
        }));
    }

    /// Left/Right move between the titles, Home/End to the ends, Enter or
    /// Space orders by the marked title.
    pub(super) fn header_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        columns: &[ContentColumn],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        if !self.header_focus.contains_focused(window, cx)
            || columns.is_empty()
            || modifiers.control
            || modifiers.alt
            || modifiers.platform
        {
            return;
        }
        let last = columns.len() - 1;
        let at = self.header_cursor.min(last);
        match event.keystroke.key.as_str() {
            "left" | "h" => self.header_cursor = at.saturating_sub(1),
            "right" | "l" => self.header_cursor = (at + 1).min(last),
            "home" => self.header_cursor = 0,
            "end" => self.header_cursor = last,
            // Back down to the rows (the titles are not a tab stop).
            "down" | "j" => self.rows_focus.focus(window, cx),
            "enter" | "space" => {
                self.header_cursor = at;
                self.sort_by(columns[at], cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_header(
        &self,
        columns: &[ContentColumn],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = theme::palette(cx);
        let keyboard = crate::ui::keyboard_focused(&self.header_focus, window);
        let marked = columns.get(self.header_cursor.min(columns.len().saturating_sub(1)));
        let title = |column: ContentColumn, cx: &mut Context<Self>| {
            let label = crate::i18n::text(
                cx,
                match column {
                    ContentColumn::Status => "ESTADO",
                    ContentColumn::Name => "NOMBRE",
                    ContentColumn::Version => "VERSIÓN",
                    ContentColumn::Date => "FECHA",
                    ContentColumn::Author => "AUTOR",
                },
            );
            let active = self.order.column == column;
            let state = if !active {
                crate::i18n::localized_format!(cx, "Not sorted", "Sin ordenar")
            } else if self.order.descending {
                crate::i18n::localized_format!(cx, "Sorted descending", "Orden descendente")
            } else {
                crate::i18n::localized_format!(cx, "Sorted ascending", "Orden ascendente")
            };
            let index = columns.iter().position(|c| *c == column).unwrap_or(0);
            crate::ui::button::bare_control(
                ("mods-sort", column as usize),
                label.clone(),
                false,
                move |this: &mut Self, window, cx| {
                    this.header_focus.focus(window, cx);
                    this.header_cursor = index;
                    this.sort_by(column, cx);
                },
                cx,
            )
            .debug_selector(move || match column {
                ContentColumn::Status => "mods-status-heading".into(),
                column => format!("mods-sort-{column:?}").to_lowercase(),
            })
            .tab_stop(false)
            .aria_description(state)
            .relative()
            .min_w_0()
            .h_full()
            .p_0()
            .flex()
            .items_center()
            .border_1()
            .border_color(rgb(if keyboard && marked == Some(&column) {
                palette.focus
            } else {
                palette.panel
            }))
            .text_color(rgb(if active { palette.text } else { palette.muted }))
            .hover(move |style| style.text_color(rgb(palette.text)))
            // Like Prism: the title is cut where it does not fit (no "…") and the
            // arrow sits right after it, always whole.
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(label),
            )
            .when(active, |title| {
                title.child(
                    div()
                        .debug_selector(|| "mods-sort-arrow".into())
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .child(crate::assets::icon(
                            if self.order.descending {
                                "icons/chevrondown.svg"
                            } else {
                                "icons/chevronup.svg"
                            },
                            12.,
                            palette.text,
                            cx,
                        )),
                )
            })
        };
        let fixed =
            |title: gpui::Stateful<gpui::Div>, width: f32| title.w(px(width)).flex_shrink_0();
        div()
            .id("mods-header")
            .debug_selector(|| "mods-header".into())
            .track_focus(&self.header_focus)
            .on_key_down(cx.listener({
                let columns = columns.to_vec();
                move |this, event: &gpui::KeyDownEvent, window, cx| {
                    this.header_key(event, &columns, window, cx)
                }
            }))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(32.0))
            .flex_shrink_0()
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(palette.muted))
            .bg(rgb(palette.panel))
            .border_b_1()
            .border_color(rgb(palette.border))
            .child(fixed(title(ContentColumn::Status, cx), width(STATUS_WIDTH)).justify_center())
            .child(
                div()
                    .w(px(width(ICON_WIDTH)))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(crate::i18n::text(cx, "ICONO")),
            )
            .child(title(ContentColumn::Name, cx).flex_1())
            .when(columns.contains(&ContentColumn::Version), |header| {
                header.child(fixed(
                    title(ContentColumn::Version, cx),
                    width(VERSION_WIDTH),
                ))
            })
            .when(columns.contains(&ContentColumn::Date), |header| {
                header.child(fixed(title(ContentColumn::Date, cx), width(DATE_WIDTH)))
            })
            .when(columns.contains(&ContentColumn::Author), |header| {
                header.child(fixed(title(ContentColumn::Author, cx), width(AUTHOR_WIDTH)))
            })
    }
}
