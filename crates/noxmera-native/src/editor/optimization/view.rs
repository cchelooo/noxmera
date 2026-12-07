//! Drawing of Editar → Ajustes → Optimizar instancia: suggestions, hardware
//! card and the install plan.
use super::*;

impl InstanceEditor {
    pub(in crate::editor) fn render_optimization(&self, cx: &mut Context<Self>) -> Div {
        let native_vulkan = self.editor.as_ref().is_some_and(|editor| {
            matches!(editor.document.instance.version.as_str(), "26.2" | "26.3")
        });
        if !self.mods_available() {
            return div().flex().flex_col().gap_3().child(form::note(
                tr(
                    cx,
                    "This instance uses Vanilla. Performance mods require a supported modloader.",
                    "Esta instancia usa Vanilla. Los mods de rendimiento requieren un loader compatible.",
                ),
                cx,
            )).when(native_vulkan, |body| body.child(native_vulkan_card(cx)));
        }
        if let Some(plan) = &self.optimization.plan {
            return self.optimization_plan(plan, cx);
        }

        let blocked = self.busy || self.launching || self.game.is_active(&self.name);
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.hardware_card(cx));
        if let Some(error) = &self.optimization.error {
            body = body.child(form::note(crate::i18n::catalog_error(cx, error), cx));
        }
        let mut buttons = div().flex().flex_wrap().gap_2().child(button(
            "optimization-refresh",
            tr(cx, "Refresh", "Actualizar"),
            self.busy,
            |this: &mut Self, _, cx| this.refresh_optimization(cx),
            cx,
        ));
        let priorities = Priorities::from_hardware(self.optimization.hardware.detected());
        let mut rows: Vec<_> = self
            .optimization
            .suggestions
            .iter()
            .flat_map(|data| {
                data.rows.iter().filter_map(|row| {
                    row.status(&data.installed, &priorities)
                        .map(|status| (row, status))
                })
            })
            .collect();
        rows.sort_by_key(|(row, _)| priorities.rank(row.candidate.benefit));
        if rows
            .iter()
            .any(|(row, status)| row.candidate.in_batch() && matches!(status, Status::Available(_)))
        {
            buttons = buttons.child(button(
                "optimization-all",
                tr(cx, "Optimize", "Optimizar"),
                blocked,
                |this: &mut Self, _, cx| this.review_optimization(None, cx),
                cx,
            ));
        }
        let mut card = form::card(tr(cx, "Recommended mods", "Mods recomendados"), buttons, cx);
        if rows.is_empty() {
            let message = if self.busy {
                tr(
                    cx,
                    "Checking compatible versions…",
                    "Comprobando versiones compatibles…",
                )
            } else {
                tr(
                    cx,
                    "No compatible recommendations are available for this instance.",
                    "No hay recomendaciones compatibles disponibles para esta instancia.",
                )
            };
            card = card.child(form::note(message, cx));
        }
        if self
            .optimization
            .suggestions
            .as_ref()
            .is_some_and(|data| data.unavailable)
        {
            card = card.child(form::note(
                tr(
                    cx,
                    "Some releases could not be checked. Refresh to try again.",
                    "Algunas versiones no se pudieron comprobar. Pulsa Actualizar para reintentar.",
                ),
                cx,
            ));
        }
        if self.game.is_active(&self.name) {
            card = card.child(form::note(
                tr(
                    cx,
                    "Close Minecraft to install mods.",
                    "Cierra Minecraft para instalar mods.",
                ),
                cx,
            ));
        }
        let mut graphics_tests = None;
        for (row, status) in rows {
            let id = row.candidate.id;
            let experimental = !row.candidate.in_batch();
            let details = match status {
                Status::Installed(file) if is_enabled(file) => {
                    format!("{} | {file}", tr(cx, "Installed", "Instalado"))
                }
                Status::Installed(file) => format!(
                    "{} | {file}",
                    tr(cx, "Installed, disabled", "Instalado, desactivado")
                ),
                Status::Conflict(file) if row.candidate.benefit == Benefit::Vulkan => format!(
                    "{} | {file}",
                    tr(
                        cx,
                        "Try in a separate instance without active mods",
                        "Pruébalo en una instancia aparte sin mods activos"
                    ),
                ),
                Status::Conflict(file) => format!(
                    "{} | {file}",
                    tr(
                        cx,
                        "Conflict with installed mod",
                        "Conflicto con un mod instalado"
                    )
                ),
                Status::Available(release) if row.candidate.benefit == Benefit::NvidiaTerrain => {
                    let sodium = if release.id == NVIDIUM_PAIRS[0].0 {
                        "0.9.3"
                    } else {
                        "0.9.2"
                    };
                    format!("{} | Sodium {sodium}", release.name)
                }
                Status::Available(release) => release.name.clone(),
            };
            let item = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(images::catalog_tile(
                            row.candidate.title,
                            self.optimization.icons.get(row.icon_project()),
                            px(36.),
                            cx,
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(row.candidate.title)
                                .child(form::note(row.candidate.benefit.description(cx), cx))
                                .child(form::note(details, cx)),
                        ),
                )
                .when(matches!(status, Status::Available(_)), |row| {
                    row.child(
                        button(
                            SharedString::from(format!("optimization-download-{id}")),
                            if experimental {
                                tr(cx, "Review test", "Revisar prueba")
                            } else {
                                tr(cx, "Download", "Descargar")
                            },
                            blocked,
                            move |this: &mut Self, _, cx| this.review_optimization(Some(id), cx),
                            cx,
                        )
                        .debug_selector(move || format!("optimization-download-{id}")),
                    )
                });
            if experimental {
                graphics_tests = Some(
                    graphics_tests
                        .unwrap_or_else(|| {
                            form::card(crate::i18n::text(cx, "Graphics tests"), div(), cx)
                        })
                        .child(item),
                );
            } else {
                card = card.child(item);
            }
        }
        body.child(card)
            .children(graphics_tests)
            .when(native_vulkan, |body| body.child(native_vulkan_card(cx)))
    }

    fn hardware_card(&self, cx: &mut Context<Self>) -> Div {
        let hardware = self.optimization.hardware.detected();
        let mut controls = div().flex().flex_wrap().gap_2();
        if hardware.is_none() {
            controls = controls.child(button(
                "optimization-hardware-allow",
                tr(cx, "Detect hardware", "Detectar hardware"),
                self.busy,
                |this: &mut Self, _, cx| this.inspect_hardware(cx),
                cx,
            ));
        }
        if !matches!(self.optimization.hardware, HardwareChoice::General) {
            controls = controls.child(
                button(
                    "optimization-hardware-general",
                    tr(
                        cx,
                        "Use general recommendations",
                        "Usar recomendaciones generales",
                    ),
                    self.busy,
                    |this: &mut Self, _, cx| {
                        this.optimization.hardware = HardwareChoice::General;
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(|| "optimization-hardware-general".into()),
            );
        }
        let title = if hardware.is_some() {
            tr(
                cx,
                "Recommendations for your hardware",
                "Recomendaciones para tu hardware",
            )
        } else {
            tr(cx, "General recommendations", "Recomendaciones generales")
        };
        let card = form::card(title, controls, cx);
        if let Some(hardware) = hardware {
            let mut card = card;
            let priorities = Priorities::from_hardware(Some(hardware));
            if !hardware.cpus.is_empty() {
                card = card.child(form::note(
                    format!("CPU | {}", hardware.cpus.join(", ")),
                    cx,
                ));
            }
            if !hardware.gpus.is_empty() {
                card = card.child(form::note(
                    format!(
                        "{} | {}",
                        tr(cx, "Graphics adapters", "Adaptadores gráficos"),
                        hardware.gpus.join(", ")
                    ),
                    cx,
                ));
            }
            if let Some(memory) = hardware.memory_gib() {
                card = card.child(form::note(format!("RAM | {memory:.1} GiB"), cx));
            }
            if priorities.memory {
                card = card.child(form::note(
                    tr(
                        cx,
                        "Memory-saving mods are prioritized on this device.",
                        "En este equipo se priorizan los mods que ahorran memoria.",
                    ),
                    cx,
                ));
            }
            if priorities.ticks {
                card = card.child(form::note(
                    tr(
                        cx,
                        "Game logic optimizations are prioritized on this CPU.",
                        "Con esta CPU se priorizan las optimizaciones de la lógica del juego.",
                    ),
                    cx,
                ));
            }
            return card;
        }
        let help = if matches!(self.optimization.hardware, HardwareChoice::Detected(_)) {
            tr(
                cx,
                "Hardware details are unavailable. General recommendations are still available.",
                "No se pudieron leer tus componentes. Puedes seguir con recomendaciones generales.",
            )
        } else {
            tr(
                cx,
                "You can let Noxmera read your CPU, GPU and total RAM to prioritize mods. The hardware details stay in this editor.",
                "Puedes permitir que Noxmera lea tu CPU, GPU y RAM total para priorizar mods. Los datos de hardware se quedan en este editor.",
            )
        };
        card.child(form::note(help, cx))
    }

    fn optimization_plan(&self, plan: &InstallPlan, cx: &mut Context<Self>) -> Div {
        let nvidium = plan.files.iter().any(|file| {
            NVIDIUM_PAIRS
                .iter()
                .any(|(version, _)| *version == file.choice.version)
        });
        let vulkan = plan.files.iter().any(|file| {
            vulkan_mod_release(&plan.compatibility.minecraft)
                .is_some_and(|(version, _)| version == file.choice.version)
        });
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(button(
                "optimization-cancel",
                tr(cx, "Cancel", "Cancelar"),
                self.busy,
                |this: &mut Self, _, cx| {
                    this.optimization.plan = None;
                    this.load_optimization_icons(cx);
                    cx.notify();
                },
                cx,
            ))
            .child(button(
                "optimization-install",
                if nvidium || vulkan {
                    tr(cx, "Install for testing", "Instalar para la prueba")
                } else {
                    tr(cx, "Install", "Instalar")
                },
                self.busy
                    || self.launching
                    || self.game.is_active(&self.name)
                    || plan.download_count() == 0,
                |this: &mut Self, _, cx| this.install_optimization(cx),
                cx,
            ));
        form::card(
            tr(cx, "Review installation", "Revisar instalación"),
            actions,
            cx,
        )
        .child(form::note(
            tr(
                cx,
                "Review the mods and required dependencies before installing.",
                "Revisa los mods y sus dependencias obligatorias antes de instalar.",
            ),
            cx,
        ))
        .when(nvidium, |card| card.child(form::note(
            tr(cx,
                "Before installing, confirm in Minecraft (F3) that it uses your GeForce GTX 16 or RTX with OpenGL. Turn off active shader packs for the test.",
                "Antes de instalar, confirma en Minecraft (F3) que usa tu GeForce GTX 16 o RTX con OpenGL. Desactiva los shaders para la prueba.",
            ),
            cx,
        )))
        .when(vulkan, |card| card.child(form::note(
            tr(cx,
                "Confirm that your active GPU and driver support Vulkan 1.2. Try this in a fresh instance and keep your usual modpack for comparison.",
                "Confirma que tu GPU activa y su controlador admiten Vulkan 1.2. Haz la prueba en una instancia nueva y conserva tu modpack habitual para comparar.",
            ),
            cx,
        )))
        .children(plan.files.iter().map(|file| {
            let status = if file.installed.is_some() {
                tr(cx, "Already installed", "Ya instalado")
            } else if file.dependency {
                tr(cx, "Dependency", "Dependencia")
            } else {
                tr(cx, "Add", "Añadir")
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(images::catalog_tile(
                    &file.choice.title,
                    self.optimization.icons.get(&file.choice.project),
                    px(28.),
                    cx,
                ))
                .child(form::note(
                    format!("{status} | {} | {}", file.choice.title, file.version_name),
                    cx,
                ))
        }))
    }
}

fn native_vulkan_card(cx: &gpui::App) -> Div {
    form::card(tr(cx, "Built-in Vulkan", "Vulkan integrado"), div(), cx)
        .child(form::note(
            tr(cx,
                "Try Vulkan in Minecraft's Video Settings and check the active API with F3. Compare with OpenGL using the same mods, world and render distance.",
                "Prueba Vulkan en los ajustes de vídeo de Minecraft y comprueba la API activa con F3. Compara con OpenGL usando los mismos mods, mundo y distancia de renderizado.",
            ),
            cx,
        ))
}
