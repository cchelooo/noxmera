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

        // The order and the batch depend on the hardware, read in a moment.
        let reading = self.optimization.hardware.is_none();
        let blocked = self.busy || reading || self.launching || self.game.is_active(&self.name);
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.hardware_card(cx))
            .children(self.change_card(blocked, cx));
        if let Some(error) = &self.optimization.error {
            body = body.child(form::note(crate::i18n::catalog_error(cx, error), cx));
            let together = self.optimization.suggestions.as_ref().is_some_and(|data| {
                data.rows.iter().filter(|row| row.update.is_some()).count() > 1
            });
            if together {
                body = body.child(form::note(
                    tr(
                        cx,
                        "Some mods only work if they are updated together: try Update all.",
                        "Algunos mods solo funcionan si se actualizan a la vez: prueba Actualizar todos.",
                    ),
                    cx,
                ));
            }
        }
        let mut buttons = div().flex().flex_wrap().gap_2().child(button(
            "optimization-refresh",
            tr(cx, "Refresh", "Refrescar"),
            self.busy,
            |this: &mut Self, _, cx| this.refresh_optimization(cx),
            cx,
        ));
        let priorities = Priorities::from_hardware(self.optimization.detected());
        let mut rows: Vec<_> = self
            .optimization
            .suggestions
            .iter()
            .filter(|_| !reading)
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
                |this: &mut Self, _, cx| this.review_optimization(Review::Missing, cx),
                cx,
            ));
        }
        if rows
            .iter()
            .filter(|(_, status)| matches!(status, Status::Outdated(..)))
            .count()
            > 1
        {
            buttons = buttons.child(button(
                "optimization-update-all",
                tr(cx, "Update all", "Actualizar todos"),
                blocked,
                |this: &mut Self, _, cx| this.review_optimization(Review::Updates, cx),
                cx,
            ));
        }
        let mut card = form::card(tr(cx, "Recommended mods", "Mods recomendados"), buttons, cx);
        if rows.is_empty() {
            let message = if self.busy || reading {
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
                    "Algunas versiones no se pudieron comprobar. Pulsa Refrescar para reintentar.",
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
            let details = match &status {
                Status::Outdated(file, release) => format!(
                    "{} | {file} → {}",
                    tr(cx, "Newer version", "Versión más nueva"),
                    release.name
                ),
                Status::Rival(files, _) => format!(
                    "{} | {}",
                    tr(cx, "Replaces", "Reemplaza a"),
                    files.join(", ")
                ),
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
                .when(
                    matches!(
                        status,
                        Status::Available(_) | Status::Outdated(..) | Status::Rival(..)
                    ),
                    |row| {
                        row.child(
                            button(
                                SharedString::from(format!("optimization-download-{id}")),
                                match status {
                                    Status::Outdated(..) => tr(cx, "Update", "Actualizar"),
                                    Status::Rival(..) => tr(cx, "Replace", "Reemplazar"),
                                    _ if experimental => tr(cx, "Review test", "Revisar prueba"),
                                    _ => tr(cx, "Download", "Descargar"),
                                },
                                blocked,
                                move |this: &mut Self, _, cx| {
                                    this.review_optimization(Review::One(id), cx)
                                },
                                cx,
                            )
                            .debug_selector(move || format!("optimization-download-{id}")),
                        )
                    },
                );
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
        let hardware = self.optimization.detected();
        let title = if hardware.is_some() {
            tr(
                cx,
                "Recommendations for your hardware",
                "Recomendaciones para tu hardware",
            )
        } else {
            tr(cx, "General recommendations", "Recomendaciones generales")
        };
        let card = form::card(title, self.copy_controls(cx), cx);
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
                        hardware.gpu_names()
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
            let graphics = crate::hardware::gpu::summary(&hardware.gpus, &hardware.cpus);
            if graphics.driver_refused {
                card = card.child(form::note(
                    tr(
                        cx,
                        "Sodium does not start with this graphics driver. Update it from the maker's website to use it.",
                        "Sodium no arranca con este controlador gráfico. Actualízalo desde la web del fabricante para usarlo.",
                    ),
                    cx,
                ));
            }
            if graphics.missing_driver {
                card = card.child(form::note(
                    tr(
                        cx,
                        "Your graphics use Windows' basic driver. Install the maker's driver for Minecraft to run well.",
                        "Tus gráficos usan el controlador básico de Windows. Instala el del fabricante para que Minecraft funcione bien.",
                    ),
                    cx,
                ));
            }
            return card;
        }
        let help = if self.optimization.hardware.is_some() {
            tr(
                cx,
                "Hardware details are unavailable, so these recommendations work on any computer.",
                "No se pudieron leer tus componentes: estas recomendaciones sirven para cualquier equipo.",
            )
        } else {
            tr(cx, "Reading your hardware…", "Leyendo tus componentes…")
        };
        card.child(form::note(help, cx))
    }

    /// «Duplicate instance», or the copy's progress with Cancel.
    fn copy_controls(&self, cx: &mut Context<Self>) -> Div {
        let Some(copying) = &self.optimization.copying else {
            return div().child(
                button(
                    "optimization-duplicate",
                    tr(cx, "Duplicate instance", "Duplicar instancia"),
                    self.busy || self.launching || self.game.is_active(&self.name),
                    |this: &mut Self, _, cx| this.duplicate_for_testing(cx),
                    cx,
                )
                .debug_selector(|| "optimization-duplicate".into()),
            );
        };
        let fraction = (copying.progress.total_files > 0).then(|| copying.progress.fraction());
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                crate::ui::progress::bar("optimization-copy", fraction, cx)
                    .w(px(160.))
                    .flex_shrink_0(),
            )
            .child(button(
                "optimization-copy-cancel",
                tr(cx, "Cancel", "Cancelar"),
                false,
                |this: &mut Self, _, _| {
                    if let Some(copying) = &this.optimization.copying {
                        copying.cancel();
                    }
                },
                cx,
            ))
    }

    /// What the last change did, with Undo.
    fn change_card(&self, blocked: bool, cx: &mut Context<Self>) -> Option<Div> {
        let change = self.optimization.suggestions.as_ref()?.change.as_ref()?;
        let id = change.id;
        let controls = div().child(
            button(
                "optimization-undo",
                tr(cx, "Undo", "Deshacer"),
                blocked,
                move |this: &mut Self, _, cx| this.undo_optimization(id, cx),
                cx,
            )
            .debug_selector(|| "optimization-undo".into()),
        );
        let mut card = form::card(tr(cx, "Last change", "Último cambio"), controls, cx);
        for (label, files) in [
            (tr(cx, "Added", "Añadido"), &change.added),
            (tr(cx, "Replaced", "Reemplazado"), &change.replaced),
            (tr(cx, "Disabled", "Desactivado"), &change.disabled),
        ] {
            if !files.is_empty() {
                card = card.child(form::note(format!("{label} | {}", files.join(", ")), cx));
            }
        }
        Some(card)
    }

    fn optimization_plan(&self, plan: &InstallPlan, cx: &mut Context<Self>) -> Div {
        let planned = |id| {
            self.optimization
                .suggestions
                .as_ref()
                .and_then(|suggestions| suggestions.release_of(id))
                .is_some_and(|release| {
                    plan.files
                        .iter()
                        .any(|file| file.choice.version == release.id)
                })
        };
        let (nvidium, vulkan) = (planned("nvidium"), planned("vulkanmod"));
        let leaving = plan.optimization.clone().unwrap_or_default();
        let (modpack, linked) = self
            .optimization
            .suggestions
            .as_ref()
            .map_or((false, false), |data| (data.modpack, data.linked));
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(self.copy_controls(cx))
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
        .when(!leaving.disabled.is_empty(), |card| card.child(form::note(
            tr(cx,
                "The mods it disables stay in the folder. Their own features, such as OptiFine's shaders and zoom, stop working until you undo the change.",
                "Los mods que desactiva siguen en la carpeta. Sus funciones propias, como los shaders y el zoom de OptiFine, dejan de funcionar hasta que deshagas el cambio.",
            ),
            cx,
        )))
        .when(!leaving.is_empty() && modpack, |card| card.child(form::note(
            tr(cx,
                "This instance comes from a modpack, whose author chose these versions. Changing them can hold back its next update.",
                "Esta instancia viene de un modpack y su autor eligió estas versiones. Cambiarlas puede frenar su próxima actualización.",
            ),
            cx,
        )))
        .when(!leaving.is_empty() && linked, |card| card.child(form::note(
            tr(cx,
                "This instance is linked to Global. Changing a shared mod counts as your own change and can hold back its updates: try it in a copy first.",
                "Esta instancia está vinculada a Global. Cambiar un mod compartido cuenta como un cambio tuyo y puede frenar sus actualizaciones: pruébalo antes en una copia.",
            ),
            cx,
        )))
        .children([
            (tr(cx, "Replaces", "Reemplaza"), &leaving.replaced),
            (tr(cx, "Disables", "Desactiva"), &leaving.disabled),
        ].into_iter().filter(|(_, files)| !files.is_empty()).map(|(label, files)| {
            form::note(format!("{label} | {}", files.join(", ")), cx)
        }))
        .when(nvidium, |card| card.child(form::note(
            tr(cx,
                "Before installing, confirm in Minecraft (F3) that it uses your NVIDIA GPU with OpenGL; from 26.2, choose OpenGL in Video Settings. Turn off active shader packs for the test.",
                "Antes de instalar, confirma en Minecraft (F3) que usa tu NVIDIA con OpenGL; desde la 26.2, elige OpenGL en los ajustes de vídeo. Desactiva los shaders para la prueba.",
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
