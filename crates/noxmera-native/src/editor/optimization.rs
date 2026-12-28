//! The Optimization page: suggests performance mods for this computer and installs them.
use super::{InstanceEditor, settings_view::tr};
use crate::{hardware::Hardware, images, ui::button::button, ui::panels as form};
use futures::{StreamExt, stream};
use gpui::{App, Context, Div, RenderImage, SharedString, Task, div, prelude::*, px};
use noxmera_core::{
    mod_catalog::{self, CatalogApi, ChosenMod, Compatibility, InstallPlan, Provider, Release},
    mods::{
        InstalledModIds, Leaving, ModChange, ModStore, is_enabled, review::fabric_version_matches,
    },
};
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
pub(super) struct Optimization {
    /// Read once per launcher run, when the page first opens. `None` until it answers.
    hardware: Option<Arc<Hardware>>,
    hardware_task: Option<Task<()>>,
    suggestions: Option<Suggestions>,
    plan: Option<InstallPlan>,
    error: Option<String>,
    icons: HashMap<String, Arc<RenderImage>>,
    icon_task: Option<Task<()>>,
    copying: Option<changes::Copying>,
}

impl Optimization {
    /// What was read, if anything could be.
    fn detected(&self) -> Option<&Hardware> {
        self.hardware
            .as_deref()
            .filter(|hardware| hardware.has_details())
    }
    pub(super) fn hide(&mut self, cx: &mut App) {
        self.plan = None;
        self.icon_task = None;
        for (_, image) in self.icons.drain() {
            images::release(image, cx);
        }
    }
}

#[derive(Default)]
struct Suggestions {
    installed: InstalledModIds,
    rows: Vec<Suggestion>,
    unavailable: bool,
    /// The newest change that can be undone.
    change: Option<ModChange>,
    /// Installed from a catalog modpack / linked to a Global instance.
    modpack: bool,
    linked: bool,
}

impl Suggestions {
    /// The release a row would install, e.g. the Nvidium build found for this version.
    fn release_of(&self, id: &str) -> Option<&Release> {
        self.rows
            .iter()
            .find(|row| row.candidate.id == id)
            .and_then(|row| row.release.as_ref())
    }
}

struct Suggestion {
    candidate: Candidate,
    release: Option<Release>,
    /// A newer stable release than the file installed.
    update: Option<Release>,
    blocked_by: Option<String>,
}

#[derive(Clone, Copy)]
struct Candidate {
    title: &'static str,
    project: &'static str,
    id: &'static str,
    benefit: Benefit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Benefit {
    Memory,
    Ticks,
    Draw,
    Startup,
    Renderer,
    Culling,
    Background,
    NvidiaTerrain,
    Vulkan,
}

impl Benefit {
    fn description(self, cx: &gpui::App) -> SharedString {
        match self {
            Self::Memory => tr(
                cx,
                "Reduces memory used by Minecraft.",
                "Reduce la memoria que usa Minecraft.",
            ),
            Self::Ticks => tr(
                cx,
                "Optimizes game logic in local worlds.",
                "Optimiza la lógica del juego en mundos locales.",
            ),
            Self::Draw => tr(
                cx,
                "Reduces client rendering work.",
                "Reduce el trabajo de renderizado del cliente.",
            ),
            Self::Startup => tr(
                cx,
                "Improves loading and memory use.",
                "Optimiza la carga y el uso de memoria.",
            ),
            Self::Renderer => tr(
                cx,
                "Optimizes terrain rendering on supported graphics drivers.",
                "Optimiza el renderizado del terreno con controladores compatibles.",
            ),
            Self::Culling => tr(
                cx,
                "Skips more hidden block and item faces.",
                "Evita dibujar más caras ocultas de bloques y objetos.",
            ),
            Self::Background => tr(
                cx,
                "Reduces resource use when Minecraft is in the background or running on battery.",
                "Reduce el consumo cuando Minecraft está en segundo plano o funciona con batería.",
            ),
            Self::NvidiaTerrain => tr(
                cx,
                "Extends Sodium's terrain renderer on supported NVIDIA GPUs in OpenGL.",
                "Amplía el renderizado de terreno de Sodium en GPU NVIDIA compatibles con OpenGL.",
            ),
            Self::Vulkan => tr(
                cx,
                "Replaces the renderer in a test instance with Vulkan 1.2 support.",
                "Cambia el motor gráfico de una instancia de prueba con soporte para Vulkan 1.2.",
            ),
        }
    }
}

mod changes;
mod rules;
mod view;
use changes::Review;
use rules::*;

impl InstanceEditor {
    fn load_optimization_icons(&mut self, cx: &mut Context<Self>) {
        let optimization = &mut self.optimization;
        optimization.icon_task = None;
        let mut projects = HashMap::new();
        if let Some(suggestions) = &optimization.suggestions {
            for row in &suggestions.rows {
                if row.release.is_some()
                    || row.blocked_by.is_some()
                    || suggestions
                        .installed
                        .iter()
                        .any(|(file, ids)| row.candidate.matches(file, ids))
                {
                    projects.insert(row.icon_project().to_owned(), None);
                }
            }
        }
        if let Some(plan) = &optimization.plan {
            projects.extend(
                plan.files
                    .iter()
                    .map(|file| (file.choice.project.clone(), file.choice.icon.clone())),
            );
        }
        optimization.icons.retain(|project, image| {
            if projects.contains_key(project) {
                true
            } else {
                images::release(image.clone(), cx);
                false
            }
        });
        projects.retain(|project, _| !optimization.icons.contains_key(project));
        if projects.is_empty() {
            return;
        }
        let api = CatalogApi::new(self.store.paths());
        let (sender, mut events) = tokio::sync::mpsc::channel(2);
        let mut request = self.runtime.spawn(async move {
            let mut pending = stream::iter(projects)
                .map(|(project, url)| {
                    let api = &api;
                    async move {
                        let url = match url {
                            Some(url) => Some(url),
                            None => api
                                .project_info(Provider::Modrinth, &project)
                                .await
                                .ok()
                                .and_then(|metadata| metadata.icon),
                        };
                        let image = match url {
                            Some(url) => images::catalog_icon(&url).await.ok(),
                            None => None,
                        };
                        (project, image)
                    }
                })
                .buffer_unordered(2);
            while let Some((project, image)) = pending.next().await {
                if let Some(image) = image
                    && sender.send((project, image)).await.is_err()
                {
                    break;
                }
            }
        });
        optimization.icon_task = Some(cx.spawn(async move |this, cx| {
            while let Some((project, image)) = events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.optimization.icons.insert(
                            project,
                            Arc::new(RenderImage::new([image::Frame::new(image)])),
                        );
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = (&mut request.handle).await;
        }));
    }

