//! Crash assistant: after a session ends, explain in plain words why Minecraft
//! closed and offer the next step (disable the suspect mod and retry, open the
//! report). Also warns about Mojang's 429, which is not a crash.
use super::InstanceEditor;
use crate::{theme, ui::button::button};
use gpui::{Context, Role, div, prelude::*, px, rgb};
use noxmera_core::crash_analysis::{Analysis, Cause, version_range};

const MAX_ACTIONS: usize = 3;

use crate::i18n::tr;

/// The plain-language explanation of a cause.
pub(crate) fn explain(cause: &Cause, cx: &gpui::App) -> String {
    let english = crate::i18n::is_english(cx);
    match cause {
        Cause::MissingDependency {
            requester,
            dependency,
            version,
        } => {
            let range = version_range(version)
                .map(|range| format!(" {range}"))
                .unwrap_or_default();
            if english {
                format!(
                    "“{requester}” needs “{dependency}”{range}, which is not installed. Install it from Mods, or disable “{requester}”."
                )
            } else {
                format!(
                    "«{requester}» necesita «{dependency}»{range}, que no está instalado. Instálalo desde Mods o desactiva «{requester}»."
                )
            }
        }
        Cause::WrongDependency {
            requester,
            dependency,
            version,
            present,
        } => {
            let range = version_range(version)
                .map(|range| format!(" {range}"))
                .unwrap_or_default();
            if english {
                format!(
                    "“{requester}” needs “{dependency}”{range}, but {present} is installed. Update or change that mod in Mods."
                )
            } else {
                format!(
                    "«{requester}» necesita «{dependency}»{range}, pero está instalada la {present}. Actualiza o cambia ese mod en Mods."
                )
            }
        }
        Cause::Incompatible { first, second } => {
            if english {
                format!("“{first}” does not work together with “{second}”. Disable one of them.")
            } else {
                format!("«{first}» no funciona junto a «{second}». Desactiva uno de los dos.")
            }
        }
        Cause::Duplicate { id, files } => {
            let list = files.join(", ");
            if english {
                format!("The mod “{id}” is installed twice ({list}). Keep only one copy.")
            } else {
                format!("El mod «{id}» está instalado dos veces ({list}). Deja solo una copia.")
            }
        }
        Cause::Mixin { id } => {
            if english {
                format!(
                    "The mod “{id}” failed while loading. It may not match this Minecraft version or another mod."
                )
            } else {
                format!(
                    "El mod «{id}» falló al cargarse. Puede que no sea para esta versión de Minecraft o choque con otro mod."
                )
            }
        }
        Cause::JavaTooOld { required } => match required {
            Some(version) if english => format!(
                "A mod needs Java {version} or newer. Choose a newer Java in the instance settings."
            ),
            Some(version) => format!(
                "Un mod necesita Java {version} o superior. Elige un Java más nuevo en los ajustes de la instancia."
            ),
            None => tr(
                cx,
                "A mod needs a newer Java. Choose a newer Java in the instance settings.",
                "Un mod necesita un Java más nuevo. Elige uno en los ajustes de la instancia.",
            ),
        },
        Cause::OutOfMemory => tr(
            cx,
            "Minecraft ran out of memory. Give it more RAM in the instance settings.",
            "Minecraft se quedó sin memoria. Dale más RAM en los ajustes de la instancia.",
        ),
        Cause::ShutdownHang => tr(
            cx,
            "Minecraft got stuck while closing, so it ended itself after a few seconds. Your game was saved before that; a mod usually leaves something running on exit. Nothing to do unless it starts happening while you play.",
            "Minecraft se trabó al cerrarse y se cerró solo a los pocos segundos. Tu partida ya se había guardado; suele ser un mod que deja algo abierto al salir. No hace falta hacer nada, salvo que pase mientras juegas.",
        ),
        Cause::Suspected => tr(
            cx,
            "The crash report points at these mods:",
            "El informe de error señala a estos mods:",
        ),
        Cause::Unknown { description } => match description {
            Some(text) if english => {
                format!("No clear cause was found. The report says: “{text}”.")
            }
            Some(text) => format!("No se encontró una causa clara. El informe dice: «{text}»."),
            None => tr(
                cx,
                "No clear cause was found in the log.",
                "No se encontró una causa clara en el registro.",
            ),
        },
    }
}

pub(crate) fn rate_limit_notice(analysis: &Analysis, cx: &gpui::App) -> String {
    let mut text = tr(
        cx,
        "Mojang limited requests (429) during this session: your skin or joining servers may fail until you restart.",
        "Mojang limitó las consultas (429) en esta partida: tu skin o la entrada a servidores pueden fallar hasta reiniciar.",
    );
    if analysis.essential {
        text.push(' ');
        text.push_str(&tr(
            cx,
            "Essential queries Mojang on its own at startup and often causes this.",
            "Essential consulta a Mojang por su cuenta al arrancar y suele provocarlo.",
        ));
    }
    text
}

