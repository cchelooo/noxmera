//! Before importing from another launcher with Defender active: explain why it
//! is slow and guide the user to exclude Noxmera.exe themselves (we only open
//! Windows Security and copy the path; security settings stay theirs).
use super::{ImportPanel, ImportView};
use crate::{
    i18n::localized_format,
    theme,
    ui::button::{accent_button, button, checkbox},
};
use gpui::{ClipboardItem, Context, div, prelude::*, px, rgb};
use std::time::Duration;

/// "Open Windows Security" waits this long so the steps are read first.
pub(super) const READ_DELAY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Status {
    /// The background check has not finished (imports never wait for it).
    #[default]
    Unknown,
    Active,
    Inactive,
}

#[derive(Default)]
pub(super) struct Hint {
    pub(super) status: Status,
    /// Answered in this session ("Import anyway" or the guide): don't ask again.
    pub(super) answered: bool,
    pub(super) dialog: Option<Dialog>,
    pub(super) leaving: crate::ui::closing::Closing<Dialog>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// Why it is slow: "Import anyway" or "Speed it up".
    Intro,
    /// The steps, before opening anything; the button unlocks after `READ_DELAY`.
    Steps { ready: bool },
    /// Windows Security was opened and the path copied: only "Done" is left.
    Opened,
}

#[derive(Clone)]
pub(super) struct Dialog {
    pub(super) stage: Stage,
    pub(super) hide: bool,
}

impl ImportPanel {
    /// Check Defender off the UI thread once per panel.
    pub(super) fn detect_defender(&mut self, cx: &mut Context<Self>) {
        let check = cx
            .background_executor()
            .spawn(async { crate::defender::realtime_active() });
        cx.spawn(async move |this, cx| {
            let active = check.await;
            let _ = this.update(cx, |this, _| {
                this.defender.status = if active {
                    Status::Active
                } else {
                    Status::Inactive
                };
            });
        })
        .detach();
    }

    /// Whether `start` should show the hint first instead of copying.
    pub(super) fn needs_defender_hint(&self, cx: &gpui::App) -> bool {
        matches!(self.view, Some(ImportView::Launcher(_)))
            && self.defender.status == Status::Active
            && !self.defender.answered
            && cx
                .try_global::<crate::settings::Preferences>()
                .is_some_and(|prefs| prefs.0.warn_defender_import)
    }

    fn exclusion_target() -> String {
        std::env::current_exe()
            .map(|path| crate::ui::path_display::display(&path))
            .unwrap_or_else(|_| "Noxmera.exe".into())
    }

