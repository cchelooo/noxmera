//! The three options every Sync window shares: inherit in new instances, apply to the
//! existing ones, and live Sync (core: `noxmera_core::live_sync`), each with a hover
//! description.
use super::*;
use noxmera_core::{live_sync::Settings, sync_transfer::Component};

/// What "Apply to new instances" means, shown on hover.
pub fn new_hint(cx: &gpui::App) -> String {
    crate::i18n::text(
        cx,
        "Instances you create, install or import from now on start with these settings. Running the game later never resets them.",
    )
    .to_string()
}
/// What "Apply to already created instances" means, shown on hover.
pub fn existing_hint(cx: &gpui::App) -> String {
    crate::i18n::text(
        cx,
        "On Save, writes these settings into every instance you already have, except those that are running. Settings a version or mod lacks are skipped.",
    )
    .to_string()
}
/// A checkbox with its description after resting the cursor on it.
pub fn hinted(element: gpui::Stateful<gpui::Div>, hint: String) -> gpui::Stateful<gpui::Div> {
    element
        .tooltip(crate::ui::tooltip::description(hint))
        .tooltip_show_delay(crate::ui::tooltip::DELAY)
}

/// "Sync changes made in the game" for one component, saved as soon as it changes.
pub struct LiveToggle {
    paths: LauncherPaths,
    component: Component,
    on: bool,
    error: Option<String>,
    saving: Option<Task<()>>,
}
impl LiveToggle {
    pub fn new(paths: LauncherPaths, component: Component) -> Self {
        let on = Settings::load(&paths)
            .map(|s| s.components.contains(&component))
            .unwrap_or(false);
        Self {
            paths,
            component,
            on,
            error: None,
            saving: None,
        }
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.on ^= true;
        let (paths, component, on) = (self.paths.clone(), self.component, self.on);
        // Read again: another window may have changed another component meanwhile.
        let task = cx.background_executor().spawn(async move {
            let mut settings = Settings::load(&paths)?;
            if on {
                settings.components.insert(component);
            } else {
                settings.components.remove(&component);
            }
            settings.save(&paths)
        });
        self.saving = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.error = result.err().map(|e| crate::i18n::message(cx, &e));
                cx.notify();
            });
        }));
        cx.notify();
    }
}
impl Render for LiveToggle {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let hint = crate::i18n::text(
            cx,
            "When Minecraft closes, the settings you changed inside the game are saved to this profile and reach your other instances before their next launch. Nothing is written into an instance that is running.",
        )
        .to_string();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(hinted(
                checkbox(
                    "live-sync",
                    crate::i18n::text(cx, "Sync changes made in the game"),
                    self.on,
                    false,
                    |this, _, cx| this.toggle(cx),
                    cx,
                ),
                hint,
            ))
            .children(self.error.clone().map(|e| {
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(palette.muted))
                    .child(e)
            }))
    }
}
/// The live Sync component of a recipe viewer window.
pub fn recipe(component: noxmera_core::recipe_settings::Component) -> Component {
    match component {
        noxmera_core::recipe_settings::Component::Jei => Component::Jei,
        noxmera_core::recipe_settings::Component::Rei => Component::Rei,
        noxmera_core::recipe_settings::Component::Emi => Component::Emi,
    }
}
/// The three options in two columns: inheritance and existing instances side by side, live
/// Sync below, so the settings list keeps its room.
pub fn options(
    new: impl IntoElement,
    existing: impl IntoElement,
    live: Entity<LiveToggle>,
) -> gpui::Div {
    let cell = || div().flex_1().min_w_0();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .gap_3()
                .child(cell().child(new))
                .child(cell().child(existing)),
        )
        .child(div().flex().gap_3().child(cell().child(live)).child(cell()))
}
