//! Native selectors, with optional search and virtualized rows.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    theme,
    ui::button::button,
    ui::input::{FIELD_HEIGHT, FIELD_LINE_HEIGHT, FIELD_PADDING, FIELD_TEXT_SIZE, TextInput},
};
use gpui::{
    Anchor, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Pixels,
    Render, Subscription, UniformListScrollHandle, Window, anchored, deferred, div, point,
    prelude::*, px, rgb, uniform_list,
};
use std::{cell::Cell, rc::Rc};

const ROW_HEIGHT: f32 = 36.;
const MENU_INSET: f32 = 9.; // 8 px padding + 1 px border.

struct PlainMenuLayout {
    top: Pixels,
    rows: usize,
    first: usize,
}

fn plain_menu_layout(
    bounds: Bounds<Pixels>,
    height: Pixels,
    len: usize,
    selected: usize,
) -> PlainMenuLayout {
    let capacity =
        (((height - px(16. + 2. * MENU_INSET)) / px(ROW_HEIGHT)).floor() as usize).clamp(1, 6);
    let rows = len.max(1).min(capacity);
    let first = selected
        .saturating_sub(rows / 2)
        .min(len.saturating_sub(rows));
    let menu_height = px(rows as f32 * ROW_HEIGHT + 2. * MENU_INSET);
    // Align the selected row's center with the trigger, like a native combo box.
    let top = bounds.top() + bounds.size.height / 2.
        - px(MENU_INSET + (selected.saturating_sub(first) as f32 + 0.5) * ROW_HEIGHT);
    PlainMenuLayout {
        top: top.clamp(px(8.), (height - px(8.) - menu_height).max(px(8.))),
        rows,
        first,
    }
}

