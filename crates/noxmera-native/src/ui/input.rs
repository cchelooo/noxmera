// SPDX-License-Identifier: Apache-2.0
// Adapted from Zed GPUI's input example (fc9258b), by Zed Industries and contributors.
// https://github.com/zed-industries/zed/blob/fc9258b4632544c0819953c59e2c31b9e92ea362/crates/gpui/examples/input.rs
// Changes: bounded single-line input, accessibility, scoped cross-platform bindings,
// dark styling, and corrected composition/point offsets. License: ../../../licenses/GPUI-APACHE.txt.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, rgb, size,
};
use unicode_segmentation::*;
mod history;
use history::{EditKind, History, Snapshot};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
    ]
);

pub const FIELD_HEIGHT: f32 = 40.0;
pub const FIELD_PADDING: f32 = 12.0;
pub const FIELD_TEXT_SIZE: f32 = 14.0;
pub const FIELD_LINE_HEIGHT: f32 = 20.0;
/// The ring around the focused field: its width and how much of the focus color it takes.
const FOCUS_RING_WIDTH: f32 = 2.0;
const FOCUS_RING: f32 = 0.25;
type ValueObserver = Box<dyn Fn(&str)>;

pub struct TextInput {
    compact_height: bool,
    max_bytes: usize,
    truncated: bool,
    value_observer: Option<ValueObserver>,
    observe_value: bool,
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    label: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    history: History,
    edit_kind: Option<EditKind>,
    composition_start: Option<Snapshot>,
    focus_subscriptions: Option<[gpui::Subscription; 2]>,
    /// Rewrites the value when the field loses focus (memory fields round to a step).
    normalizer: Option<fn(&str) -> Option<String>>,
    /// How much of the focus ring shows.
    ring: crate::ui::motion::Level,
}

impl TextInput {
    pub fn new(
        placeholder: impl Into<SharedString>,
        max_bytes: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder.into();
        Self {
            compact_height: false,
            max_bytes,
            truncated: false,
            value_observer: None,
            observe_value: true,
            focus_handle: cx.focus_handle().tab_stop(true),
            content: "".into(),
            label: placeholder.clone(),
            placeholder,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            history: History::default(),
            edit_kind: None,
            composition_start: None,
            focus_subscriptions: None,
            normalizer: None,
            ring: Default::default(),
        }
    }
    /// When the field loses focus, `normalize` may replace what was typed.
    pub fn set_normalizer(&mut self, normalize: fn(&str) -> Option<String>) {
        self.normalizer = Some(normalize);
    }

    pub fn value(&self) -> String {
        self.content.to_string()
    }
    pub fn compact(mut self) -> Self {
        self.compact_height = true;
        self
    }
    pub fn was_truncated(&self) -> bool {
        self.truncated
    }
    pub fn observe_value(&mut self, observer: impl Fn(&str) + 'static) {
        self.value_observer = Some(Box::new(observer));
        self.value_changed();
    }
    pub fn enable_value_observer(&mut self, enabled: bool) {
        self.observe_value = enabled;
        self.value_changed();
    }
    fn value_changed(&self) {
        if let Some(observer) = &self.value_observer {
            observer(if self.observe_value {
                self.content.as_str()
            } else {
                ""
            });
        }
    }
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn set_placeholder(&mut self, value: String, cx: &mut Context<Self>) {
        self.placeholder = value.into();
        cx.notify();
    }

