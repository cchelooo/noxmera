//! The one confirmation every "Delete" in the launcher uses: the system
//! dialog, saying the items go to the Recycle Bin (see `noxmera_core::trash`).
use gpui::{App, PromptLevel, Window};

/// Answer index of the "Delete" button.
pub(crate) const DELETE: usize = 1;

/// The question itself, for `count` items or the one named `name`.
pub(crate) fn title(name: Option<&str>, count: usize, cx: &App) -> String {
    match name {
        Some(name) => crate::i18n::localized_format!(
            cx,
            "Delete “{name}”?",
            "¿Eliminar «{name}»?",
            name = name
        ),
        None => crate::i18n::localized_format!(
            cx,
            "Delete {count} item(s)?",
            "¿Eliminar {count} elemento(s)?",
            count = count
        ),
    }
}

/// Asks to delete `count` items (or the one named `name`). Resolves to
/// `Ok(DELETE)` when the user confirms.
pub(crate) fn confirm(
    window: &mut Window,
    name: Option<&str>,
    count: usize,
    cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {
    let title = title(name, count, cx);
    let detail = crate::i18n::localized_format!(
        cx,
        "They will be moved to the {trash}.",
        "Se moverán a la {trash}.",
        trash = crate::platform::trash(cx)
    );
    window.prompt(
        PromptLevel::Warning,
        &title,
        Some(&detail),
        &[
            crate::i18n::text(cx, "Cancelar").as_ref(),
            crate::i18n::text(cx, "Eliminar").as_ref(),
        ],
        cx,
    )
}
