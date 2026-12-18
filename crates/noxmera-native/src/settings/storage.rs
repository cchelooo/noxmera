//! Settings → Storage: download caches, their limit and the size of each instance.
use super::*;

impl Settings {
    /// Measures the download caches and every instance in the background.
    pub(super) fn refresh_cache(&mut self, cx: &mut Context<Self>) {
        let paths = noxmera_core::LauncherPaths::new(&self.root);
        let store = noxmera_core::InstanceStore::new(self.paths.clone());
        self.cache_busy = true;
        self.cache_task = Some(cx.spawn(async move |this, cx| {
            let (usage, instances) = cx
                .background_executor()
                .spawn(async move {
                    (
                        noxmera_core::cache::usage(&paths),
                        noxmera_core::disk_usage::instances(&store),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cache_busy = false;
                this.cache_usage = usage.ok();
                this.instance_usage = instances.ok();
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Removes rotated game logs (`logs/*.log.gz`) of every instance.
    pub(super) fn clear_old_logs(&mut self, cx: &mut Context<Self>) {
        if self.cache_busy {
            return;
        }
        let store = noxmera_core::InstanceStore::new(self.paths.clone());
        self.cache_busy = true;
        self.cache_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let removed = noxmera_core::disk_usage::clear_old_logs(&store)?;
                    Ok::<_, String>((removed, noxmera_core::disk_usage::instances(&store)?))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cache_busy = false;
                match result {
                    Ok((removed, usage)) => {
                        this.instance_usage = Some(usage);
                        this.error = false;
                        this.message = Some(
                            crate::i18n::localized_format!(
                                cx,
                                "Old logs removed: {} freed.",
                                "Logs antiguos borrados: se liberaron {}.",
                                storage_size(removed.bytes)
                            )
                            .into(),
                        );
                    }
                    Err(error) => {
                        this.error = true;
                        this.message = Some(crate::i18n::message(cx, &error).into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn open_instance_folder(&mut self, name: String, cx: &mut Context<Self>) {
        let store = noxmera_core::InstanceStore::new(self.paths.clone());
        let url = store
            .directory(&name)
            .map_err(|e| e.to_string())
            .and_then(|path| {
                gpui::http_client::Url::from_file_path(path)
                    .map_err(|_| "No se pudo abrir la carpeta de la instancia".to_owned())
            });
        match url {
            Ok(url) => cx.open_url(url.as_str()),
            Err(error) => {
                self.error = true;
                self.message = Some(crate::i18n::message(cx, &error).into());
                cx.notify();
            }
        }
    }
    pub(super) fn clear_cache(&mut self, cx: &mut Context<Self>) {
        if self.cache_busy {
            return;
        }
        let paths = noxmera_core::LauncherPaths::new(&self.root);
        self.cache_busy = true;
        self.cache_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let removed = noxmera_core::cache::clear(&paths)?;
                    Ok::<_, String>((removed, noxmera_core::cache::usage(&paths)?))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cache_busy = false;
                match result {
                    Ok((removed, usage)) => {
                        this.cache_usage = Some(usage);
                        this.error = false;
                        this.message = Some(
                            crate::i18n::localized_format!(
                                cx,
                                "Cache cleared: {} freed.",
                                "Caché vaciada: se liberaron {}.",
                                storage_size(removed.bytes)
                            )
                            .into(),
                        );
                    }
                    Err(error) => {
                        this.error = true;
                        this.message = Some(crate::i18n::message(cx, &error).into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Download caches: size, automatic limit and manual cleanup.
    pub(super) fn storage(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        use noxmera_core::cache::LIMITS_MB;
        let usage = match &self.cache_usage {
            Some(usage) => crate::i18n::localized_format!(
                cx,
                "{} (mods and packs {} | Global {})",
                "{} (mods y packs {} | Global {})",
                storage_size(usage.total()),
                storage_size(usage.content),
                storage_size(usage.global)
            ),
            None => tr(cx, "Measuring…", "Calculando…").to_string(),
        };
        let limit = self.draft.cache_limit_mb;
        let next = LIMITS_MB
            [(LIMITS_MB.iter().position(|v| *v == limit).unwrap_or(0) + 1) % LIMITS_MB.len()];
        let limit_label = if limit == 0 {
            tr(cx, "Unlimited", "Sin límite").to_string()
        } else {
            storage_size(limit * 1024 * 1024)
        };
        let column = crate::ui::typography::label_column(
            cx,
            [
                tr(cx, "Download cache", "Caché de descargas").as_ref(),
                tr(cx, "Cache limit", "Límite de la caché").as_ref(),
            ],
            140.,
        );
        let line = |label: SharedString, control: gpui::AnyElement| {
            div()
                .flex()
                .gap_3()
                .when(compact, |row| row.flex_col())
                .when(!compact, |row| row.items_center())
                .child(div().w(column).flex_shrink_0().child(label))
                .child(control)
        };
        section(cx, tr(cx, "Storage", "Almacenamiento"))
            .child(line(
                tr(cx, "Download cache", "Caché de descargas"),
                div().child(usage).into_any_element(),
            ))
            .child(line(
                tr(cx, "Cache limit", "Límite de la caché"),
                button("settings-cache-limit", limit_label, self.busy, move |this, _, cx| {
                    this.draft.cache_limit_mb = next;
                    this.changed(cx);
                }, cx)
                .w(px(140.))
                .into_any_element(),
            ))
            .child(button(
                "settings-cache-clear",
                tr(cx, "Clear cache", "Vaciar caché"),
                self.busy || self.cache_busy,
                |this: &mut Self, _, cx| this.clear_cache(cx),
                cx,
            ))
            .child(note(
                cx,
                "Copies of downloaded mods, packs and Global files speed up new installs; they are downloaded again when needed. Above the limit, the files unused for the longest are removed automatically.",
                "Las copias de mods, packs y archivos de Global descargados aceleran las instalaciones nuevas; se vuelven a descargar si hacen falta. Al superar el límite se borran solos los que llevan más tiempo sin usarse.",
            ))
            .child(self.instance_storage(compact, cx))
    }
    /// Size of each instance by kind of data, with its folder and log cleanup.
    pub(super) fn instance_storage(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = crate::theme::palette(cx);
        let muted = |text: SharedString| {
            div()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(text)
        };
        let mut list = div()
            .debug_selector(|| "settings-instance-storage".into())
            .flex()
            .flex_col()
            .gap_2()
            .pt_2()
            .child(div().text_size(crate::ui::typography::sm()).child(tr(
                cx,
                "Instances",
                "Instancias",
            )));
        let Some(usage) = &self.instance_usage else {
            return list.child(crate::ui::progress::loading(
                "settings-storage-loading",
                tr(cx, "Measuring…", "Calculando…"),
                cx,
            ));
        };
        if usage.is_empty() {
            return list.child(muted(tr(
                cx,
                "No instances yet.",
                "Todavía no hay instancias.",
            )));
        }
        let total: u64 = usage.iter().map(|u| u.total()).sum();
        let old_logs: u64 = usage.iter().map(|u| u.old_logs).sum();
        let summary = if usage.len() == 1 {
            crate::i18n::localized_format!(
                cx,
                "{} in 1 instance",
                "{} en 1 instancia",
                storage_size(total)
            )
        } else {
            crate::i18n::localized_format!(
                cx,
                "{} in {} instances",
                "{} en {} instancias",
                storage_size(total),
                usage.len()
            )
        };
        list = list.child(muted(summary.into()));
        for (index, instance) in usage.iter().enumerate() {
            let parts = [
                (instance.worlds, tr(cx, "Worlds", "Mundos")),
                (instance.mods, "Mods".into()),
                (instance.packs, "Packs".into()),
                (instance.screenshots, tr(cx, "Screenshots", "Capturas")),
                (instance.logs, "Logs".into()),
                (instance.other, tr(cx, "Other", "Otros")),
            ];
            // Only parts of at least 1 MB, so small configs do not clutter the line.
            let detail = parts
                .iter()
                .filter(|(bytes, _)| *bytes >= 1024 * 1024)
                .map(|(bytes, label)| format!("{label} {}", storage_size(*bytes)))
                .collect::<Vec<_>>()
                .join(" | ");
            let name = instance.name.clone();
            list = list.child(
                div()
                    .flex()
                    .gap_3()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(instance.name.clone()),
                                    )
                                    .child(
                                        div().flex_shrink_0().child(storage_size(instance.total())),
                                    ),
                            )
                            .child(muted(detail.into()).truncate()),
                    )
                    .child(crate::ui::button::compact_button(
                        ("settings-open-instance", index),
                        tr(cx, "Open folder", "Abrir carpeta"),
                        self.busy,
                        move |this: &mut Self, _, cx| this.open_instance_folder(name.clone(), cx),
                        cx,
                    )),
            );
        }
        list.child(button(
            "settings-clear-old-logs",
            crate::i18n::localized_format!(
                cx,
                "Delete old logs ({})",
                "Borrar logs antiguos ({})",
                storage_size(old_logs)
            ),
            self.busy || self.cache_busy || old_logs == 0,
            |this: &mut Self, _, cx| this.clear_old_logs(cx),
            cx,
        ))
        .child(note(
            cx,
            "Old logs are the compressed game logs (.log.gz) Minecraft keeps from past sessions; the latest log and crash reports stay. Worlds and screenshots are never deleted here.",
            "Los logs antiguos son los registros comprimidos (.log.gz) que Minecraft guarda de sesiones anteriores; el último log y los informes de crash se conservan. Aquí nunca se borran mundos ni capturas.",
        ))
    }
}
/// `2.7 GB`, `502 MB` for storage sizes (binary units, as Windows shows them).
pub(super) fn storage_size(bytes: u64) -> String {
    const GB: f64 = 1024. * 1024. * 1024.;
    let value = bytes as f64;
    if value >= GB {
        let text = format!("{:.1}", value / GB);
        format!("{} GB", text.trim_end_matches(".0"))
    } else {
        format!("{} MB", (value / 1024. / 1024.).round())
    }
}
