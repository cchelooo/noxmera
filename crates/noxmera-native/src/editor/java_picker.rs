//! Java of the instance: the shared Java manager window and the file chooser.
use super::*;

impl InstanceEditor {
    pub(super) fn manage_java(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.java_window
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        if self.busy || self.editor.is_none() {
            return;
        }
        let paths = self.store.paths().clone();
        let version = self
            .editor
            .as_ref()
            .unwrap()
            .document
            .instance
            .version
            .clone();
        self.busy = true;
        self.message = Some(crate::i18n::localized_format!(
            cx,
            "Checking Minecraft's Java requirement…",
            "Comprobando el Java requerido por Minecraft…"
        ));
        let mut request = self
            .runtime
            .spawn(async move { noxmera_core::game::runtime_requirement(&paths, &version).await });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(requirement)) => {
                        this.message = None;
                        this.open_java_manager(requirement, cx);
                    }
                    Ok(Err(error)) => this.message = Some(crate::i18n::message(cx, &error)),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn open_java_manager(
        &mut self,
        requirement: noxmera_core::minecraft::RuntimeRequirement,
        cx: &mut Context<Self>,
    ) {
        if crate::window_state::opening(Some("java-manager"), cx) {
            return;
        }
        let manager = cx.new(|cx| {
            let manager = crate::java_manager::JavaManager::new(
                self.store.paths().clone(),
                self.runtime.clone(),
                self.game.clone(),
                requirement.major,
                requirement.architecture,
                cx,
            );
            manager.standalone()
        });
        self.java_subscription = Some(cx.subscribe(
            &manager,
            |this, _, selected: &crate::java_manager::JavaSelected, cx| {
                if let Some(editor) = &mut this.editor {
                    let path = selected.0.to_string_lossy().into_owned();
                    editor.draft.java_bin = Some(path.clone());
                    this.launch_inputs[4].update(cx, |input, cx| {
                        input.enable_value_observer(true);
                        input.set_value(&path, cx)
                    });
                    this.message = None;
                }
                if let Some(handle) = this.java_window.take() {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                }
                cx.notify();
            },
        ));
        let bounds = gpui::Bounds::centered(None, gpui::size(px(900.), px(620.)), cx);
        let title = crate::i18n::text(cx, "Java installations");
        crate::window_state::open_in(
            "java-manager",
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(640.), px(440.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title),
                    appears_transparent: crate::platform::OWN_TITLEBAR,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, _| {
                crate::platform::configure_window(window);
                manager
            },
            |this, result, cx| match result {
                Ok(handle) => this.java_window = Some(handle),
                Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
            },
        );
    }

    pub(super) fn choose_java(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editor.is_none() {
            return;
        }
        let chooser = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Selecciona el ejecutable de Java".into()),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let (Some(editor), Some(path)) = (&mut this.editor, paths.first()) {
                            let value = path.to_string_lossy().into_owned();
                            editor.draft.java_bin = Some(value.clone());
                            this.launch_inputs[4]
                                .update(cx, |input, _| input.enable_value_observer(true));
                            this.launch_inputs[4]
                                .update(cx, |input, cx| input.set_value(&value, cx));
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.message = Some(crate::i18n::message(cx, &error)),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