/// Files the card can disable, with the label of their button.
fn actions(analysis: &Analysis) -> Vec<(String, String)> {
    if let Some(Cause::Duplicate { files, .. }) = &analysis.cause {
        return files
            .iter()
            .take(MAX_ACTIONS)
            .map(|file| (file.clone(), file.clone()))
            .collect();
    }
    analysis
        .suspects
        .iter()
        .filter_map(|suspect| {
            let label = if suspect.name.is_empty() {
                suspect.id.clone()
            } else {
                suspect.name.clone()
            };
            suspect.file.clone().map(|file| (file, label))
        })
        .take(MAX_ACTIONS)
        .collect()
}

impl InstanceEditor {
    /// Read what the session that just ended left behind, in the background.
    pub(crate) fn analyze_exit(&mut self, failed: bool, cx: &mut Context<Self>) {
        // A card always describes the latest session only.
        self.crash = None;
        self.crash_downloads.clear();
        let Ok(directory) = self.store.directory(&self.name) else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { noxmera_core::crash_analysis::analyze(&directory, failed) });
        let store = self.store.clone();
        let name = self.name.clone();
        let runtime = self.runtime.clone();
        self.crash_task = Some(cx.spawn(async move |this, cx| {
            let analysis = work.await;
            let missing = analysis.missing.clone();
            let shown = this
                .update(cx, |this, cx| {
                    if analysis.is_empty() {
                        return false;
                    }
                    log::info!(
                        "Crash assistant: cause={} suspects={} missing={} rate_limited={}",
                        analysis
                            .cause
                            .as_ref()
                            .map_or("none", noxmera_core::crash_analysis::Cause::kind),
                        analysis.suspects.len(),
                        analysis.missing.len(),
                        analysis.mojang_rate_limited
                    );
                    this.crash_failed = analysis.failed(failed);
                    this.crash = Some(analysis);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            // GPUI tests stay offline and deterministic: no Modrinth lookup there.
            if !shown || missing.is_empty() || cfg!(test) {
                return;
            }
            // Look the missing dependencies up on Modrinth for a download offer.
            let mut request = runtime.spawn(async move {
                let instance = store.load(&name).map_err(|e| e.to_string())?.instance;
                let compatibility =
                    noxmera_core::mod_catalog::Compatibility::from_instance(&instance);
                let api = noxmera_core::mod_catalog::CatalogApi::new(store.paths());
                let mut found = Vec::new();
                for item in missing.iter().take(MAX_ACTIONS) {
                    let mods = store.directory(&name).ok().map(|d| d.join("mods"));
                    match noxmera_core::crash_analysis::find_download(
                        &api,
                        &compatibility,
                        item,
                        mods.as_deref(),
                    )
                    .await
                    {
                        Ok(Some(download)) => found.push(download),
                        Ok(None) => log::info!("Crash assistant: no catalog match for {}", item.id),
                        Err(error) => log::warn!("Crash assistant lookup failed: {error}"),
                    }
                }
                Ok::<_, String>(found)
            });
            if let Ok(Ok(found)) = (&mut request.handle).await {
                let _ = this.update(cx, |this, cx| {
                    if this.crash.is_some() {
                        this.crash_downloads = found;
                        cx.notify();
                    }
                });
            }
        }));
    }

    /// Install the found dependencies (with their own requirements) and relaunch.
    fn download_and_retry(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let choices: Vec<_> = self
            .crash_downloads
            .iter()
            .map(|download| download.choice.clone())
            .collect();
        if choices.is_empty() {
            return;
        }
        let store = self.store.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        self.busy = true;
        self.message = Some(
            if crate::i18n::is_english(cx) {
                "Downloading the missing mods…"
            } else {
                "Descargando los mods que faltan…"
            }
            .into(),
        );
        let mut request = self.runtime.spawn(async move {
            let instance = store.load(&name).map_err(|e| e.to_string())?.instance;
            let compatibility = noxmera_core::mod_catalog::Compatibility::from_instance(&instance);
            let api = noxmera_core::mod_catalog::CatalogApi::new(store.paths());
            let plan = api
                .plan(store.clone(), name, compatibility, choices)
                .await?;
            noxmera_core::mod_catalog::install(plan, store, game, std::sync::Arc::new(|_| {})).await
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "La descarga se interrumpió".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = None;
                match result {
                    Ok(count) => {
                        log::info!("Crash assistant installed {count} file(s)");
                        this.crash = None;
                        this.crash_downloads.clear();
                        this.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                        this.launch(cx);
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn disable_and_retry(&mut self, file: String, cx: &mut Context<Self>) {
        if self.busy || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let store = noxmera_core::mods::ModStore::new(self.store.clone(), self.name.clone());
        self.busy = true;
        self.message = None;
        let work = cx
            .background_executor()
            .spawn(async move { store.set_enabled(&[file], false) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.crash = None;
                        this.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                        this.launch(cx);
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn crash_card(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let analysis = self.crash.as_ref()?;
        let p = theme::palette(cx);
        let blocked = self.busy || self.launching || self.game.is_active(&self.name);
        let hang = analysis.cause == Some(Cause::ShutdownHang);
        let title = if self.crash_failed && analysis.cause.is_some() {
            tr(
                cx,
                "Minecraft closed because of an error",
                "Minecraft se cerró por un error",
            )
        } else if hang {
            tr(
                cx,
                "Minecraft took too long to close",
                "Minecraft tardó en cerrarse",
            )
        } else {
            tr(cx, "Notice from this session", "Aviso de esta partida")
        };
        let mut card = div()
            .id("crash-assistant")
            .debug_selector(|| "crash-assistant".into())
            .role(Role::Alert)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(rgb(if self.crash_failed {
                p.danger
            } else {
                p.warning
            }))
            .bg(rgb(p.panel))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::sm())
                            .child(title),
                    )
                    .child(button(
                        "crash-assistant-hide",
                        tr(cx, "Hide", "Ocultar"),
                        false,
                        |this: &mut Self, _, cx| {
                            this.crash = None;
                            cx.notify();
                        },
                        cx,
                    )),
            );
        if (self.crash_failed || hang)
            && let Some(cause) = &analysis.cause
        {
            card = card.child(
                div()
                    .id("crash-assistant-cause")
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.text))
                    .child(explain(cause, cx)),
            );
            if matches!(cause, Cause::Suspected) {
                let names = analysis
                    .suspects
                    .iter()
                    .map(|s| {
                        if s.name.is_empty() {
                            s.id.clone()
                        } else {
                            s.name.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                card = card.child(
                    div()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(p.muted))
                        .child(names),
                );
            }
        }
        if analysis.mojang_rate_limited {
            card = card.child(
                div()
                    .id("crash-assistant-429")
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(rate_limit_notice(analysis, cx)),
            );
        }
        let mut row = div().flex().flex_wrap().gap_2();
        let mut any = false;
        if self.crash_failed && !self.crash_downloads.is_empty() {
            any = true;
            let english = crate::i18n::is_english(cx);
            let text = match self.crash_downloads.as_slice() {
                [one] if english => {
                    format!("Download {} {} and retry", one.choice.title, one.label)
                }
                [one] => format!("Descargar {} {} y reintentar", one.choice.title, one.label),
                many if english => format!("Download {} missing mods and retry", many.len()),
                many => format!("Descargar los {} mods que faltan y reintentar", many.len()),
            };
            row = row.child(
                button(
                    "crash-assistant-download",
                    text,
                    blocked,
                    |this: &mut Self, _, cx| this.download_and_retry(cx),
                    cx,
                )
                .debug_selector(|| "crash-assistant-download".into()),
            );
        }
        if self.crash_failed {
            for (index, (file, label)) in actions(analysis).into_iter().enumerate() {
                any = true;
                let text = if crate::i18n::is_english(cx) {
                    format!("Disable {label} and retry")
                } else {
                    format!("Desactivar {label} y reintentar")
                };
                row = row.child(button(
                    ("crash-assistant-disable", index),
                    text,
                    blocked,
                    move |this: &mut Self, _, cx| this.disable_and_retry(file.clone(), cx),
                    cx,
                ));
            }
        }
        if let Some(report) = analysis.report.clone() {
            any = true;
            row = row.child(button(
                "crash-assistant-report",
                tr(cx, "Open crash report", "Abrir informe de error"),
                false,
                move |_: &mut Self, _, cx| {
                    let opening = crate::platform::open_file(&report, cx);
                    cx.background_executor()
                        .spawn(async move {
                            if let Err(error) = opening.await {
                                log::warn!("Crash report: {error}");
                            }
                        })
                        .detach();
                },
                cx,
            ));
        }
        if any {
            card = card.child(row.mt(px(2.)));
        }
        Some(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::crash_analysis::Suspect;

    #[test]
    fn actions_offer_mapped_suspects_or_duplicate_copies() {
        let mut analysis = Analysis {
            cause: Some(Cause::Suspected),
            suspects: vec![
                Suspect {
                    id: "iris".into(),
                    name: "Iris".into(),
                    file: Some("iris.jar".into()),
                },
                Suspect {
                    id: "ghost".into(),
                    name: "Ghost".into(),
                    file: None,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            actions(&analysis),
            [("iris.jar".to_owned(), "Iris".to_owned())]
        );
        analysis.cause = Some(Cause::Duplicate {
            id: "jei".into(),
            files: vec!["a.jar".into(), "b.jar".into()],
        });
        assert_eq!(actions(&analysis).len(), 2);
    }
}
