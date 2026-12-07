//! What the library's Global panel knows about linked copies, for every place that
//! launches (cards, Recents, menus, shortcuts and the editor, whose own panel only
//! sees its instance). Only the first check after opening Noxmera makes linked copies
//! wait; later checks just move the update dot.
use std::collections::HashSet;
use std::time::Duration;

/// The opening check gives up after this long (no internet, slow service): linked
/// copies then launch with their local version.
pub(crate) const OPENING_LIMIT: Duration = Duration::from_secs(8);

#[derive(Default, PartialEq)]
pub(crate) struct LaunchGate {
    checking: bool,
    linked: HashSet<String>,
    pending: HashSet<String>,
}
impl gpui::Global for LaunchGate {}

/// Stores the panel's view; an unchanged view leaves observers alone.
pub(crate) fn publish(
    checking: bool,
    linked: HashSet<String>,
    pending: HashSet<String>,
    cx: &mut gpui::App,
) {
    let next = LaunchGate {
        checking,
        linked,
        pending,
    };
    if cx.try_global::<LaunchGate>() != Some(&next) {
        cx.set_global(next);
    }
}

/// A linked copy waits while the opening check runs.
pub(crate) fn waiting(name: &str, cx: &gpui::App) -> bool {
    cx.try_global::<LaunchGate>()
        .is_some_and(|gate| gate.checking && gate.linked.contains(name))
}

/// The library footer says so while any linked copy waits.
pub(crate) fn checking(cx: &gpui::App) -> bool {
    cx.try_global::<LaunchGate>()
        .is_some_and(|gate| gate.checking && !gate.linked.is_empty())
}

/// Launching this copy installs a newer Global revision first.
pub(crate) fn needs_update(name: &str, cx: &gpui::App) -> bool {
    cx.try_global::<LaunchGate>()
        .is_some_and(|gate| gate.pending.contains(name))
}

/// The launch button and menu entry: "Update & launch" when a revision waits.
pub(crate) fn launch_label(name: &str, cx: &gpui::App) -> &'static str {
    if needs_update(name, cx) {
        "Actualizar y lanzar"
    } else {
        "Lanzar"
    }
}