    fn show_optimization_error(&mut self, action: &str, error: String) {
        log::warn!("Optimization {action} failed: {error}");
        self.optimization.error = Some(error);
        self.settings_scroll = gpui::ScrollHandle::new();
    }

    pub(super) fn open_optimization(&mut self, cx: &mut Context<Self>) {
        self.inspect_hardware(cx);
        self.refresh_optimization(cx);
    }

    fn refresh_optimization(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let compatibility = Compatibility::from_instance(&editor.document.instance);
        let loader_version = editor.document.instance.loader_version.clone();
        if self.busy || !compatibility.can_install() {
            return;
        }
        let modpack = mod_catalog::modpack::is_installed(&editor.document.instance);
        let mods = ModStore::new(self.store.clone(), self.name.clone());
        let (store, name) = (self.store.clone(), self.name.clone());
        let api = CatalogApi::new(self.store.paths());
        self.optimization.error = None;
        self.optimization.suggestions = None;
        self.optimization.plan = None;
        self.busy = true;
        let mut request = self.runtime.spawn(async move {
            let scan = mods.clone();
            let inspect_culling = matches!(compatibility.loader.as_str(), "fabric" | "quilt")
                && compatibility.minecraft == "26.3";
            let (installed, more_culling, change, linked) =
                tokio::task::spawn_blocking(move || {
                    let installed = scan.installed_mod_ids()?;
                    let more_culling = if inspect_culling {
                        MoreCullingSetup::from_installed(&scan, &installed)?
                    } else {
                        MoreCullingSetup::Latest
                    };
                    let change = scan.last_change().unwrap_or_else(|error| {
                        log::warn!("Optimization history: {error}");
                        None
                    });
                    let linked = noxmera_core::global::binding(&store, &name)
                        .is_ok_and(|binding| binding.is_some());
                    Ok::<_, String>((installed, more_culling, change, linked))
                })
                .await
                .map_err(|error| error.to_string())??;
            let mut unavailable = false;
            let projects = CANDIDATES.iter().copied().filter(|candidate| {
                candidate.applies_to(&compatibility, loader_version.as_deref())
            });
            let results = futures::future::join_all(projects.map(|candidate| {
                let (api, compatibility, mods, installed, more_culling) =
                    (&api, &compatibility, &mods, &installed, &more_culling);
                async move {
                    let release = optimization_release(
                        candidate,
                        api,
                        compatibility,
                        mods,
                        installed,
                        more_culling,
                    )
                    .await;
                    let update =
                        newer_release(candidate, api, compatibility, mods, installed).await;
                    (candidate, release, update)
                }
            }))
            .await;
            let rows = results
                .into_iter()
                .map(|(candidate, release, update)| Suggestion {
                    candidate,
                    update: update.unwrap_or_else(|error| {
                        log::info!("Newer {}: {error}", candidate.title);
                        None
                    }),
                    release: release.unwrap_or_else(|_| {
                        unavailable = true;
                        None
                    }),
                    blocked_by: match (&more_culling, candidate.benefit) {
                        (MoreCullingSetup::Blocked(file), Benefit::Culling) => Some(file.clone()),
                        _ => None,
                    },
                })
                .collect();
            Ok(Suggestions {
                installed,
                rows,
                unavailable,
                change,
                modpack,
                linked,
            })
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(suggestions) => {
                        this.optimization.suggestions = Some(suggestions);
                        this.load_optimization_icons(cx);
                    }
                    Err(error) => this.show_optimization_error("refresh", error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn inspect_hardware(&mut self, cx: &mut Context<Self>) {
        if self.optimization.hardware.is_some() || self.optimization.hardware_task.is_some() {
            return;
        }
        if let Some(hardware) = Hardware::remembered().filter(|_| !cfg!(test)) {
            self.optimization.hardware = Some(hardware);
            return;
        }
        // Not `job`: it must not hold the editor busy nor wait for the catalog. What an
        // earlier run saved shows at once; the device is read again once per run, so a
        // new driver or graphics card is noticed.
        let root = self.store.paths().root().to_path_buf();
        self.optimization.hardware_task = Some(cx.spawn(async move |this, cx| {
            if cfg!(test) {
                let _ = this.update(cx, |this, cx| {
                    this.optimization.hardware = Some(Arc::new(Hardware::default()));
                    this.optimization.hardware_task = None;
                    cx.notify();
                });
                return;
            }
            let saved_root = root.clone();
            let saved = cx
                .background_executor()
                .spawn(async move { Hardware::load(&saved_root) })
                .await;
            if let Some(saved) = saved {
                let _ = this.update(cx, |this, cx| {
                    this.optimization
                        .hardware
                        .get_or_insert_with(|| Arc::new(saved));
                    cx.notify();
                });
            }
            let fresh = cx
                .background_executor()
                .spawn(async move { Hardware::read_once(&root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if fresh.has_details() || this.optimization.hardware.is_none() {
                    this.optimization.hardware = Some(fresh);
                }
                this.optimization.hardware_task = None;
                cx.notify();
            });
        }));
    }

    fn review_optimization(&mut self, review: Review, cx: &mut Context<Self>) {
        if self.busy
            || self.optimization.hardware.is_none()
            || self.launching
            || self.game.is_active(&self.name)
        {
            return;
        }
        let (Some(editor), Some(suggestions)) = (&self.editor, &self.optimization.suggestions)
        else {
            return;
        };
        let priorities = Priorities::from_hardware(self.optimization.detected());
        let (choices, leaving) = review.collect(suggestions, &priorities);
        if choices.is_empty() {
            return;
        }
        let snapshot = suggestions.installed.clone();
        let nvidium = suggestions.release_of("nvidium").cloned();
        let compatibility = Compatibility::from_instance(&editor.document.instance);
        let store = self.store.clone();
        let name = self.name.clone();
        self.optimization.error = None;
        self.busy = true;
        let mut request = self.runtime.spawn(async move {
            let api = CatalogApi::new(store.paths());
            let mut plan = api
                .plan_optimization(store, name, compatibility, choices, leaving)
                .await?;
            if review == Review::One("nvidium")
                && !nvidium.as_ref().is_some_and(|nvidium| {
                    valid_nvidium_plan(&plan.files, nvidium, installed_sodium(&snapshot))
                })
            {
                return Err("No se pudo confirmar la pareja de Nvidium y Sodium. Actualiza las recomendaciones.".into());
            }
            if review == Review::One("vulkanmod") && plan.files.len() != 1 {
                return Err("VulkanMod cambió sus dependencias. Actualiza las recomendaciones.".into());
            }
            plan.guard_mod_snapshot(snapshot);
            Ok(plan)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(plan) => {
                        this.optimization.plan = Some(plan);
                        this.settings_scroll = gpui::ScrollHandle::new();
                        this.load_optimization_icons(cx);
                    }
                    Err(error) => this.show_optimization_error("review", error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn install_optimization(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let Some(plan) = self.optimization.plan.take() else {
            return;
        };
        self.load_optimization_icons(cx);
        let store = self.store.clone();
        let game = self.game.clone();
        self.optimization.error = None;
        self.busy = true;
        self.message = Some(
            tr(
                cx,
                "Downloading optimization mods…",
                "Descargando mods de optimización…",
            )
            .to_string(),
        );
        let mut request = self
            .runtime
            .spawn(async move { mod_catalog::install(plan, store, game, Arc::new(|_| {})).await });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = None;
                match result {
                    Ok(count) => {
                        this.message = Some(crate::i18n::localized_format!(
                            cx,
                            "Installed {count} optimization mods.",
                            "Se instalaron {count} mods de optimización.",
                            count = count
                        ));
                        this.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                        this.schedule_review(cx);
                        this.refresh_optimization(cx);
                    }
                    Err(error) => this.show_optimization_error("install", error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
