//! Text of a pack made for another Minecraft version: a short note under its
//! name in the list and the explanation in the detail panel.
use crate::i18n::localized_format;
use noxmera_core::{content::ContentKind, mods::packs::PackIssue};

/// Short on purpose: the name column is narrow, and the rest is in the tooltip.
pub(super) fn note(issue: &PackIssue, cx: &gpui::App) -> String {
    match (issue.hidden, issue.made_for.as_str()) {
        (true, "") => localized_format!(cx, "Not shown in game", "No sale en el juego"),
        (true, made_for) => localized_format!(
            cx,
            "Not shown in game | {}",
            "No sale en el juego | {}",
            made_for
        ),
        (false, "") => localized_format!(cx, "For another version", "Para otra versión"),
        (false, made_for) => {
            localized_format!(cx, "For Minecraft {}", "Para Minecraft {}", made_for)
        }
    }
}

pub(super) fn explanation(issue: &PackIssue, kind: ContentKind, cx: &gpui::App) -> String {
    let target = if issue.made_for.is_empty() {
        localized_format!(
            cx,
            "This pack does not say it works with Minecraft {}.",
            "Este pack no indica que sirva para Minecraft {}.",
            issue.minecraft
        )
    } else {
        localized_format!(
            cx,
            "This pack is for Minecraft {}, and the instance uses {}.",
            "Este pack es para Minecraft {} y la instancia usa {}.",
            issue.made_for,
            issue.minecraft
        )
    };
    let effect = if issue.hidden {
        localized_format!(
            cx,
            "The game will not show it in its list: download the version for {}.",
            "El juego no lo mostrará en su lista: descarga la versión para {}.",
            issue.minecraft
        )
    } else if kind == ContentKind::DataPack {
        localized_format!(
            cx,
            "The game marks it as incompatible and it may not work.",
            "El juego lo marca como incompatible y puede no funcionar."
        )
    } else {
        localized_format!(
            cx,
            "The game lets you use it, marked as incompatible, and it may look wrong.",
            "El juego deja usarlo, marcado como incompatible, y puede verse mal."
        )
    };
    format!("{target} {effect}")
}