    /// "Speed it up": show the steps and unlock the button after a short read.
    pub(super) fn show_defender_steps(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.defender.dialog else {
            return;
        };
        dialog.stage = Stage::Steps { ready: false };
        let timer = cx.background_executor().timer(READ_DELAY);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = &mut this.defender.dialog
                    && dialog.stage == (Stage::Steps { ready: false })
                {
                    dialog.stage = Stage::Steps { ready: true };
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_windows_security(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.defender.dialog else {
            return;
        };
        if dialog.stage != (Stage::Steps { ready: true }) {
            return;
        }
        dialog.stage = Stage::Opened;
        cx.write_to_clipboard(ClipboardItem::new_string(Self::exclusion_target()));
        cx.open_url(crate::defender::EXCLUSIONS_URI);
        cx.notify();
    }

    /// Close the hint and import. After opening Windows Security, or with
    /// "Don't show again", the preference is saved so it never appears again.
    pub(super) fn finish_defender_hint(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.defender.dialog.take() else {
            return;
        };
        self.defender.answered = true;
        if dialog.stage == Stage::Opened || dialog.hide {
            self.save_defender_preference(cx);
        }
        self.start(cx);
    }

    fn save_defender_preference(&mut self, cx: &mut Context<Self>) {
        if let Some(prefs) = cx.try_global::<crate::settings::Preferences>() {
            let mut prefs = prefs.clone();
            prefs.0.warn_defender_import = false;
            cx.set_global(prefs);
        }
        let root = self.store.paths().root().to_owned();
        cx.background_executor()
            .spawn(async move {
                let result = noxmera_core::launcher_settings::LauncherSettings::load(&root)
                    .and_then(|mut settings| {
                        settings.warn_defender_import = false;
                        settings.save(&root)
                    });
                if let Err(error) = result {
                    log::warn!("Could not save the Defender hint preference: {error}");
                }
            })
            .detach();
    }

    pub(super) fn render_defender_hint(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let dialog = self.defender.dialog.as_ref()?;
        let p = theme::palette(cx);
        let mut panel = div()
            .id("defender-hint")
            .max_w(px(520.))
            .w_full()
            .p_4()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.border))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(crate::ui::typography::lg())
                    .child(localized_format!(
                        cx,
                        "Microsoft Defender will slow down this import",
                        "Microsoft Defender hará lenta esta importación"
                    )),
            );
        let actions = div().flex().justify_end().gap_2();
        if dialog.stage == Stage::Intro {
            return Some(self.defender_overlay(
                panel
                    .child(div().text_size(crate::ui::typography::sm()).child(localized_format!(
                        cx,
                        "Defender scans every file Noxmera copies, and an instance can have thousands. In our tests it made importing up to 7 times slower.",
                        "Defender revisa cada archivo que copia Noxmera, y una instancia puede tener miles. En nuestras pruebas la importación tardó hasta 7 veces más."
                    )))
                    .child(div().text_size(crate::ui::typography::sm()).child(localized_format!(
                        cx,
                        "You can exclude Noxmera.exe in Windows Security. Defender keeps scanning your mods when Minecraft opens them.",
                        "Puedes excluir Noxmera.exe en Seguridad de Windows. Defender sigue revisando tus mods cuando Minecraft los abre."
                    )))
                    .child(
                        checkbox(
                            "defender-hint-hide",
                            localized_format!(cx, "Don't show again", "No volver a mostrar"),
                            dialog.hide,
                            false,
                            |this: &mut Self, _, cx| {
                                if let Some(dialog) = &mut this.defender.dialog {
                                    dialog.hide = !dialog.hide;
                                }
                                cx.notify();
                            },
                            cx,
                        )
                        .debug_selector(|| "defender-hint-hide".into()),
                    )
                    .child(
                        actions
                            .child(
                                button(
                                    "defender-hint-skip",
                                    localized_format!(cx, "Import anyway", "Importar igual"),
                                    false,
                                    |this: &mut Self, _, cx| this.finish_defender_hint(cx),
                                    cx,
                                )
                                .debug_selector(|| "defender-hint-skip".into()),
                            )
                            .child(
                                accent_button(
                                    "defender-hint-guide",
                                    localized_format!(cx, "Speed it up", "Acelerar"),
                                    false,
                                    |this: &mut Self, _, cx| this.show_defender_steps(cx),
                                    cx,
                                )
                                .debug_selector(|| "defender-hint-guide".into()),
                            ),
                    ),
                cx,
            ));
        }
        let step = |number: usize, text: String| {
            div()
                .flex()
                .gap_2()
                .text_size(crate::ui::typography::sm())
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(p.muted))
                        .child(format!("{number}.")),
                )
                .child(div().min_w_0().child(text))
        };
        let opened = dialog.stage == Stage::Opened;
        panel = panel
            .child(div().text_size(crate::ui::typography::sm()).child(if opened {
                localized_format!(
                    cx,
                    "Windows Security is open on Exclusions, and the path to Noxmera.exe is copied.",
                    "Se abrió Seguridad de Windows en Exclusiones y la ruta de Noxmera.exe ya está copiada."
                )
            } else {
                localized_format!(
                    cx,
                    "The button below opens Windows Security on Exclusions and copies the path to Noxmera.exe. Then:",
                    "El botón de abajo abre Seguridad de Windows en Exclusiones y copia la ruta de Noxmera.exe. Después:"
                )
            }))
            .child(step(
                1,
                localized_format!(
                    cx,
                    "Click “Add an exclusion” and accept the Windows prompt.",
                    "Pulsa «Agregar una exclusión» y acepta el aviso de Windows."
                ),
            ))
            .child(step(
                2,
                localized_format!(cx, "Choose “Process”.", "Elige «Proceso»."),
            ))
            .child(step(
                3,
                localized_format!(
                    cx,
                    "Paste with Ctrl+V and click “Add”.",
                    "Pega con Ctrl+V y pulsa «Agregar»."
                ),
            ))
            .child(
                div()
                    .id("defender-hint-path")
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .truncate()
                    .child(Self::exclusion_target()),
            );
        let action = if opened {
            accent_button(
                "defender-hint-done",
                localized_format!(cx, "Done", "Listo"),
                false,
                |this: &mut Self, _, cx| this.finish_defender_hint(cx),
                cx,
            )
            .debug_selector(|| "defender-hint-done".into())
        } else {
            accent_button(
                "defender-hint-open",
                localized_format!(cx, "Open Windows Security", "Abrir Seguridad de Windows"),
                dialog.stage != (Stage::Steps { ready: true }),
                |this: &mut Self, _, cx| this.open_windows_security(cx),
                cx,
            )
            .debug_selector(|| "defender-hint-open".into())
        };
        Some(self.defender_overlay(panel.child(actions.child(action)), cx))
    }

    fn defender_overlay(
        &self,
        panel: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let backdrop = crate::ui::panels::modal_blocker(|_, _, _| {}, cx)
            .child(crate::ui::panels::modal_dim(cx))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(crate::ui::motion::dialog(panel, cx));
        crate::ui::closing::untouchable(backdrop)
    }
}
