//! Manual completion for files whose authors disable third-party downloads.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Div, div, px, rgb, uniform_list};

#[cfg(test)]
mod tests;

pub(super) fn pack_snapshot(
    store: &InstanceStore,
    summaries: &[noxmera_core::Instance],
) -> HashMap<Provider, std::collections::HashSet<String>> {
    let mut packs: HashMap<Provider, std::collections::HashSet<String>> = HashMap::new();
    for summary in summaries {
        if let Ok(document) = store.load(&summary.name) {
            if let Some((provider, project)) = pack_reference(&document.instance) {
                packs
                    .entry(provider)
                    .or_default()
                    .insert(project.to_owned());
            }
            if let Some(receipts) = document
                .instance
                .extra
                .get("noxmeraMergedPacks")
                .and_then(serde_json::Value::as_array)
            {
                for receipt in receipts.iter().take(256) {
                    let provider = match receipt["provider"].as_str() {
                        Some("modrinth") => Provider::Modrinth,
                        Some("curseforge") => Provider::CurseForge,
                        _ => continue,
                    };
                    if receipt["schema"] == 1
                        && receipt["release"].as_str().is_some_and(|s| !s.is_empty())
                        && let Some(project) = receipt["project"].as_str().filter(|s| !s.is_empty())
                    {
                        packs
                            .entry(provider)
                            .or_default()
                            .insert(project.to_owned());
                    }
                }
            }
        }
    }
    packs
}

pub(super) fn pack_reference(instance: &noxmera_core::Instance) -> Option<(Provider, &str)> {
    if !mod_catalog::modpack::is_installed(instance) {
        return None;
    }
    let provider = match instance.modpack_provider.as_deref()? {
        "modrinth" => Provider::Modrinth,
        "curseforge" => Provider::CurseForge,
        _ => return None,
    };
    Some((provider, instance.modpack_id.as_deref()?))
}

impl ModBrowser {
    pub(super) fn modpack_finished(
        &mut self,
        result: Result<pack_icons::InstalledPack, String>,
        cx: &mut Context<Self>,
    ) {
        self.pack_success = None;
        match result {
            Ok(mut installed) => {
                installed.apply_icon_snapshot(self.store.clone(), cx);
                let instance = installed.instance;
                if let Some((provider, project)) = pack_reference(&instance)
                    && let Some(explorer) = &mut self.explorer
                {
                    explorer
                        .installed_packs
                        .entry(provider)
                        .or_default()
                        .insert(project.to_owned());
                }
                cx.emit(BrowserEvent::Installed(1, None));
                self.refresh_instances(cx);
                self.status = None;
                self.pack_success = Some(crate::i18n::localized_format!(
                    cx,
                    "Modpack installed: {name}. Ready in Instances.",
                    "Modpack instalado: {name}. Disponible en Instancias.",
                    name = instance.name
                ));
                if installed.icon_warning {
                    self.status = Some(crate::i18n::localized_format!(
                        cx,
                        "Modpack installed: {name}. Its icon could not be saved.",
                        "Modpack instalado: {name}. No se pudo guardar su icono.",
                        name = instance.name
                    ));
                }
            }
            Err(error) => self.status = Some(crate::i18n::catalog_error(cx, &error)),
        }
    }

