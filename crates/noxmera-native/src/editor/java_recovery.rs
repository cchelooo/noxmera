//! Recover a missing runtime using the requirement returned by game preparation.
use super::*;
use crate::java_manager::{JavaInstalled, JavaManager};
use noxmera_core::minecraft::RuntimeRequirement;

impl InstanceEditor {
    pub(crate) fn offer_java_download(
        &mut self,
        requirement: RuntimeRequirement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = crate::i18n::localized_format!(
            cx,
            "{name} needs Java {major} ({architecture})",
            "{name} necesita Java {major} ({architecture})",
            name = self.name,
            major = requirement.major,
            architecture = requirement.architecture
        );
        let download = crate::i18n::localized_format!(
            cx,
            "Download Java {major}",
            "Descargar Java {major}",
            major = requirement.major
        );
        let cancel = crate::i18n::text(cx, "Cancelar");
        let prompt = window.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some(&crate::i18n::localized_format!(
                cx,
                "Open the Java downloader with the required version and architecture selected?",
                "¿Abrir la descarga de Java con la versión y arquitectura necesarias seleccionadas?"
            )),
            &[download.as_ref(), cancel.as_ref()],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if prompt.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.download_required_java(requirement, cx));
            }
        })
        .detach();
    }

    fn download_required_java(&mut self, requirement: RuntimeRequirement, cx: &mut Context<Self>) {
        if crate::window_state::opening(Some("java-download"), cx) {
            return;
        }
        if let Some(handle) = self.java_window {
            let active = handle
                .read_with(cx, |manager, _| manager.operation_active())
                .unwrap_or(false);
            if active {
                let _ = handle.update(cx, |manager, window, cx| {
                    window.activate_window();
                    manager.focus_download(cx);
                });
                return;
            }
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        let Some(editor) = &self.editor else {
            self.message = Some(crate::i18n::localized_format!(
                cx,
                "Wait for the instance to load, then launch again.",
                "Espera a que cargue la instancia y vuelve a lanzarla."
            ));
            cx.notify();
            return;
        };
        let minecraft = editor.document.instance.version.clone();
        let manager = cx.new(|cx| {
            JavaManager::downloader(
                self.store.paths().clone(),
                self.runtime.clone(),
                self.game.clone(),
                requirement.clone(),
                cx,
            )
        });
        self.java_subscription = Some(cx.subscribe(
            &manager,
            move |this, _, installed: &JavaInstalled, cx| {
                let store = this.store.clone();
                let name = this.name.clone();
                let path = installed.0.clone();
                let requirement = requirement.clone();
                let minecraft = minecraft.clone();
                let game = this.game.clone();
                this.job(
                    move || {
                        if game.is_active(&name) {
                            return Err("Cierra Minecraft antes de cambiar su Java".into());
                        }
                        noxmera_core::java::select_for_instance(
                            &store,
                            &name,
                            &minecraft,
                            &path,
                            &requirement,
                        )
                    },
                    |this, document, cx| {
                        let path = document.instance.java_bin.clone().unwrap_or_default();
                        if let Some(editor) = &mut this.editor {
                            editor.document = document;
                            editor.draft.java_bin = Some(path.clone());
                        }
                        this.launch_inputs[4].update(cx, |input, cx| {
                            input.enable_value_observer(true);
                            input.set_value(&path, cx)
                        });
                        let ready = crate::i18n::localized_format!(
                            cx,
                            "Java is ready. Launching…",
                            "Java listo. Lanzando…"
                        );
                        this.console_status(ready.clone(), false, cx);
                        this.message = Some(ready);
                        if let Some(handle) = this.java_window.take() {
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, window, _| window.remove_window());
                            });
                        }
                        // The launch that asked for this Java goes on by itself. The
                        // CurseForge files check already ran (or was skipped) for it.
                        cx.spawn(async move |this, cx| {
                            let _ = this.update(cx, |this, cx| {
                                #[cfg(test)]
                                {
                                    this.resumed_launches += 1;
                                }
                                this.launch_target_checked(None, false, cx)
                            });
                        })
                        .detach();
                    },
                    cx,
                );
            },
        ));
        let bounds = gpui::Bounds::centered(None, gpui::size(px(820.), px(560.)), cx);
        let title = crate::i18n::localized_format!(cx, "Download Java", "Descargar Java");
        crate::window_state::open_in(
            "java-download",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(640.), px(440.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                crate::platform::configure_window(window);
                let weak = manager.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |manager, cx| manager.prepare_native_close(cx))
                        .unwrap_or(true)
                });
                manager
            },
            |this, result, cx| {
                match result {
                    Ok(handle) => this.java_window = Some(handle),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            },
        );
    }
}
