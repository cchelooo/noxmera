//! Global game defaults, using the same form primitives as the instance editor.
use super::*;
use crate::ui::panels as form;
use gpui::Stateful;

/// In this order everywhere: width, height, initial and maximum memory, Java arguments and
/// Java executable.
pub(super) fn inputs(
    draft: &LauncherSettings,
    cx: &mut Context<Settings>,
) -> [Entity<TextInput>; 6] {
    [
        (
            "Width (pixels)",
            draft.minecraft.window.width.to_string(),
            5,
        ),
        (
            "Height (pixels)",
            draft.minecraft.window.height.to_string(),
            5,
        ),
        (
            "Initial memory (MiB)",
            draft.java.minimum_memory.to_string(),
            10,
        ),
        (
            "Maximum memory (MiB)",
            draft.java.maximum_memory.to_string(),
            10,
        ),
        ("Java arguments", draft.java.arguments.clone(), 8192),
        (
            "Java executable",
            draft.java.executable.clone().unwrap_or_default(),
            4096,
        ),
    ]
    .map(|(label, value, limit)| {
        cx.new(|cx| {
            let mut input = TextInput::new(crate::i18n::text(cx, label), limit, cx);
            if label == "Java executable" {
                // Keeps the Java written here from being deleted before it is saved.
                // Only while the box is checked.
                let protection = noxmera_core::java::DraftProtection::default();
                input.observe_value(move |value| protection.set(value));
                input.enable_value_observer(draft.java.executable.is_some());
            }
            input.set_value(&value, cx);
            input
        })
    })
}
impl Settings {
    pub(super) fn collect_game(
        &self,
        draft: &mut LauncherSettings,
        cx: &gpui::App,
    ) -> Result<(), SharedString> {
        let number = |index: usize| {
            self.game_inputs[index]
                .read(cx)
                .value()
                .trim()
                .parse::<u32>()
                .map_err(|_| {
                    tr(
                        cx,
                        "Enter dimensions and memory using whole numbers.",
                        "Introduce tamaño y memoria con números enteros.",
                    )
                })
        };
        draft.minecraft.window.width = number(0)?;
        draft.minecraft.window.height = number(1)?;
        // A changed memory value goes onto the 512 MiB steps, within this computer's RAM.
        let memory = |index: usize, saved: u32| {
            number(index).map(|value| {
                if value == saved {
                    value
                } else {
                    crate::ui::memory_slider::normalize(u64::from(value))
                }
            })
        };
        draft.java.minimum_memory = memory(2, draft.java.minimum_memory)?;
        draft.java.maximum_memory = memory(3, draft.java.maximum_memory)?;
        draft.java.arguments = self.game_inputs[4].read(cx).value();
        if draft.java.executable.is_some() && self.game_inputs[5].read(cx).was_truncated() {
            return Err(tr(
                cx,
                "Invalid Java executable path (maximum 4096 bytes).",
                "Ruta Java inválida (máximo 4096 bytes).",
            ));
        }
        if draft.java.executable.is_some() {
            draft.java.executable = Some(self.game_inputs[5].read(cx).value().trim().to_owned());
        }
        Ok(())
    }
    fn game_check(
        &self,
        id: &'static str,
        label: SharedString,
        checked: bool,
        change: fn(&mut LauncherSettings),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        checkbox(
            id,
            label,
            checked,
            self.busy,
            move |this, window, cx| {
                change(&mut this.draft);
                let enabled = this.draft.java.executable.is_some();
                this.game_inputs[5].update(cx, |input, _| input.enable_value_observer(enabled));
                this.focus.focus(window, cx);
                this.changed(cx);
            },
            cx,
        )
    }
    pub(super) fn minecraft(&self, cx: &mut Context<Self>) -> Div {
        let settings = &self.draft.minecraft;
        let window = form::card(tr(cx, "Game window", "Ventana del juego"), div(), cx)
            .child(self.game_check(
                "global-fullscreen",
                tr(cx, "Start in fullscreen", "Iniciar en pantalla completa"),
                settings.window.fullscreen,
                |s| s.minecraft.window.fullscreen = !s.minecraft.window.fullscreen,
                cx,
            ))
            .child(form::row(
                tr(cx, "Window size (pixels)", "Tamaño de ventana (píxeles)"),
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(form::field(&self.game_inputs[0], !self.busy, cx).w(px(100.)))
                    .child("×")
                    .child(form::field(&self.game_inputs[1], !self.busy, cx).w(px(100.))),
            ))
            .child(self.game_check(
                "global-hide",
                tr(
                    cx,
                    "Minimize launcher when the game starts",
                    "Minimizar launcher al iniciar el juego",
                ),
                settings.window.hide_launcher,
                |s| {
                    let window = &mut s.minecraft.window;
                    window.hide_launcher = !window.hide_launcher;
                    window.close_launcher &= !window.hide_launcher;
                },
                cx,
            ))
            .child(self.game_check(
                "global-close",
                tr(
                    cx,
                    "Close launcher window while playing",
                    "Cerrar la ventana del launcher mientras se juega",
                ),
                settings.window.close_launcher,
                |s| {
                    let window = &mut s.minecraft.window;
                    window.close_launcher = !window.close_launcher;
                    window.hide_launcher &= !window.close_launcher;
                },
                cx,
            ))
            .child(self.game_check(
                "global-quit",
                tr(
                    cx,
                    "Quit launcher when the game exits",
                    "Cerrar launcher al terminar el juego",
                ),
                settings.window.quit_launcher,
                |s| s.minecraft.window.quit_launcher = !s.minecraft.window.quit_launcher,
                cx,
            ));
        let console = form::card(tr(cx, "Console window", "Ventana de consola"), div(), cx)
            .child(self.game_check(
                "global-console-launch",
                tr(
                    cx,
                    "Open the editor window when launching",
                    "Abrir la ventana del editor al lanzar",
                ),
                settings.console.show_on_launch,
                |s| s.minecraft.console.show_on_launch = !s.minecraft.console.show_on_launch,
                cx,
            ))
            .child(self.game_check(
                "global-console-crash",
                tr(
                    cx,
                    "Show console on crash",
                    "Mostrar consola si el juego falla",
                ),
                settings.console.show_on_crash,
                |s| s.minecraft.console.show_on_crash = !s.minecraft.console.show_on_crash,
                cx,
            ))
            .child(self.game_check(
                "global-console-exit",
                tr(
                    cx,
                    "Close console when the game exits",
                    "Cerrar consola al terminar el juego",
                ),
                settings.console.close_on_exit,
                |s| s.minecraft.console.close_on_exit = !s.minecraft.console.close_on_exit,
                cx,
            ));
        let time = form::card(tr(cx, "Game time", "Tiempo de juego"), div(), cx)
            .child(self.game_check(
                "global-time-show",
                tr(
                    cx,
                    "Show time played per instance",
                    "Mostrar tiempo jugado por instancia",
                ),
                settings.time.show,
                |s| s.minecraft.time.show = !s.minecraft.time.show,
                cx,
            ))
            .child(self.game_check(
                "global-time-record",
                tr(cx, "Record time played", "Registrar tiempo jugado"),
                settings.time.record,
                |s| s.minecraft.time.record = !s.minecraft.time.record,
                cx,
            ))
            .child(self.game_check(
                "global-time-total",
                tr(
                    cx,
                    "Show total time across instances",
                    "Mostrar tiempo total de las instancias",
                ),
                settings.show_total_time,
                |s| s.minecraft.show_total_time = !s.minecraft.show_total_time,
                cx,
            ))
            .child(self.game_check(
                "global-time-hours",
                tr(
                    cx,
                    "Always show durations in hours",
                    "Mostrar siempre las duraciones en horas",
                ),
                settings.always_hours,
                |s| s.minecraft.always_hours = !s.minecraft.always_hours,
                cx,
            ));
        let note = tr(
            cx,
            "Defaults for instances without custom settings. Changes take effect on the next launch.",
            "Valores para instancias sin ajustes personalizados. Se aplican al siguiente lanzamiento.",
        );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(form::note(note, cx))
            .child(window)
            .child(console)
            .child(time)
    }
    pub(super) fn java(&self, cx: &mut Context<Self>) -> Div {
        let custom = self.draft.java.executable.is_some();
        let control = self.game_check(
            "global-java-custom",
            tr(cx, "Custom executable", "Ejecutable personalizado"),
            custom,
            |s| {
                s.java.executable = if s.java.executable.is_some() {
                    None
                } else {
                    Some(String::new())
                }
            },
            cx,
        );
        let mut java = form::card(
            tr(cx, "Java installation", "Instalación de Java"),
            control,
            cx,
        );
        if custom {
            java = java
                .child(form::field(&self.game_inputs[5], !self.busy, cx).w_full())
                .child(button(
                    "global-java-browse",
                    tr(cx, "Browse", "Buscar…"),
                    self.busy,
                    |this, _, cx| this.browse_java(cx),
                    cx,
                ));
        } else {
            java = java.child(form::note(
                tr(
                    cx,
                    "Automatically selects an installed Java matching the Minecraft version and architecture.",
                    "Selecciona automáticamente un Java instalado compatible con la versión y arquitectura de Minecraft.",
                ),
                cx,
            ));
        }
        let mut memory = form::card(tr(cx, "Memory", "Memoria"), div(), cx);
        for (index, label) in [
            tr(cx, "Initial memory (MiB)", "Memoria inicial (MiB)"),
            tr(cx, "Maximum memory (MiB)", "Memoria máxima (MiB)"),
        ]
        .into_iter()
        .enumerate()
        {
            let field_index = index + 2;
            memory = memory.child(form::row(
                label.clone(),
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(280.))
                    .items_center()
                    .gap_2()
                    .child(
                        form::step_button(
                            ("global-memory-minus", index),
                            "−",
                            self.busy,
                            move |this, _, cx| this.change_memory(field_index, false, cx),
                            cx,
                        )
                        .w(px(24.))
                        .h(px(24.)),
                    )
                    .child(self.memory_sliders[index].view(
                        "global-memory-slider",
                        index,
                        label,
                        self.busy,
                        cx,
                    ))
                    .child(
                        form::step_button(
                            ("global-memory-plus", index),
                            "+",
                            self.busy,
                            move |this, _, cx| this.change_memory(field_index, true, cx),
                            cx,
                        )
                        .w(px(24.))
                        .h(px(24.)),
                    )
                    .child(
                        form::field(&self.game_inputs[field_index], !self.busy, cx)
                            .w(px(100.))
                            .flex_shrink_0(),
                    ),
            ));
        }
        memory = memory.child(form::note(
            tr(
                cx,
                "In 512 MiB steps, up to this computer's RAM. Initial memory cannot exceed maximum memory.",
                "En pasos de 512 MiB, hasta la RAM de tu equipo. La memoria inicial no puede superar la máxima.",
            ),
            cx,
        ));
        let args_note = tr(
            cx,
            "Extra JVM options. Quote arguments containing spaces; configure -Xms/-Xmx above.",
            "Opciones JVM adicionales. Usa comillas para argumentos con espacios; configura -Xms/-Xmx arriba.",
        );
        let args = form::card(tr(cx, "Java arguments", "Argumentos de Java"), div(), cx)
            .child(form::field(&self.game_inputs[4], !self.busy, cx).w_full())
            .child(form::note(args_note, cx));
        let note = tr(
            cx,
            "Instance Java, memory and argument overrides take priority over these defaults.",
            "Los ajustes propios de Java, memoria y argumentos de cada instancia tienen prioridad.",
        );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_w_0()
            .child(form::note(note, cx))
            .child(java)
            .child(memory)
            .child(args)
    }
    fn change_memory(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        let current = self.game_inputs[index]
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(noxmera_core::memory::STEP);
        let value = crate::ui::memory_slider::stepped(current, up).to_string();
        self.game_inputs[index].update(cx, |input, cx| input.set_value(&value, cx));
        self.changed(cx);
    }
    fn browse_java(&mut self, cx: &mut Context<Self>) {
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(
                cx,
                "Select Java executable",
                "Selecciona el ejecutable Java",
            )),
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            this.game_inputs[5].update(cx, |input, cx| {
                                input.enable_value_observer(true);
                                input.set_value(&path.to_string_lossy(), cx)
                            });
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.message = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                    Err(error) => {
                        this.message = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