    pub(super) fn render_pack_success(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let message = self.pack_success.as_ref()?;
        let p = theme::palette(cx);
        Some(crate::ui::motion::notice(
            message,
            div()
                .id("modpack-install-success")
                .debug_selector(|| "modpack-install-success".into())
                .role(gpui::Role::Status)
                .aria_label(message.clone())
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.action))
                .child(crate::i18n::shown(cx, &message)),
            cx,
        ))
    }

    /// Import → a modpack file from disk: installs it with this catalog's progress,
    /// manual CurseForge files and finish screen. No catalog project behind it.
    pub fn install_local_modpack(
        &mut self,
        path: std::path::PathBuf,
        kind: mod_catalog::modpack::LocalModpack,
        cx: &mut Context<Self>,
    ) {
        if self.working {
            self.status = Some(crate::i18n::localized_format!(
                cx,
                "Wait for the current download to finish.",
                "Espera a que termine la descarga en curso."
            ));
            cx.notify();
            return;
        }
        let store = self.store.clone();
        match kind {
            mod_catalog::modpack::LocalModpack::Modrinth => {
                let renderer = cx.svg_renderer();
                self.start_download(
                    move |control, progress| async move {
                        let instance = mod_catalog::modpack::install_local(
                            store.clone(),
                            path,
                            control,
                            progress,
                        )
                        .await?;
                        Ok(pack_icons::attach(store, instance, None, renderer).await)
                    },
                    |this, result, cx| this.modpack_finished(result, cx),
                    cx,
                );
            }
            mod_catalog::modpack::LocalModpack::CurseForge => {
                let Some(api) = self.api.clone() else {
                    return;
                };
                self.start_download(
                    move |control, progress| {
                        mod_catalog::modpack::prepare_local_curseforge(
                            api, store, path, control, progress,
                        )
                    },
                    |this, result, cx| match result {
                        Ok(pack) => this.accept_curseforge_pack(pack, cx),
                        Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
                    },
                    cx,
                );
            }
        }
    }

    pub(super) fn accept_curseforge_pack(
        &mut self,
        pack: mod_catalog::modpack::PreparedCurseForgePack,
        cx: &mut Context<Self>,
    ) {
        if pack.missing_files().is_empty() {
            self.manual_all.clear();
            self.manual_tried.clear();
            self.manual_watch = None;
            if let Some(workspace) = self.merge_workspace.take() {
                self.start_download(
                    move |control, progress| async move {
                        let instance = pack.install(control, progress).await?;
                        Ok((workspace, instance))
                    },
                    |this, result, cx| match result {
                        Ok((workspace, instance)) => this.review_merge(workspace, instance, cx),
                        Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
                    },
                    cx,
                );
                return;
            }
            let icon = pack.icon_url().map(str::to_owned);
            let store = self.store.clone();
            let renderer = cx.svg_renderer();
            self.start_download(
                move |control, progress| async move {
                    let instance = pack.install(control, progress).await?;
                    Ok(pack_icons::attach(store, instance, icon, renderer).await)
                },
                |this, result, cx| this.modpack_finished(result, cx),
                cx,
            );
        } else {
            if self.manual_all.is_empty() {
                self.manual_all = pack.missing_files().to_vec();
                self.manual_scroll = UniformListScrollHandle::new();
            }
            self.pending_pack = Some(pack);
            self.working = true;
            self.status = None;
            if self.manual_watch.is_none() {
                self.start_manual_watch(cx);
            }
        }
        cx.notify();
    }

    /// While the pack waits for browser downloads, pick matching files up from
    /// Downloads by themselves (size first, then the pack's own SHA-1 check).
    fn start_manual_watch(&mut self, cx: &mut Context<Self>) {
        let downloads = self.store.paths().downloads();
        self.manual_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                // Nothing to look for while busy; stop once the pack is gone.
                let Ok(Some((sizes, tried))) = this.update(cx, |this, _| {
                    if this.pending_pack.is_none() {
                        this.manual_all.clear();
                        this.manual_tried.clear();
                        return None;
                    }
                    let sizes = if this.download_control.is_some() {
                        vec![]
                    } else {
                        this.pending_pack
                            .as_ref()
                            .map(|p| p.missing_sizes())
                            .unwrap_or_default()
                    };
                    Some((sizes, this.manual_tried.clone()))
                }) else {
                    break;
                };
                if sizes.is_empty() {
                    continue;
                }
                let folder = downloads.clone();
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        std::fs::read_dir(folder)
                            .into_iter()
                            .flatten()
                            .flatten()
                            .filter_map(|entry| {
                                let size = entry.metadata().ok().filter(|m| m.is_file())?.len();
                                let path = entry.path();
                                (sizes.contains(&size) && !tried.contains(&(path.clone(), size)))
                                    .then_some((path, size))
                            })
                            .take(64)
                            .collect::<Vec<_>>()
                    })
                    .await;
                if found.is_empty() {
                    continue;
                }
                let _ = this.update(cx, |this, cx| {
                    if this.pending_pack.is_none() || this.download_control.is_some() {
                        return;
                    }
                    this.manual_tried.extend(found.iter().cloned());
                    let paths = found.into_iter().map(|(path, _)| path).collect();
                    this.add_manual_pack_files_quiet(paths, true, cx);
                });
            }
        }));
    }

    pub(super) fn choose_manual_pack_files(&mut self, cx: &mut Context<Self>) {
        if self.pending_pack.is_none() || self.download_control.is_some() {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(
                crate::i18n::localized_format!(
                    cx,
                    "Select downloaded files",
                    "Seleccionar archivos descargados"
                )
                .into(),
            ),
        });
        // Keep the pending pack while the native chooser is open, including cancellation.
        self.operation = Some(cx.spawn(async move |this, cx| {
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => this.add_manual_pack_files(paths, cx),
                Ok(Ok(None)) => {}
                _ => {
                    this.status = Some(crate::i18n::localized_format!(
                        cx,
                        "Could not select files.",
                        "No se pudieron seleccionar los archivos."
                    ));
                    cx.notify();
                }
            });
        }));
    }

    fn add_manual_pack_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.add_manual_pack_files_quiet(paths, false, cx);
    }

    /// `quiet`: files found by the Downloads watcher; one that does not match the
    /// pack (same size, other file) is not reported as an error.
    fn add_manual_pack_files_quiet(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        quiet: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mut pack) = self.pending_pack.take() else {
            return;
        };
        self.start_download(
            move |control, progress| async move {
                let result = pack.add_files(paths, control.clone(), progress).await;
                if control.is_aborted() {
                    return Err(mod_catalog::DOWNLOAD_ABORTED.into());
                }
                Ok((pack, result))
            },
            move |this, result, cx| match result {
                Ok((pack, result)) => {
                    this.accept_curseforge_pack(pack, cx);
                    if let Err(error) = result
                        && !quiet
                    {
                        this.status = Some(crate::i18n::catalog_error(cx, &error));
                    }
                }
                Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
            },
            cx,
        );
    }

    /// The pack's manual files: every row stays, arrived ones are marked.
    fn manual_rows(&self) -> Vec<(mod_catalog::modpack::ManualFile, bool)> {
        let Some(pack) = self.pending_pack.as_ref() else {
            return vec![];
        };
        let missing = pack.missing_files();
        let all = if self.manual_all.is_empty() {
            missing
        } else {
            &self.manual_all
        };
        all.iter()
            .map(|file| {
                let done = !missing.iter().any(|m| m.name == file.name);
                (file.clone(), done)
            })
            .collect()
    }

    pub(super) fn manual_pack_panel(&self, cx: &mut Context<Self>) -> Div {
        let pack = self.pending_pack.as_ref().unwrap();
        let p = theme::palette(cx);
        let rows = self.manual_rows().len();
        let folder = crate::ui::path_display::display(&self.store.paths().downloads());
        let title = crate::i18n::localized_format!(
            cx,
            "Complete download | {name}",
            "Completar descarga | {name}",
            name = pack.title()
        );
        let explanation = crate::i18n::localized_format!(
            cx,
            "The authors of these files only allow downloading them from the browser. Open each page and download the file: Noxmera picks it up from {folder} by itself (or select it here). The pack installs when every file is verified.",
            "Los autores de estos archivos solo permiten bajarlos desde el navegador. Abre cada página y descarga el archivo: Noxmera lo recoge solo de {folder} (o selecciónalo aquí). El modpack se instala cuando estén todos verificados.",
            folder = folder
        );
        let remaining = crate::i18n::localized_format!(
            cx,
            "{count} files remaining",
            "Faltan {count} archivos",
            count = pack.missing_files().len()
        );
        let files = uniform_list(
            "curseforge-manual-files",
            rows,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let rows = this.manual_rows();
                range
                    .filter_map(|index| {
                        let (file, done) = rows.get(index)?;
                        Some(manual_row(index, file, *done, cx))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .with_tracked_scrollbars(&self.manual_scroll)
        .flex_1()
        .min_h_0();
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(gpui::FontWeight::BOLD).child(title))
            .child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .child(explanation),
            )
            .child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(remaining),
            )
            .child(files)
    }
}

fn manual_row(
    index: usize,
    file: &mod_catalog::modpack::ManualFile,
    done: bool,
    cx: &mut Context<ModBrowser>,
) -> Div {
    let p = theme::palette(cx);
    let url = file.url.clone();
    let row = div()
        .h(px(44.))
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(rgb(p.border))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(rgb(if done { p.muted } else { p.text }))
                .child(file.name.clone()),
        );
    if done {
        row.child(
            div()
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(crate::checker_window::success(&p)))
                .child(crate::i18n::localized_format!(
                    cx,
                    "Downloaded ✓",
                    "Descargado ✓"
                )),
        )
    } else {
        row.child(
            button(
                ("curseforge-manual-link", index),
                crate::i18n::localized_format!(cx, "Download", "Descargar"),
                false,
                move |_, _, cx| {
                    if mod_catalog::safe_project_link(&url) {
                        cx.open_url(&url);
                    }
                },
                cx,
            )
            .map(view::compact_action),
        )
    }
}
