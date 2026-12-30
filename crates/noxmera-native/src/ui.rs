//! Reusable widgets and layout pieces shared by every window.

pub(crate) mod button;
/// Dialogs that fade when they close.
pub(crate) mod closing;
pub(crate) mod delete_prompt;
pub(crate) mod description;
/// Dragging files out to the Explorer, Discord or a browser.
pub(crate) mod file_drag;
pub(crate) mod flight;
/// Boxes that grow and shrink as they open and close.
pub(crate) mod fold;
pub(crate) mod glide;
pub(crate) mod input;
pub(crate) mod key_capture;
pub(crate) mod list_keys;
/// The right-click menu all lists share.
pub(crate) mod list_menu;
pub(crate) mod list_search;
pub(crate) mod memory_slider;
/// Highlights and surfaces that fade, and presses that show.
pub(crate) mod motion;
pub(crate) mod paging;
/// Panels, tabs joined to the frame, modal blocking, rows and reusable fields.
pub(crate) mod panels;
pub(crate) mod path_display;
pub(crate) mod progress;
pub(crate) mod scrollbars;
pub(crate) mod select;
/// Rows that leave and come back as a list is searched.
pub(crate) mod sift;
pub(crate) mod step_slider;
/// The box and mark of every check.
pub(crate) mod tick;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) mod titlebar;
pub(crate) mod tooltip;
pub(crate) mod typography;
/// Tab from zone to zone, arrows inside one.
pub(crate) mod zone;

/// Whether `focus` should show its keyboard ring: it has focus and the last
/// input was a key. Clicking an empty spot also focuses a zone, and that must
/// not light up its first item.
pub(crate) fn keyboard_focused(focus: &gpui::FocusHandle, window: &gpui::Window) -> bool {
    focus.is_focused(window) && window.last_input_was_keyboard()
}