    pub fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.history.clear();
        self.composition_start = None;
        self.edit_kind = None;
        self.truncated = value.len() > self.max_bytes || value.chars().any(char::is_control);
        let mut end = value.len().min(self.max_bytes);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        self.content = value[..end]
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>()
            .into();
        self.selected_range = self.content.len()..self.content.len();
        self.marked_range = None;
        self.selection_reversed = false;
        self.value_changed();
        cx.notify();
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            prev..self.cursor_offset()
        } else {
            self.selected_range.clone()
        };
        self.edit_kind = Some(EditKind::Backspace);
        self.replace_text_in_range(Some(self.range_to_utf16(&range)), "", window, cx)
    }

    /// Ctrl+Backspace: the selection, or back to the start of the previous word.
    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = if self.selected_range.is_empty() {
            let start = self.previous_word_boundary(self.cursor_offset());
            if start == self.cursor_offset() {
                window.play_system_bell();
                return;
            }
            start..self.cursor_offset()
        } else {
            self.selected_range.clone()
        };
        self.edit_kind = Some(EditKind::Backspace);
        self.replace_text_in_range(Some(self.range_to_utf16(&range)), "", window, cx)
    }
    /// Ctrl+Delete: the selection, or the next word and the spaces after it.
    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = if self.selected_range.is_empty() {
            let end = self.next_word_boundary(self.cursor_offset());
            if end == self.cursor_offset() {
                window.play_system_bell();
                return;
            }
            self.cursor_offset()..end
        } else {
            self.selected_range.clone()
        };
        self.edit_kind = Some(EditKind::Delete);
        self.replace_text_in_range(Some(self.range_to_utf16(&range)), "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.cursor_offset()..next
        } else {
            self.selected_range.clone()
        };
        self.edit_kind = Some(EditKind::Delete);
        self.replace_text_in_range(Some(self.range_to_utf16(&range)), "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.history.break_group();
        self.is_selecting = true;

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting && self.focus_handle.is_focused(window) {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit_kind = Some(EditKind::Atomic);
            self.replace_text_in_range(None, &text.replace("\n", " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.history.break_group();
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.edit_kind = Some(EditKind::Atomic);
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.history.break_group();
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        line.closest_index_for_x(position.x - bounds.left())
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.history.break_group();
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selection: self.selected_range.clone(),
            reversed: self.selection_reversed,
            truncated: self.truncated,
        }
    }
    fn restore(&mut self, state: Snapshot, cx: &mut Context<Self>) {
        self.content = state.content;
        self.selected_range = state.selection;
        self.selection_reversed = state.reversed;
        self.truncated = state.truncated;
        self.marked_range = None;
        self.composition_start = None;
        self.edit_kind = None;
        self.is_selecting = false;
        self.last_layout = None;
        self.value_changed();
        cx.notify();
    }
    fn finish_composition(&mut self) {
        if let Some(before) = self.composition_start.take() {
            if before.content != self.content {
                self.history
                    .record(before, EditKind::Atomic, self.cursor_offset());
            } else {
                self.history.break_group();
            }
        }
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition();
        self.marked_range = None;
        if let Some(state) = self.history.undo(self.snapshot()) {
            self.restore(state, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition();
        self.marked_range = None;
        if let Some(state) = self.history.redo(self.snapshot()) {
            self.restore(state, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        byte_offset(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    /// Start of the word before `offset`, skipping the spaces right before it.
    fn previous_word_boundary(&self, offset: usize) -> usize {
        let before = self.content[..offset].trim_end();
        before
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(0, |(index, c)| index + c.len_utf8())
    }
    /// End of the word after `offset` plus the spaces that follow it (as Windows does).
    fn next_word_boundary(&self, offset: usize) -> usize {
        let after = &self.content[offset..];
        let word = after.find(char::is_whitespace).unwrap_or(after.len());
        let spaces = after[word..].len() - after[word..].trim_start().len();
        offset + word + spaces
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition();
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let requested_kind = self.edit_kind.take();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = new_text.replace(['\n', '\r'], " ");
        if self.content.len() - range.len() + new_text.len() > self.max_bytes {
            return;
        }
        let composing = self.composition_start.is_some();
        let before = self
            .composition_start
            .take()
            .unwrap_or_else(|| self.snapshot());
        let kind = if composing {
            EditKind::Atomic
        } else {
            requested_kind.unwrap_or_else(|| {
                if new_text.graphemes(true).count() == 1 {
                    EditKind::Typing
                } else {
                    EditKind::Atomic
                }
            })
        };
        self.content =
            (self.content[0..range.start].to_owned() + &new_text + &self.content[range.end..])
                .into();
        self.truncated = false;
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        if before.content != self.content {
            self.history.record(before, kind, self.cursor_offset());
        }
        self.value_changed();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = new_text.replace(['\n', '\r'], " ");
        if self.content.len() - range.len() + new_text.len() > self.max_bytes {
            return;
        }
        if self.composition_start.is_none() {
            self.history.break_group();
            self.composition_start = Some(self.snapshot());
        }
        self.content =
            (self.content[0..range.start].to_owned() + &new_text + &self.content[range.end..])
                .into();
        self.truncated = false;
        self.value_changed();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|selection| composition_selection(&new_text, selection, range.start))
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;

        assert_eq!(last_layout.text, self.content);
        let utf8_index = last_layout.index_for_x(line_point.x)?;
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let active = window.is_window_active() && input.focus_handle.is_focused(window);
        let cursor = input.cursor_offset();
        let style = window.text_style();
        let palette = crate::theme::palette(cx);

        let (display_text, text_color) = if content.is_empty() {
            (
                crate::i18n::text(cx, &input.placeholder),
                rgb(palette.muted).into(),
            )
        } else {
            (content, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref() {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_pos = line.x_for_index(cursor);
        let (selection, cursor) = if !active {
            (None, None)
        } else if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_pos, bounds.top()),
                        size(px(2.), bounds.bottom() - bounds.top()),
                    ),
                    rgb(palette.focus),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    rgb(palette.selection),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection)
        }
        let line = prepaint.line.take().unwrap();
        line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .unwrap();

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::palette(cx);
        if self.focus_subscriptions.is_none() {
            self.focus_subscriptions = Some([
                cx.on_focus(&self.focus_handle, window, |_, _, cx| cx.notify()),
                cx.on_blur(&self.focus_handle, window, |this, _, cx| {
                    this.is_selecting = false;
                    this.history.break_group();
                    if let Some(normalize) = this.normalizer
                        && let Some(value) = normalize(&this.content)
                        && value != this.content.as_ref()
                    {
                        this.set_value(&value, cx);
                    }
                    cx.notify();
                }),
            ]);
        }
        // The ring grows out of the edge with the focus and sinks back into it.
        let focused = self.focus_handle.is_focused(window);
        let shown = self.ring.follow(focused, window, cx);
        let toward = |from: u32, amount: f32| {
            crate::ui::motion::mix(rgb(from), rgb(palette.focus), amount * shown)
        };
        // A scrolled panel brings it into view when the keyboard reaches it.
        crate::ui::zone::revealable(div())
            .flex()
            .id("text-input")
            .role(Role::TextInput)
            .aria_label(crate::i18n::text(cx, &self.label))
            .aria_value(self.content.clone())
            .tab_index(0)
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .bg(rgb(palette.elevated))
            .text_color(rgb(palette.text))
            .rounded_none()
            .border_1()
            .border_color(toward(palette.border, 1.))
            .when(shown > 0., |field| {
                field.shadow(vec![gpui::BoxShadow {
                    color: toward(palette.background, FOCUS_RING).into(),
                    offset: Default::default(),
                    blur_radius: px(0.),
                    spread_radius: px(FOCUS_RING_WIDTH * shown),
                    inset: false,
                }])
            })
            .h(px(if self.compact_height {
                crate::ui::button::COMPACT_HEIGHT
            } else {
                FIELD_HEIGHT
            }))
            .w_full()
            .items_center()
            .px(px(FIELD_PADDING))
            .line_height(crate::ui::typography::text(FIELD_LINE_HEIGHT))
            .text_size(crate::ui::typography::text(FIELD_TEXT_SIZE))
            .child(
                div()
                    .h(crate::ui::typography::text(FIELD_LINE_HEIGHT))
                    .w_full()
                    .overflow_hidden()
                    .child(TextElement { input: cx.entity() }),
            )
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub fn init(cx: &mut App) {
    let bindings = [
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        crate::shortcuts::fixed("secondary-backspace", DeleteWordLeft, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-delete", DeleteWordRight, Some("TextInput"), cx),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        crate::shortcuts::fixed("secondary-a", SelectAll, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-v", Paste, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-c", Copy, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-x", Cut, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-z", Undo, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-y", Redo, Some("TextInput"), cx),
        crate::shortcuts::fixed("secondary-shift-z", Redo, Some("TextInput"), cx),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, Some("TextInput")),
    ];
    cx.bind_keys(bindings);
}

// IME selection offsets refer to the newly composed text, not the whole field.
fn byte_offset(text: &str, offset_utf16: usize) -> usize {
    let mut utf16_count = 0;
    for (offset, ch) in text.char_indices() {
        if utf16_count >= offset_utf16 {
            return offset;
        }
        utf16_count += ch.len_utf16();
    }
    text.len()
}

fn composition_selection(text: &str, selection: &Range<usize>, base: usize) -> Range<usize> {
    base + byte_offset(text, selection.start)..base + byte_offset(text, selection.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fields {
        first: Entity<TextInput>,
        second: Entity<TextInput>,
    }
    impl Render for Fields {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.first.clone())
                .child(self.second.clone())
        }
    }
    fn setup(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::WindowHandle<Fields>,
        Entity<TextInput>,
        Entity<TextInput>,
        tempfile::TempDir,
    ) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(temp.path()));
            init(cx);
        });
        let view = cx.open_window(size(px(420.), px(240.)), |_, cx| Fields {
            first: cx.new(|cx| TextInput::new("First", 64, cx)),
            second: cx.new(|cx| TextInput::new("Second", 64, cx)),
        });
        let (first, second) = view
            .read_with(cx, |fields, _| {
                (fields.first.clone(), fields.second.clone())
            })
            .unwrap();
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            first.read(cx).focus_handle.clone().focus(window, cx);
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        (view, first, second, temp)
    }
    fn shortcut(cx: &mut gpui::TestAppContext, view: gpui::WindowHandle<Fields>, key: &str) {
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        cx.simulate_keystrokes(view.into(), &format!("{modifier}-{key}"));
    }
    #[gpui::test]
    fn ctrl_backspace_and_ctrl_delete_remove_whole_words_and_undo_restores_them(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, first, _, _temp) = setup(cx);
        let value = |cx: &mut gpui::TestAppContext| first.read_with(cx, |input, _| input.value());
        cx.simulate_input(view.into(), "bare bones pack  ");
        cx.run_until_parked();
        shortcut(cx, view, "backspace");
        assert_eq!(value(cx), "bare bones ");
        shortcut(cx, view, "backspace");
        assert_eq!(value(cx), "bare ");
        // Consecutive deletions undo together, like consecutive typing.
        shortcut(cx, view, "z");
        assert_eq!(value(cx), "bare bones pack  ");
        cx.simulate_keystrokes(view.into(), "home");
        shortcut(cx, view, "delete");
        assert_eq!(value(cx), "bones pack  ");
        shortcut(cx, view, "delete");
        shortcut(cx, view, "delete");
        assert_eq!(value(cx), "");
        // A selection is removed as a whole, like a plain Backspace.
        cx.simulate_input(view.into(), "sodium extra");
        cx.simulate_keystrokes(view.into(), "shift-left shift-left");
        shortcut(cx, view, "backspace");
        assert_eq!(value(cx), "sodium ext");
    }
    #[gpui::test]
    fn keyboard_undo_redo_paste_limits_observers_and_other_fields_are_independent(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, first, second, _temp) = setup(cx);
        let observed = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let sink = observed.clone();
        first.update(cx, |input, _| {
            input.observe_value(move |value| *sink.borrow_mut() = value.to_owned())
        });
        cx.simulate_input(view.into(), "abc");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "abc");
        shortcut(cx, view, "z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "");
        assert_eq!(observed.borrow().as_str(), "");
        shortcut(cx, view, "y");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "abc");
        shortcut(cx, view, "a");
        cx.simulate_input(view.into(), "hex");
        shortcut(cx, view, "z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "abc");
        shortcut(cx, view, "a");
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("ñ😀".into())));
        shortcut(cx, view, "v");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "ñ😀");
        shortcut(cx, view, "z");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "abc");
            assert_eq!(input.selected_range, 0..3);
        });
        shortcut(cx, view, "shift-z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "ñ😀");
        shortcut(cx, view, "a");
        shortcut(cx, view, "x");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "");
        shortcut(cx, view, "z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "ñ😀");
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("x".repeat(65))));
        shortcut(cx, view, "v");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "ñ😀");
        shortcut(cx, view, "z");
        cx.simulate_input(view.into(), "new");
        shortcut(cx, view, "y");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "new");
        cx.update_window(view.into(), |_, window, cx| {
            second.read(cx).focus_handle.clone().focus(window, cx)
        })
        .unwrap();
        cx.simulate_input(view.into(), "other");
        shortcut(cx, view, "z");
        assert_eq!(second.read_with(cx, |input, _| input.value()), "");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "new");
        first.update(cx, |input, cx| input.set_value("baseline", cx));
        cx.update_window(view.into(), |_, window, cx| {
            first.read(cx).focus_handle.clone().focus(window, cx)
        })
        .unwrap();
        shortcut(cx, view, "z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "baseline");
        first.update(cx, |input, cx| input.set_value(&"x".repeat(70), cx));
        shortcut(cx, view, "a");
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("ok".into())));
        shortcut(cx, view, "v");
        shortcut(cx, view, "z");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "x".repeat(64));
            assert!(input.was_truncated());
        });
        shortcut(cx, view, "y");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "ok");
            assert!(!input.was_truncated());
        });
    }
    #[gpui::test]
    fn unicode_deletion_and_ime_composition_are_single_transactions_with_restored_carets(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, first, _, _temp) = setup(cx);
        first.update(cx, |input, cx| input.set_value("a😀ñ", cx));
        cx.simulate_keystrokes(view.into(), "backspace backspace");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "a");
        shortcut(cx, view, "z");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "a😀ñ");
            assert_eq!(input.selected_range, 7..7);
        });
        cx.simulate_keystrokes(view.into(), "home delete delete");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "ñ");
        shortcut(cx, view, "z");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "a😀ñ");
            assert_eq!(input.selected_range, 0..0);
        });
        first.update(cx, |input, cx| input.set_value("abcd", cx));
        cx.simulate_keystrokes(view.into(), "shift-left shift-left");
        cx.update_window(view.into(), |_, window, cx| {
            first.update(cx, |input, cx| {
                input.replace_text_in_range(None, "ñ", window, cx)
            })
        })
        .unwrap();
        shortcut(cx, view, "z");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "abcd");
            assert_eq!(input.selected_range, 2..4);
            assert!(input.selection_reversed);
        });
        first.update(cx, |input, cx| input.set_value("prefix", cx));
        cx.update_window(view.into(), |_, window, cx| {
            first.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "n", None, window, cx);
                input.replace_and_mark_text_in_range(None, "ñ😀", Some(0..3), window, cx);
                input.replace_text_in_range(None, "ñ😀", window, cx);
            })
        })
        .unwrap();
        assert_eq!(first.read_with(cx, |input, _| input.value()), "prefixñ😀");
        shortcut(cx, view, "z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "prefix");
        shortcut(cx, view, "y");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "prefixñ😀");
        first.update(cx, |input, cx| input.set_value("base", cx));
        cx.update_window(view.into(), |_, window, cx| {
            first.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "x", None, window, cx);
                input.replace_and_mark_text_in_range(None, "", None, window, cx);
                input.unmark_text(window, cx);
            })
        })
        .unwrap();
        shortcut(cx, view, "z");
        assert_eq!(first.read_with(cx, |input, _| input.value()), "base");
        cx.update_window(view.into(), |_, window, cx| {
            first.update(cx, |input, cx| {
                input.selected_range = 0..input.content.len();
                input.replace_and_mark_text_in_range(None, "base", None, window, cx);
            })
        })
        .unwrap();
        shortcut(cx, view, "z");
        first.read_with(cx, |input, _| {
            assert_eq!(input.value(), "base");
            assert!(!input.is_composing());
        });
    }
    #[gpui::test]
    fn only_the_focused_input_prepaints_a_selection_and_blur_stops_dragging(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, first, second, _temp) = setup(cx);
        for input in [&first, &second] {
            input.update(cx, |input, cx| {
                input.set_value("selected", cx);
                input.selected_range = 0..input.content.len();
                cx.notify();
            });
        }
        first.update(cx, |input, _| input.is_selecting = true);
        cx.update_window(view.into(), |_, window, cx| {
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(20.)));
            assert!(
                TextElement {
                    input: first.clone()
                }
                .prepaint(None, None, bounds, &mut (), window, cx)
                .selection
                .is_some()
            );
            assert!(
                TextElement {
                    input: second.clone()
                }
                .prepaint(None, None, bounds, &mut (), window, cx)
                .selection
                .is_none()
            );
            second.read(cx).focus_handle.clone().focus(window, cx);
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| {
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(20.)));
            assert!(
                TextElement {
                    input: first.clone()
                }
                .prepaint(None, None, bounds, &mut (), window, cx)
                .selection
                .is_none()
            );
            assert!(
                TextElement {
                    input: second.clone()
                }
                .prepaint(None, None, bounds, &mut (), window, cx)
                .selection
                .is_some()
            );
        })
        .unwrap();
        first.read_with(cx, |input, _| {
            assert!(!input.is_selecting);
            assert_eq!(input.selected_range, 0..8);
        });
        gpui::VisualTestContext::from_window(view.into(), cx).deactivate_window();
        cx.update_window(view.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(20.)));
            assert!(
                TextElement {
                    input: second.clone()
                }
                .prepaint(None, None, bounds, &mut (), window, cx)
                .selection
                .is_none()
            );
        })
        .unwrap();
    }

    #[test]
    fn composition_selection_uses_inserted_unicode_text() {
        // An ASCII prefix followed by composition containing multibyte characters.
        let text = "añ😀";
        let selected = composition_selection(text, &(1..4), 6);
        assert_eq!(selected, 7..13);
        assert_eq!(&format!("prefix{text}")[selected], "ñ😀");
        assert_eq!(byte_offset(text, 99), text.len());
    }
}
