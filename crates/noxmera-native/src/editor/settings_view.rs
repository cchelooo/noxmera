//! The Settings section of an instance: its tabs, and the General and Java pages. A group left
//! as `None` in [`LaunchSettings`] follows the launcher's own settings, which are what the
//! page shows, greyed out, until "Customize" is checked.
use super::*;
use crate::{ui::button::checkbox, ui::panels as form};
use gpui::{SharedString, Stateful};
use noxmera_core::instance_options::{AutoJoin, LaunchSettings};

pub(super) fn tr(cx: &gpui::App, english: &'static str, spanish: &'static str) -> SharedString {
    if crate::i18n::is_english(cx) {
        english.into()
    } else {
        spanish.into()
    }
}
impl InstanceEditor {
    pub(super) fn refresh_play_time(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let name = self.name.clone();
        let work = cx
            .background_executor()
            .spawn(async move { store.play_time(&name) });
        self.time_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(time) => this.play_time = time.total_seconds,
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
    }
    /// The "Customize" box of a group: 0 is the game window, 1 the console, 2 the game time
    /// and 3 the Java arguments. Checking it starts from the launcher's values.
    fn override_control(
        &self,
        index: usize,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        checkbox(
            ("instance-override", index),
            tr(cx, "Customize", "Personalizar"),
            enabled,
            self.busy,
            move |this, window, cx| {
                let defaults = cx.global::<crate::settings::Preferences>().0.clone();
                if let Some(editor) = &mut this.editor {
                    let settings = &mut editor.draft.launch_settings;
                    match index {
                        0 => {
                            settings.game_window = if enabled {
                                None
                            } else {
                                Some(defaults.minecraft.window.clone())
                            }
                        }
                        1 => {
                            settings.console = if enabled {
                                None
                            } else {
                                Some(defaults.minecraft.console.clone())
                            }
                        }
                        2 => {
                            settings.game_time = if enabled {
                                None
                            } else {
                                Some(defaults.minecraft.time.clone())
                            }
                        }
                        3 => {
                            settings.override_java_arguments = !enabled;
                            settings.java_arguments = String::new();
                            this.launch_inputs[3].update(cx, |input, cx| {
                                input.set_value(&defaults.java.arguments, cx)
                            });
                        }
                        _ => {}
                    }
                    if index == 0 {
                        let window = defaults.resolve_launch(settings).window();
                        for (input, value) in this.launch_inputs[..2]
                            .iter()
                            .zip([window.width, window.height])
                        {
                            input.update(cx, |input, cx| input.set_value(&value.to_string(), cx));
                        }
                    }
                    this.message = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }
            },
            cx,
        )
    }
    fn option_check(
        &self,
        id: &'static str,
        label: SharedString,
        checked: bool,
        enabled: bool,
        change: fn(&mut LaunchSettings),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        checkbox(
            id,
            label,
            checked,
            self.busy || !enabled,
            move |this, _, cx| {
                if let Some(editor) = &mut this.editor {
                    change(&mut editor.draft.launch_settings);
                }
                this.message = None;
                cx.notify();
            },
            cx,
        )
    }
    pub(super) fn render_settings_tabs(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const PAGES: [SettingsPage; 3] = [
            SettingsPage::General,
            SettingsPage::Java,
            SettingsPage::Optimization,
        ];
        let ring = crate::ui::keyboard_focused(&self.settings_tabs_focus, window);
        let strip = crate::ui::panels::tab_keys(
            form::tab_strip(cx),
            &self.settings_tabs_focus,
            PAGES
                .iter()
                .position(|page| *page == self.settings_page)
                .unwrap_or(0),
            PAGES.len(),
            |this: &mut Self, index, _, cx| {
                if !this.busy {
                    this.show_settings_page(PAGES[index], cx);
                }
            },
            cx,
        );
        strip.children(
            [
                (SettingsPage::General, "General".into()),
                (SettingsPage::Java, "Java".into()),
                (
                    SettingsPage::Optimization,
                    tr(cx, "Optimize instance", "Optimizar instancia"),
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (page, label))| {
                let tab = form::tab(
                    ("instance-settings-page", index),
                    label,
                    self.settings_page == page,
                    self.busy,
                    move |this, window, cx| {
                        this.show_settings_page(page, cx);
                        this.focus.focus(window, cx);
                    },
                    cx,
                )
                .when(index > 0, |tab| tab.ml(px(-1.)));
                crate::ui::panels::tab_ring(tab, self.settings_page == page, ring, cx)
            }),
        )
    }
    pub(super) fn show_settings_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.settings_page = page;
        self.settings_scroll = gpui::ScrollHandle::new();
        if page == SettingsPage::Optimization {
            self.open_optimization(cx);
        } else {
            self.optimization.hide(cx);
            self.load_loader_versions(cx);
        }
        cx.notify();
    }
    pub(super) fn render_editor(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(editor) = &self.editor else {
            return div().id("editor-settings-content");
        };
        let instance = &editor.document.instance;
        div().id("editor-settings-content").debug_selector(|| "editor-settings-content".into()).flex().flex_col().gap_4().w_full().min_w_0()
            .child(div().w_full().flex().flex_wrap().items_center().justify_between().gap_3()
                .child(div().id("editor-instance-name").debug_selector(|| "editor-instance-name".into()).min_w_0().text_size(crate::ui::typography::xl()).font_weight(gpui::FontWeight::BOLD).child(instance.name.clone()))
                .when(self.settings_page == SettingsPage::General, |header| header.child(button(
                    "editor-personal-sync", tr(cx, "Apply personal Sync", "Aplicar mi Sync"),
                    self.busy || self.sync_prompt || self.launching || self.game.is_active(&self.name),
                    |this: &mut Self, window, cx| this.confirm_personal_sync(window, cx), cx).debug_selector(|| "editor-personal-sync".into()))))
            .child(form::note(format!("Minecraft {} | {}", instance.version,instance.loader.as_deref().unwrap_or("Vanilla")),cx))
            .when(self.settings_page == SettingsPage::General, |view| view.when_some(self.sync_report.as_ref(), |view, report| view.child(
                div().id("editor-sync-report").debug_selector(|| "editor-sync-report".into())
                    .role(Role::Status).aria_label(report.clone()).w_full().min_w_0().flex().flex_col().gap_1()
                    .children(report.lines().map(|line| form::note(line.to_owned(), cx))))))
            .child(div().id("editor-settings-form").debug_selector(|| "editor-settings-form".into()).w_full().min_w_0().child(match self.settings_page {
                SettingsPage::General => self.render_general_settings(cx),
                SettingsPage::Java => self.render_java_settings(cx),
                SettingsPage::Optimization => self.render_optimization(cx),
            }))
            .when(self.settings_page != SettingsPage::Optimization, |view| view.child(form::note(tr(cx,"Changes take effect on the next launch. Customize overrides the launcher defaults for this instance.",
                "Los cambios se aplican al siguiente lanzamiento. Personalizar sustituye los valores predeterminados para esta instancia."),cx)))
    }
    fn confirm_personal_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.sync_prompt || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let prompt = window.prompt(gpui::PromptLevel::Warning,
            &tr(cx, "Apply personal Sync?", "¿Aplicar mi Sync?"),
            Some(&tr(cx, "Apply your saved, enabled profiles to this instance? Selected values will be replaced. Missing mods are skipped; incompatible settings are kept pending.",
                "¿Aplicar tus perfiles guardados y activados a esta instancia? Se reemplazarán los valores seleccionados. Los mods ausentes se omiten y los ajustes incompatibles quedan pendientes.")),
            &[tr(cx, "Apply", "Aplicar").as_ref(), tr(cx, "Cancel", "Cancelar").as_ref()], cx);
        self.sync_prompt = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_prompt = false;
                if answer == Ok(0) {
                    this.apply_personal_sync(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn apply_personal_sync(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let store = self.store.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        self.sync_report = None;
        self.job(move || noxmera_core::personal_sync::apply(&store, &name, &game), |this, report, cx| {
            let mut message = crate::i18n::localized_format!(cx,
                "Personal Sync: {applied} applied, {pending} pending compatibility, {skipped} skipped (no enabled profile or installed mod).",
                "Sync personal: {applied} aplicados, {pending} pendientes de compatibilidad, {skipped} omitidos (sin perfil activado o mod instalado).",
                applied = report.applied, pending = report.pending, skipped = report.skipped);
            if !report.errors.is_empty() {
                message.push('\n');
                message.push_str(&report.errors.join("\n"));
            }
            this.sync_report = Some(message.clone());
            this.message = Some(message);
        }, cx);
    }
    fn render_general_settings(&self, cx: &mut Context<Self>) -> Div {
        let settings = &self.editor.as_ref().unwrap().draft.launch_settings;
        let defaults = cx.global::<crate::settings::Preferences>().0.clone();
        let effective = defaults.resolve_launch(settings);
        let window = effective.window();
        let console = effective.console();
        let time = effective.time();
        let custom = settings.game_window.is_some();
        let control = self.override_control(0, custom, cx);
        let game_window = form::card(tr(cx, "Game window", "Ventana del juego"), control, cx)
            .child(self.option_check(
                "game-fullscreen",
                tr(cx, "Start in fullscreen", "Iniciar en pantalla completa"),
                window.fullscreen,
                custom,
                |settings| {
                    let window = settings.game_window.as_mut().unwrap();
                    window.fullscreen = !window.fullscreen;
                },
                cx,
            ))
            .child(form::row(
                tr(cx, "Window size (pixels)", "Tamaño de ventana (píxeles)"),
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        form::field(&self.launch_inputs[0], custom && !self.busy, cx).w(px(100.)),
                    )
                    .child("×")
                    .child(
                        form::field(&self.launch_inputs[1], custom && !self.busy, cx).w(px(100.)),
                    ),
            ))
            .child(self.option_check(
                "hide-launcher",
                tr(
                    cx,
                    "Minimize launcher when the game starts",
                    "Minimizar launcher al iniciar el juego",
                ),
                window.hide_launcher,
                custom,
                |settings| {
                    let window = settings.game_window.as_mut().unwrap();
                    window.hide_launcher = !window.hide_launcher;
                    // Minimizing and closing exclude each other.
                    window.close_launcher &= !window.hide_launcher;
                },
                cx,
            ))
            .child(self.option_check(
                "close-launcher",
                tr(
                    cx,
                    "Close launcher window while playing",
                    "Cerrar la ventana del launcher mientras se juega",
                ),
                window.close_launcher,
                custom,
                |settings| {
                    let window = settings.game_window.as_mut().unwrap();
                    window.close_launcher = !window.close_launcher;
                    window.hide_launcher &= !window.close_launcher;
                },
                cx,
            ))
            .child(self.option_check(
                "quit-launcher",
                tr(
                    cx,
                    "Quit launcher when the game exits",
                    "Cerrar launcher al terminar el juego",
                ),
                window.quit_launcher,
                custom,
                |settings| {
                    let window = settings.game_window.as_mut().unwrap();
                    window.quit_launcher = !window.quit_launcher;
                },
                cx,
            ));
        let custom = settings.console.is_some();
        let control = self.override_control(1, custom, cx);
        let console_window =
            form::card(tr(cx, "Console window", "Ventana de consola"), control, cx)
                .child(self.option_check(
                    "console-on-launch",
                    tr(
                        cx,
                        "Open the editor window when launching",
                        "Abrir la ventana del editor al lanzar",
                    ),
                    console.show_on_launch,
                    custom,
                    |settings| {
                        let value = settings.console.as_mut().unwrap();
                        value.show_on_launch = !value.show_on_launch;
                    },
                    cx,
                ))
                .child(self.option_check(
                    "console-on-crash",
                    tr(
                        cx,
                        "Show console after a crash",
                        "Mostrar consola si el juego falla",
                    ),
                    console.show_on_crash,
                    custom,
                    |settings| {
                        let value = settings.console.as_mut().unwrap();
                        value.show_on_crash = !value.show_on_crash;
                    },
                    cx,
                ))
                .child(self.option_check(
                    "console-close",
                    tr(
                        cx,
                        "Close console after the game exits",
                        "Cerrar consola al terminar el juego",
                    ),
                    console.close_on_exit,
                    custom,
                    |settings| {
                        let value = settings.console.as_mut().unwrap();
                        value.close_on_exit = !value.close_on_exit;
                    },
                    cx,
                ));
        let custom = settings.game_time.is_some();
        let control = self.override_control(2, custom, cx);
        let mut game_time = form::card(tr(cx, "Game time", "Tiempo de juego"), control, cx)
            .child(self.option_check(
                "time-show",
                tr(cx, "Show time played", "Mostrar tiempo jugado"),
                time.show,
                custom,
                |settings| {
                    let value = settings.game_time.as_mut().unwrap();
                    value.show = !value.show;
                },
                cx,
            ))
            .child(self.option_check(
                "time-record",
                tr(cx, "Record time played", "Registrar tiempo jugado"),
                time.record,
                custom,
                |settings| {
                    let value = settings.game_time.as_mut().unwrap();
                    value.record = !value.record;
                },
                cx,
            ))
            .child(form::note(
                tr(
                    cx,
                    "Records the time the Minecraft process runs. Updated when it exits.",
                    "Registra el tiempo del proceso de Minecraft. Se actualiza al terminar.",
                ),
                cx,
            ));
        if time.show {
            game_time = game_time.child(form::note(
                format!(
                    "{}: {}",
                    tr(cx, "Total", "Total"),
                    form::format_duration(self.play_time, defaults.minecraft.always_hours)
                ),
                cx,
            ));
        }
        let active = settings.auto_join.is_some();
        let control = checkbox(
            "enable-auto-join",
            tr(cx, "Enable", "Activar"),
            active,
            self.busy,
            |this, window, cx| {
                if let Some(editor) = &mut this.editor {
                    editor.draft.launch_settings.auto_join =
                        if editor.draft.launch_settings.auto_join.is_some() {
                            None
                        } else {
                            Some(AutoJoin::Server(String::new()))
                        };
                }
                this.focus.focus(window, cx);
                cx.notify();
            },
            cx,
        );
        let mut join = form::card(tr(cx, "Auto-join", "Entrada automática"), control, cx);
        if active {
            let server = matches!(settings.auto_join, Some(AutoJoin::Server(_)));
            let p = theme::palette(cx);
            join = join
                .child(
                    div().flex().gap_2().children(
                        [
                            (true, tr(cx, "Server", "Servidor")),
                            (false, tr(cx, "Local world", "Mundo local")),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (mode, label))| {
                            button(
                                ("join-mode", index),
                                label,
                                self.busy,
                                move |this, _, cx| {
                                    if let Some(editor) = &mut this.editor {
                                        editor.draft.launch_settings.auto_join = Some(if mode {
                                            AutoJoin::Server(String::new())
                                        } else {
                                            AutoJoin::World(String::new())
                                        });
                                    }
                                    cx.notify();
                                },
                                cx,
                            )
                            .bg(rgb(if mode == server {
                                p.selection
                            } else {
                                p.elevated
                            }))
                        }),
                    ),
                )
                .child(form::field(&self.launch_inputs[2], !self.busy, cx).w_full());
            join = join.child(form::note(
                if server {
                    tr(
                        cx,
                        "Server address, e.g. localhost:25565.",
                        "Dirección del servidor, p. ej. localhost:25565.",
                    )
                } else {
                    tr(
                        cx,
                        "Folder name inside saves. Requires a version with Quick Play support.",
                        "Nombre de carpeta dentro de saves. Requiere una versión con Quick Play.",
                    )
                },
                cx,
            ));
        } else {
            join = join.child(form::note(
                tr(
                    cx,
                    "Launch to the main menu.",
                    "Iniciar en el menú principal.",
                ),
                cx,
            ));
        }
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .children(self.loader_card(cx))
            .child(game_window)
            .child(console_window)
            .child(game_time)
            .child(join)
    }
    fn render_java_settings(&self, cx: &mut Context<Self>) -> Div {
        let editor = self.editor.as_ref().unwrap();
        let custom = editor.draft.java_bin.is_some();
        let control = checkbox(
            "custom-java",
            tr(cx, "Custom executable", "Ejecutable personalizado"),
            custom,
            self.busy,
            |this, window, cx| {
                if let Some(editor) = &mut this.editor {
                    editor.draft.java_bin = if editor.draft.java_bin.is_some() {
                        None
                    } else {
                        Some(String::new())
                    };
                    let enabled = editor.draft.java_bin.is_some();
                    this.launch_inputs[4]
                        .update(cx, |input, _| input.enable_value_observer(enabled));
                }
                this.focus.focus(window, cx);
                cx.notify();
            },
            cx,
        );
        let mut java = form::card(
            tr(cx, "Java installation", "Instalación de Java"),
            control,
            cx,
        );
        if custom {
            java = java.child(form::field(&self.launch_inputs[4], !self.busy, cx).w_full());
        } else {
            let defaults = &cx.global::<crate::settings::Preferences>().0;
            java = java.child(form::note(
                match &defaults.java.executable {
                    Some(path) => format!(
                        "{}: {}",
                        tr(cx, "Launcher Java", "Java del launcher"),
                        crate::ui::path_display::display(std::path::Path::new(path))
                    )
                    .into(),
                    None => tr(
                        cx,
                        "Inherits automatic Java selection from launcher settings.",
                        "Hereda la selección automática de Java del launcher.",
                    ),
                },
                cx,
            ));
        }
        let reset = button(
            "inherit-memory",
            tr(cx, "Use launcher defaults", "Usar valores del launcher"),
            self.busy,
            |this, _, cx| {
                if let Some(editor) = &mut this.editor {
                    editor.draft.min_memory = None;
                    editor.draft.max_memory = None;
                }
                let java = &cx.global::<crate::settings::Preferences>().0.java;
                let values = [java.minimum_memory, java.maximum_memory];
                for (input, value) in this.memory_inputs.iter().zip(values) {
                    input.update(cx, |input, cx| input.set_value(&value.to_string(), cx));
                }
                cx.notify();
            },
            cx,
        );
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .when(custom, |row| {
                row.child(
                    button(
                        "choose-java",
                        tr(cx, "Browse", "Buscar…"),
                        self.busy,
                        |this, _, cx| this.choose_java(cx),
                        cx,
                    )
                    .flex_shrink_0(),
                )
            })
            .child(
                button(
                    "instance-java-manage",
                    tr(cx, "Manage Java", "Gestionar Java"),
                    self.busy,
                    |this, _, cx| this.manage_java(cx),
                    cx,
                )
                .flex_shrink_0(),
            );
        java = java.child(actions);
        let mut memory = form::card(tr(cx, "Memory", "Memoria"), reset, cx);
        for (index, label) in [
            tr(cx, "Initial memory (MiB)", "Memoria inicial (MiB)"),
            tr(cx, "Maximum memory (MiB)", "Memoria máxima (MiB)"),
        ]
        .into_iter()
        .enumerate()
        {
            memory = memory.child(form::row(
                label.clone(),
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(280.))
                    .gap_2()
                    .items_center()
                    .child(
                        form::step_button(
                            ("memory-minus", index),
                            "−",
                            self.busy,
                            move |this, _, cx| this.adjust_memory(index == 0, false, cx),
                            cx,
                        )
                        .w(px(24.))
                        .h(px(24.)),
                    )
                    .child(self.memory_sliders[index].view(
                        "instance-memory-slider",
                        index,
                        label,
                        self.busy,
                        cx,
                    ))
                    .child(
                        form::step_button(
                            ("memory-plus", index),
                            "+",
                            self.busy,
                            move |this, _, cx| this.adjust_memory(index == 0, true, cx),
                            cx,
                        )
                        .w(px(24.))
                        .h(px(24.)),
                    )
                    .child(
                        form::field(&self.memory_inputs[index], !self.busy, cx)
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
        let custom_args = editor.draft.launch_settings.override_java_arguments
            || !editor.draft.launch_settings.java_arguments.is_empty();
        let args_control = self.override_control(3, custom_args, cx);
        let arguments = form::card(tr(cx,"Java arguments","Argumentos de Java"),args_control,cx)
            .child(form::field(&self.launch_inputs[3],custom_args && !self.busy,cx).w_full())
            .child(form::note(tr(cx,"Extra JVM options, e.g. -XX:+UseG1GC. Quote arguments containing spaces; configure -Xms/-Xmx above.",
                "Opciones JVM, p. ej. -XX:+UseG1GC. Usa comillas para argumentos con espacios; configura -Xms/-Xmx arriba."),cx));
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .child(java)
            .child(memory)
            .child(arguments)
    }
}