pub struct Selection(pub String);
/// Multi-select marks after a change: `(value, excluded)`, in the order chosen.
pub struct Marks(pub Vec<(String, bool)>);
#[derive(Clone)]
pub struct OptionItem {
    pub value: String,
    pub label: String,
    /// A non-selectable group title in a multi-select menu.
    pub header: bool,
}
impl OptionItem {
    pub fn new(value: String, label: String) -> Self {
        Self {
            value,
            label,
            header: false,
        }
    }
    pub fn header(label: String) -> Self {
        Self {
            value: String::new(),
            label,
            header: true,
        }
    }
}
/// Several values at once: a click includes, a second click excludes (when
/// allowed) and the next one clears. The empty value clears every mark.
struct Multi {
    marks: Vec<(String, bool)>,
    exclusions: bool,
}
pub struct Select {
    title: &'static str,
    items: Vec<OptionItem>,
    visible: Vec<usize>,
    selected: Option<String>,
    expanded: bool,
    /// The closed list fading out, where it was open.
    leaving: Option<crate::ui::motion::Leaving>,
    /// How much of the list shows, and how many times it has opened.
    shown: crate::ui::motion::Shown,
    turn: usize,
    opened_at: (Anchor, Pixels),
    active: usize,
    disabled: bool,
    compact: bool,
    trigger_bounds: Rc<Cell<Bounds<Pixels>>>,
    trigger_focus: FocusHandle,
    menu_focus: FocusHandle,
    search: Option<Entity<TextInput>>,
    scroll: UniformListScrollHandle,
    reveal_active: bool,
    multi: Option<Multi>,
    _search_observer: Option<Subscription>,
}
impl EventEmitter<Selection> for Select {}
impl EventEmitter<Marks> for Select {}
impl Select {
    /// A searchable multi-select; listeners receive [`Marks`] instead of [`Selection`].
    pub fn multi(title: &'static str, prompt: &'static str, cx: &mut Context<Self>) -> Self {
        let mut select = Self::build(title, Some(prompt), cx);
        select.multi = Some(Multi {
            marks: Vec::new(),
            exclusions: true,
        });
        select
    }
    pub fn marks(&self) -> &[(String, bool)] {
        self.multi.as_ref().map_or(&[], |m| m.marks.as_slice())
    }
    /// Replace the marks without emitting (the owner already knows them).
    pub fn set_marks(&mut self, marks: Vec<(String, bool)>, cx: &mut Context<Self>) {
        if let Some(multi) = &mut self.multi {
            multi.marks = marks;
            cx.notify();
        }
    }
    /// Whether a second click excludes; turning it off drops exclusion marks.
    pub fn set_exclusions(&mut self, allowed: bool, cx: &mut Context<Self>) {
        if let Some(multi) = &mut self.multi {
            multi.exclusions = allowed;
            if !allowed {
                multi.marks.retain(|(_, excluded)| !excluded);
            }
            cx.notify();
        }
    }
    /// Label of each marked value, for chips outside the menu.
    pub fn marked_labels(&self) -> Vec<(String, String, bool)> {
        self.marks()
            .iter()
            .map(|(value, excluded)| {
                let label = self
                    .items
                    .iter()
                    .find(|item| !item.header && &item.value == value)
                    .map_or_else(|| value.clone(), |item| item.label.clone());
                (value.clone(), label, *excluded)
            })
            .collect()
    }
    fn multi_label(&self, cx: &gpui::App) -> Option<String> {
        let multi = self.multi.as_ref()?;
        if multi.marks.is_empty() {
            let all = self
                .items
                .iter()
                .find(|item| !item.header && item.value.is_empty())
                .map_or(self.title, |item| item.label.as_str());
            return Some(crate::i18n::text(cx, all).to_string());
        }
        let labels = self.marked_labels();
        let mut text = labels
            .iter()
            .take(2)
            .map(|(_, label, excluded)| {
                if *excluded {
                    format!("−{label}")
                } else {
                    label.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        if labels.len() > 2 {
            text.push_str(&format!(" +{}", labels.len() - 2));
        }
        Some(text)
    }
    fn toggle_mark(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index).cloned() else {
            return;
        };
        let Some(multi) = &mut self.multi else {
            return;
        };
        if item.header {
            return;
        }
        if item.value.is_empty() {
            multi.marks.clear();
        } else {
            match multi
                .marks
                .iter()
                .position(|(value, _)| value == &item.value)
            {
                None => multi.marks.push((item.value.clone(), false)),
                Some(at) if !multi.marks[at].1 && multi.exclusions => multi.marks[at].1 = true,
                Some(at) => {
                    multi.marks.remove(at);
                }
            }
        }
        cx.emit(Marks(multi.marks.clone()));
        cx.notify();
    }
    fn step_active(&mut self, down: bool) {
        let mut next = self.active;
        loop {
            let candidate = if down {
                (next + 1).min(self.visible.len().saturating_sub(1))
            } else {
                next.saturating_sub(1)
            };
            if candidate == next {
                return;
            }
            next = candidate;
            if !self.items[self.visible[next]].header {
                self.active = next;
                return;
            }
        }
    }
    pub fn new(title: &'static str, cx: &mut Context<Self>) -> Self {
        Self::with_search(title, "Buscar versión…", cx)
    }
    pub fn with_search(title: &'static str, prompt: &'static str, cx: &mut Context<Self>) -> Self {
        Self::build(title, Some(prompt), cx)
    }
    pub fn without_search(title: &'static str, cx: &mut Context<Self>) -> Self {
        Self::build(title, None, cx)
    }
    fn build(title: &'static str, prompt: Option<&'static str>, cx: &mut Context<Self>) -> Self {
        let search = prompt.map(|prompt| cx.new(|cx| TextInput::new(prompt, 96, cx)));
        let observer = search.as_ref().map(|search| {
            cx.observe(search, |this, _, cx| {
                this.filter(cx);
            })
        });
        Self {
            title,
            items: Vec::new(),
            visible: Vec::new(),
            selected: None,
            expanded: false,
            leaving: None,
            shown: Default::default(),
            turn: 0,
            opened_at: (Anchor::TopLeft, px(0.)),
            active: 0,
            disabled: false,
            compact: false,
            trigger_bounds: Rc::new(Cell::new(Bounds::default())),
            trigger_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            search,
            scroll: UniformListScrollHandle::new(),
            reveal_active: false,
            multi: None,
            _search_observer: observer,
        }
    }
    pub fn set_items(
        &mut self,
        items: Vec<OptionItem>,
        selected: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.items = items;
        self.selected = selected;
        self.expanded = false;
        self.leaving = None;
        if let Some(search) = &self.search {
            search.update(cx, |search, cx| search.set_value("", cx));
        }
        self.filter(cx);
    }
    /// An installed version may be absent from (or newer than) the remote manifest.
    pub fn ensure_item(&mut self, item: OptionItem, cx: &mut Context<Self>) {
        if !self
            .items
            .iter()
            .any(|existing| existing.value == item.value)
        {
            self.items.push(item);
            self.filter(cx);
        }
    }
    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
        self.disabled = disabled;
        if disabled {
            self.fold(cx);
        }
        cx.notify();
    }
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        self.compact = compact;
        cx.notify();
    }
    pub fn set_selected(&mut self, selected: Option<String>, cx: &mut Context<Self>) {
        self.selected = selected;
        self.close(cx);
    }
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.fold(cx);
        cx.notify();
    }
    fn fold(&mut self, cx: &gpui::App) {
        if std::mem::take(&mut self.expanded) && crate::ui::motion::on(cx) {
            self.leaving = Some(crate::ui::motion::Leaving::from(&self.shown));
        }
    }
    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self
            .search
            .as_ref()
            .map(|search| search.read(cx).value().to_lowercase())
            .unwrap_or_default();
        self.visible = self
            .items
            .iter()
            .enumerate()
            // Group titles only make sense over the full, unfiltered list.
            .filter(|(_, item)| {
                if item.header {
                    query.is_empty()
                } else {
                    item.label.to_lowercase().contains(&query)
                }
            })
            .map(|(index, _)| index)
            .collect();
        // An exact match goes first while searching; the full list keeps its order
        // (group titles and "All" have empty values and must stay in place).
        if !query.is_empty() {
            self.visible
                .sort_by_key(|index| self.items[*index].value.to_lowercase() != query);
        }
        self.active = if query.is_empty() {
            self.visible
                .iter()
                .position(|index| Some(&self.items[*index].value) == self.selected.as_ref())
                .unwrap_or(0)
        } else {
            0
        };
        if self
            .visible
            .get(self.active)
            .is_some_and(|index| self.items[*index].header)
        {
            self.step_active(true);
        }
        self.scroll = UniformListScrollHandle::new();
        self.reveal_active = true;
        cx.notify();
    }
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        if self.multi.is_some() {
            // Stay open so several values can be marked in one go.
            self.toggle_mark(index, cx);
            return;
        }
        if let Some(item) = self.items.get(index) {
            self.selected = Some(item.value.clone());
            cx.emit(Selection(item.value.clone()));
        }
        self.fold(cx);
        self.trigger_focus.focus(window, cx);
        cx.notify();
    }
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.items.is_empty() {
            return;
        }
        if self.expanded {
            self.fold(cx);
        } else {
            self.expanded = true;
            self.turn += 1;
            self.leaving = None;
            if let Some(search) = &self.search {
                search.update(cx, |search, cx| search.set_value("", cx));
            }
            self.filter(cx);
            if let Some(search) = &self.search {
                search.read(cx).focus_handle(cx).focus(window, cx);
            } else {
                self.menu_focus.focus(window, cx);
            }
        }
        cx.notify();
    }
}
impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let label = self
            .selected
            .as_ref()
            .and_then(|selected| self.items.iter().find(|item| &item.value == selected))
            .map_or(self.title.to_owned(), |item| item.label.clone());
        let label = if let Some(label) = self.multi_label(cx) {
            label
        } else if self.selected.is_none()
            || matches!(self.title, "Ordenar" | "Type" | "Environment")
            || (matches!(
                self.title,
                "Instance" | "Category" | "Minecraft" | "Modloader"
            ) && self.selected.as_deref() == Some(""))
        {
            crate::i18n::text(cx, label).to_string()
        } else {
            label
        };
        let trigger_bounds = self.trigger_bounds.clone();
        let mut view = div()
            .relative()
            .w_full()
            .h(px(if self.compact { 32. } else { FIELD_HEIGHT }))
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(bounds) = bounds.first() {
                    trigger_bounds.set(*bounds);
                }
            })
            .child(
                crate::ui::button::control(
                    "selector",
                    label.clone(),
                    self.disabled || self.items.is_empty(),
                    |this, window, cx| this.toggle(window, cx),
                    cx,
                )
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .debug_selector({
                            let title = self.title;
                            move || format!("select-label-{title}")
                        })
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(label.clone()),
                )
                .child(
                    div()
                        .debug_selector({
                            let title = self.title;
                            move || format!("select-arrow-{title}")
                        })
                        .w(px(12.))
                        .flex_shrink_0()
                        .text_center()
                        // A mark in a fixed box: it does not follow the text size.
                        .text_size(px(if self.compact { 13. } else { FIELD_TEXT_SIZE }))
                        .child("▾"),
                )
                .debug_selector({
                    let title = self.title;
                    move || format!("select-trigger-{title}")
                })
                .aria_label(format!("{}: {label}", crate::i18n::text(cx, self.title)))
                // A tab stop while it can open (the handle hides the control's own).
                .track_focus(
                    &self
                        .trigger_focus
                        .clone()
                        .tab_stop(!(self.disabled || self.items.is_empty())),
                )
                .h(px(if self.compact { 32. } else { FIELD_HEIGHT }))
                .px(px(if self.compact { 8. } else { FIELD_PADDING }))
                .py_0()
                .text_size(crate::ui::typography::text(if self.compact {
                    13.
                } else {
                    FIELD_TEXT_SIZE
                }))
                .line_height(crate::ui::typography::text(FIELD_LINE_HEIGHT))
                .text_ellipsis(),
            );
        let now = cx.background_executor().now();
        let left = self.leaving.as_mut().and_then(|it| it.left(now));
        if left.is_none() {
            self.leaving = None;
        }
        if self.expanded || left.is_some() {
            let width = self
                .trigger_bounds
                .get()
                .size
                .width
                .max(px(if self.compact && self.search.is_none() {
                    220.
                } else {
                    120.
                }))
                .min((window.viewport_size().width - px(16.)).max(px(1.)));
            let bounds = self.trigger_bounds.get();
            let desired_height =
                px(FIELD_HEIGHT + 28.0 + self.visible.len().min(6) as f32 * ROW_HEIGHT);
            let below = window.viewport_size().height - bounds.bottom() - px(12.0);
            let above = bounds.top() - px(12.0);
            let open_below = below >= desired_height || below >= above;
            let available = if open_below { below } else { above };
            let max_height = available.max(px(104.0));
            let row_count =
                ((max_height - px(FIELD_HEIGHT + 28.0)) / px(ROW_HEIGHT)).floor() as usize;
            let list_height = px(self.visible.len().min(row_count.clamp(1, 6)) as f32 * ROW_HEIGHT);
            let (anchor, top, list_height, first) = if self.search.is_none() {
                let selected = self
                    .visible
                    .iter()
                    .position(|index| Some(&self.items[*index].value) == self.selected.as_ref())
                    .unwrap_or(0);
                let layout = plain_menu_layout(
                    bounds,
                    window.viewport_size().height,
                    self.visible.len(),
                    selected,
                );
                (
                    Anchor::TopLeft,
                    layout.top,
                    px(layout.rows as f32 * ROW_HEIGHT),
                    layout.first,
                )
            } else if open_below {
                (
                    Anchor::TopLeft,
                    bounds.bottom() + px(4.),
                    list_height,
                    self.active,
                )
            } else {
                (
                    Anchor::BottomLeft,
                    bounds.top() - px(4.),
                    list_height,
                    self.active,
                )
            };
            // Choosing another value would move the closed list to line up with it.
            if self.expanded {
                self.opened_at = (anchor, top);
            }
            let (anchor, top) = self.opened_at;
            if self.reveal_active {
                self.scroll.scroll_to_item_strict(
                    first,
                    if self.search.is_none() {
                        gpui::ScrollStrategy::Top
                    } else {
                        gpui::ScrollStrategy::Nearest
                    },
                );
                self.reveal_active = false;
            }
            let menu = div()
                .id("select-options")
                .track_focus(&self.menu_focus)
                .flex()
                .flex_col()
                .w(width)
                .when(self.expanded, |menu| menu.occlude())
                .when_some(left, |menu, left| {
                    window.request_animation_frame();
                    menu.opacity(left)
                })
                .p_2()
                .gap_2()
                .rounded_none()
                .bg(rgb(palette.panel))
                .border_1()
                .border_color(rgb(palette.border))
                .when(self.search.is_none(), |menu| {
                    menu.h(list_height + px(2. * MENU_INSET))
                })
                .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if !this.trigger_bounds.get().contains(&event.position) {
                        this.close(cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            this.close(cx);
                            this.trigger_focus.focus(window, cx);
                        }
                        "down" | "up" => {
                            this.step_active(event.keystroke.key == "down");
                            this.scroll
                                .scroll_to_item(this.active, gpui::ScrollStrategy::Nearest);
                            cx.notify();
                        }
                        "enter" | "space"
                            if event.keystroke.key == "enter" || this.search.is_none() =>
                        {
                            if let Some(index) = this.visible.get(this.active).copied() {
                                this.choose(index, window, cx);
                            }
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .children(self.search.clone())
                .child(if self.visible.is_empty() {
                    div()
                        .text_color(rgb(palette.muted))
                        .p_2()
                        .child(crate::i18n::text(cx, "Sin resultados"))
                } else {
                    div().h(list_height).child(
                        uniform_list(
                            "select-list",
                            self.visible.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                let palette = theme::palette(cx);
                                range
                                    .map(|row| {
                                        let index = this.visible[row];
                                        let item = &this.items[index];
                                        if item.header {
                                            return div().h(px(ROW_HEIGHT)).w_full().child(
                                                div()
                                                    .h_full()
                                                    .flex()
                                                    .items_end()
                                                    .pb_1()
                                                    .px(px(FIELD_PADDING))
                                                    .text_size(crate::ui::typography::xs())
                                                    .text_color(rgb(palette.muted))
                                                    .child(item.label.clone()),
                                            );
                                        }
                                        let label: gpui::SharedString =
                                            if matches!(
                                                this.title,
                                                "Ordenar" | "Type" | "Environment"
                                            ) || (matches!(
                                                this.title,
                                                "Instance" | "Category" | "Minecraft" | "Modloader"
                                            ) && item.value.is_empty())
                                            {
                                                crate::i18n::text(cx, &item.label)
                                            } else {
                                                item.label.clone().into()
                                            };
                                        let background = rgb(if row == this.active {
                                            palette.selection
                                        } else {
                                            palette.panel
                                        });
                                        let choose = move |this: &mut Self,
                                                           window: &mut Window,
                                                           cx: &mut Context<Self>| {
                                            if this.expanded {
                                                this.choose(index, window, cx)
                                            }
                                        };
                                        // Multi-select rows: an included value shows ✓, an
                                        // excluded one ✕; "All" is checked when nothing is.
                                        let mark = this.multi.as_ref().map(|multi| {
                                            if item.value.is_empty() {
                                                multi.marks.is_empty().then_some(false)
                                            } else {
                                                multi
                                                    .marks
                                                    .iter()
                                                    .find(|(value, _)| value == &item.value)
                                                    .map(|(_, excluded)| *excluded)
                                            }
                                        });
                                        let option = match mark {
                                            None => {
                                                button(("option", row), label, false, choose, cx)
                                            }
                                            Some(mark) => crate::ui::button::control(
                                                ("option", row),
                                                label.clone(),
                                                false,
                                                choose,
                                                cx,
                                            )
                                            .gap_2()
                                            .px(px(FIELD_PADDING))
                                            .text_size(crate::ui::typography::text(FIELD_TEXT_SIZE))
                                            .line_height(crate::ui::typography::text(
                                                FIELD_LINE_HEIGHT,
                                            ))
                                            .child(
                                                div()
                                                    .size(px(16.))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .border_1()
                                                    .border_color(rgb(palette.border))
                                                    .text_size(crate::ui::typography::xs())
                                                    .text_color(rgb(if mark == Some(true) {
                                                        palette.danger
                                                    } else {
                                                        palette.action
                                                    }))
                                                    .child(match mark {
                                                        Some(false) => "✓",
                                                        Some(true) => "✕",
                                                        None => "",
                                                    }),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().truncate().child(label),
                                            ),
                                        };
                                        div().h(px(ROW_HEIGHT)).w_full().child(
                                            option
                                                .w_full()
                                                .h_full()
                                                .flex()
                                                .items_center()
                                                .py_0()
                                                .border_0()
                                                .text_ellipsis()
                                                .bg(background),
                                        )
                                    })
                                    .collect()
                            }),
                        )
                        .h_full()
                        .with_tracked_scrollbars(&self.scroll),
                    )
                });
            view = view.child(
                deferred(
                    anchored()
                        .anchor(anchor)
                        .position(point(bounds.left(), top))
                        .snap_to_window_with_margin(px(8.0))
                        .child(crate::ui::motion::appear_noting(
                            ("select-opening", self.turn),
                            menu,
                            self.shown.clone(),
                            cx,
                        )),
                )
                .priority(1),
            );
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(Entity<Select>);
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(320.)).pt(px(160.)).child(self.0.clone())
        }
    }

    fn draw(handle: gpui::WindowHandle<Fixture>, cx: &mut gpui::TestAppContext) {
        cx.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }

    #[gpui::test]
    fn plain_menu_reopens_on_light_and_keyboard_preserves_or_changes_the_selection(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let handle = cx.open_window(gpui::size(px(480.), px(400.)), |_, cx| {
            Fixture(cx.new(|cx| {
                let mut select = Select::without_search("Theme", cx);
                select.set_items(
                    vec![
                        OptionItem::new("dark".into(), "Dark".into()),
                        OptionItem::new("light".into(), "Light".into()),
                    ],
                    Some("light".into()),
                    cx,
                );
                select
            }))
        });
        draw(handle, cx);
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| select.toggle(window, cx));
            })
            .unwrap();
        draw(handle, cx);
        handle
            .read_with(cx, |this, cx| {
                let select = this.0.read(cx);
                assert!(select.search.is_none());
                assert_eq!(select.active, 1);
                assert_eq!(select.visible, [0, 1]);
                let list = select.scroll.0.borrow().base_handle.bounds();
                assert_eq!(list.size.height, px(72.));
                assert!(
                    (list.top() + px(54.) - select.trigger_bounds.get().center().y).abs() < px(1.)
                );
            })
            .unwrap();
        cx.simulate_keystrokes(handle.into(), "enter");
        handle
            .read_with(cx, |this, cx| {
                let select = this.0.read(cx);
                assert!(!select.expanded);
                assert_eq!(select.selected.as_deref(), Some("light"));
            })
            .unwrap();
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| select.toggle(window, cx))
            })
            .unwrap();
        draw(handle, cx);
        cx.simulate_keystrokes(handle.into(), "up enter");
        handle
            .read_with(cx, |this, cx| {
                assert_eq!(this.0.read(cx).selected.as_deref(), Some("dark"))
            })
            .unwrap();
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| select.toggle(window, cx))
            })
            .unwrap();
        draw(handle, cx);
        cx.simulate_keystrokes(handle.into(), "down escape");
        handle
            .read_with(cx, |this, cx| {
                let select = this.0.read(cx);
                assert!(!select.expanded);
                assert_eq!(select.selected.as_deref(), Some("dark"));
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_closed_list_fades_out_where_it_was_and_no_longer_answers(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::motion::enable(cx);
        });
        let handle = cx.open_window(gpui::size(px(480.), px(400.)), |_, cx| {
            Fixture(cx.new(|cx| {
                let mut select = Select::without_search("Theme", cx);
                let items = ["dark", "light"].map(|it| OptionItem::new(it.into(), it.into()));
                select.set_items(items.into(), Some("light".into()), cx);
                select
            }))
        });
        let frames = |cx: &mut gpui::TestAppContext, count: usize| {
            for _ in 0..count {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.update_window(handle.into(), |_, window, cx| {
                    window.simulate_next_frame(cx);
                })
                .unwrap();
                draw(handle, cx);
            }
        };
        let list = |cx: &mut gpui::TestAppContext| {
            handle
                .read_with(cx, |this, cx| {
                    let select = this.0.read(cx);
                    let bounds = select.scroll.0.borrow().base_handle.bounds();
                    (bounds, select.leaving.is_some())
                })
                .unwrap()
        };
        frames(cx, 2);
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| select.toggle(window, cx))
            })
            .unwrap();
        frames(cx, 25);
        let (open, leaving) = list(cx);
        assert!(!leaving);
        // "dark" is above "light": an open list would line up with it instead.
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| select.choose(0, window, cx))
            })
            .unwrap();
        frames(cx, 2);
        assert_eq!(list(cx), (open, true));
        let light = open.origin + point(px(20.), px(54.));
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_click(light, Default::default());
        handle
            .read_with(cx, |this, cx| {
                assert_eq!(this.0.read(cx).selected.as_deref(), Some("dark"))
            })
            .unwrap();
        frames(cx, 25);
        assert!(!list(cx).1);
    }

    #[gpui::test]
    fn long_menus_reveal_selected_row_and_search_filters_still_prioritize_exact_matches(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let handle = cx.open_window(gpui::size(px(480.), px(400.)), |_, cx| {
            Fixture(cx.new(|cx| {
                let mut select = Select::without_search("Theme", cx);
                select.set_items(
                    (0..10)
                        .map(|i| OptionItem::new(i.to_string(), format!("Theme {i}")))
                        .collect(),
                    Some("9".into()),
                    cx,
                );
                select
            }))
        });
        draw(handle, cx);
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| select.toggle(window, cx))
            })
            .unwrap();
        draw(handle, cx);
        handle
            .read_with(cx, |this, cx| {
                let select = this.0.read(cx);
                let list = select.scroll.0.borrow();
                assert_eq!(select.active, 9);
                assert!(list.base_handle.offset().y < px(0.));
                assert_eq!(list.base_handle.bounds().size.height, px(216.));
                let active_top =
                    px(select.active as f32 * ROW_HEIGHT) + list.base_handle.offset().y;
                assert!(active_top >= px(0.));
                assert!(active_top + px(ROW_HEIGHT) <= list.base_handle.bounds().size.height);
                assert_eq!(select.selected.as_deref(), Some("9"));
            })
            .unwrap();

        let searchable = cx.new(|cx| {
            let mut select = Select::with_search("Version", "Search…", cx);
            select.set_items(
                vec![
                    OptionItem::new("1.21.1".into(), "1.21.1".into()),
                    OptionItem::new("1.21".into(), "1.21".into()),
                ],
                Some("1.21".into()),
                cx,
            );
            select
        });
        searchable.update(cx, |select, cx| {
            assert_eq!(select.active, 1);
            select
                .search
                .as_ref()
                .unwrap()
                .update(cx, |search, cx| search.set_value("1.21", cx));
        });
        cx.run_until_parked();
        searchable.read_with(cx, |select, _| {
            assert_eq!(select.visible, [1, 0]);
            assert_eq!(select.active, 0);
        });
        searchable.update(cx, |select, cx| {
            select
                .search
                .as_ref()
                .unwrap()
                .update(cx, |search, cx| search.set_value("no match", cx))
        });
        cx.run_until_parked();
        searchable.read_with(cx, |select, _| assert!(select.visible.is_empty()));
    }

    #[gpui::test]
    fn multi_select_includes_excludes_clears_and_skips_group_titles(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let handle = cx.open_window(gpui::size(px(480.), px(400.)), |_, cx| {
            Fixture(cx.new(|cx| {
                let mut select = Select::multi("Category", "Search…", cx);
                select.set_items(
                    vec![
                        OptionItem::new(String::new(), "All categories".into()),
                        OptionItem::header("Categories".into()),
                        OptionItem::new("adventure".into(), "Adventure".into()),
                        OptionItem::new("magic".into(), "Magic".into()),
                        OptionItem::header("Features".into()),
                        OptionItem::new("iris".into(), "Iris".into()),
                    ],
                    Some(String::new()),
                    cx,
                );
                select
            }))
        });
        let select = handle.read_with(cx, |this, _| this.0.clone()).unwrap();
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|cx| {
            cx.subscribe(&select, move |_, marks: &Marks, _| {
                seen.borrow_mut().push(marks.0.clone())
            })
            .detach()
        });
        draw(handle, cx);
        handle
            .update(cx, |this, window, cx| {
                this.0.update(cx, |select, cx| {
                    select.toggle(window, cx);
                    // Include, then exclude, then clear the same value.
                    select.choose(2, window, cx);
                    select.choose(3, window, cx);
                    select.choose(3, window, cx);
                    assert!(select.expanded, "marking keeps the menu open");
                    assert_eq!(
                        select.marks(),
                        [("adventure".into(), false), ("magic".into(), true)]
                    );
                    assert_eq!(select.multi_label(cx).unwrap(), "Adventure, −Magic");
                    select.choose(5, window, cx);
                    assert_eq!(select.multi_label(cx).unwrap(), "Adventure, −Magic +1");
                    select.choose(1, window, cx); // a group title does nothing
                    assert_eq!(select.marks().len(), 3);
                    select.choose(3, window, cx);
                    assert_eq!(select.marks().len(), 2);
                    // Without exclusions a second click clears and old exclusions go.
                    select.choose(3, window, cx);
                    select.choose(3, window, cx);
                    select.set_exclusions(false, cx);
                    assert_eq!(
                        select.marks(),
                        [("adventure".into(), false), ("iris".into(), false)]
                    );
                    select.choose(2, window, cx);
                    assert_eq!(select.marks(), [("iris".into(), false)]);
                    select.choose(0, window, cx); // "All" clears everything
                    assert!(select.marks().is_empty());
                    assert_eq!(select.multi_label(cx).unwrap(), "All categories");
                    // Keyboard navigation never lands on a group title.
                    select.active = 0;
                    select.step_active(true);
                    assert_eq!(select.active, 2);
                    select.active = 3;
                    select.step_active(true);
                    assert_eq!(select.active, 5);
                    select.step_active(false);
                    assert_eq!(select.active, 3);
                });
            })
            .unwrap();
        assert_eq!(events.borrow().len(), 9);
        assert!(events.borrow().last().unwrap().is_empty());
        // Searching hides group titles.
        select.update(cx, |select, cx| {
            select
                .search
                .as_ref()
                .unwrap()
                .update(cx, |search, cx| search.set_value("i", cx))
        });
        cx.run_until_parked();
        select.read_with(cx, |select, _| {
            assert!(select.visible.iter().all(|i| !select.items[*i].header));
        });
    }

    #[test]
    fn plain_menu_is_clamped_to_small_viewports_and_keeps_the_selected_row_in_range() {
        for height in [120., 240., 400.] {
            for top in [0., 60., height - 40.] {
                for selected in 0..10 {
                    let layout = plain_menu_layout(
                        Bounds::new(
                            point(px(20.), px(top)),
                            gpui::size(px(200.), px(FIELD_HEIGHT)),
                        ),
                        px(height),
                        10,
                        selected,
                    );
                    assert!(layout.top >= px(8.));
                    assert!(
                        layout.top + px(layout.rows as f32 * ROW_HEIGHT + 2. * MENU_INSET)
                            <= px(height - 8.)
                    );
                    assert!((layout.first..layout.first + layout.rows).contains(&selected));
                }
            }
        }
    }
}
