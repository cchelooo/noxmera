//! The one confirmation every "Delete" in the launcher uses: the system
//! dialog, saying the items go to the Recycle Bin (see `noxmera_core::trash`).
use gpui::{App, PromptLevel, Window};

/// Answer index of the "Delete" button.
pub(crate) const DELETE: usize = 1;

/// Asks to delete `count` items (or the one named `name`). Resolves to
/// `Ok(DELETE)` when the user confirms.
pub(crate) fn confirm(
    window: &mut Window,
    name: Option<&str>,
    count: usize,
    cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {
    let title = match name {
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
    };
    let detail = crate::i18n::localized_format!(
        cx,
        "They will be moved to the Recycle Bin.",
        "Se moverán a la papelera de reciclaje."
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
