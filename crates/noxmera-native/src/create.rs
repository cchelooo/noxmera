//! The "New instance" page. Choosing a Minecraft version starts two lookups at once, the Java
//! it needs and the versions of the loader; the button can be pressed before they answer.
use crate::{
    runtime::NetworkRuntime,
    theme,
    ui::button::{button, checkbox},
    ui::input::{FIELD_HEIGHT, FIELD_LINE_HEIGHT, FIELD_PADDING, FIELD_TEXT_SIZE, TextInput},
    ui::select::{OptionItem, Select, Selection},
};
use gpui::{
    Context, Div, Entity, EventEmitter, IntoElement, Render, Subscription, Task, Window, div,
    prelude::*, px, rgb,
};
use noxmera_core::{
    Instance, InstanceStore,
    java::{self, JavaInstallation, RuntimePackage},
    loaders::{self, Loader},
    minecraft::{self, RuntimeRequirement, VersionEntry},
};
use std::future::Future;

pub enum CreationEvent {
    Created(String),
    Cancelled,
}
/// What is about to be saved, kept while the player picks a Java to download.
struct Pending {
    instance: Instance,
    requirement: RuntimeRequirement,
}
enum Preparation {
    Existing(JavaInstallation),
    Missing(Vec<RuntimePackage>),
}

pub struct CreateInstance {
    store: InstanceStore,
    runtime: NetworkRuntime,
    name: Entity<TextInput>,
    last_name: String,
    minecraft_select: Entity<Select>,
    loader_select: Entity<Select>,
    versions: Vec<VersionEntry>,
    minecraft: Option<String>,
    snapshots: bool,
    historical: bool,
    loader: Loader,
    loader_versions: Vec<String>,
    loader_version: Option<String>,
    requirement: Option<RuntimeRequirement>,
    loading_versions: bool,
    loading_java: bool,
    loading_loader: bool,
    busy: bool,
    saving: bool,
    /// "Create" was pressed with lookups still running; the last one to end resumes it.
    create_requested: bool,
    pending: Option<Pending>,
    packages: Vec<RuntimePackage>,
    selected_package: Option<usize>,
    error: Option<String>,
    java_error: Option<String>,
    loader_error: Option<String>,
    status: Option<String>,
    versions_task: Option<Task<()>>,
    java_task: Option<Task<()>>,
    loader_task: Option<Task<()>>,
    create_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CreationEvent> for CreateInstance {}
impl CreateInstance {
    pub fn new(store: InstanceStore, runtime: NetworkRuntime, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| TextInput::new("Nombre de la instancia", 128, cx));
        let minecraft_select = cx.new(|cx| Select::new("Seleccionar versión de Minecraft", cx));
        let loader_select = cx.new(|cx| Select::new("Seleccionar versión del modloader", cx));
        let subscriptions = vec![
            cx.observe(&name, |this, _, cx| {
                let value = this.name.read(cx).value();
                if value != this.last_name {
                    this.last_name = value;
                    if !this.busy {
                        this.clear_preparation();
                    }
                    cx.notify();
                }
            }),
            cx.subscribe(&minecraft_select, |this, _, selection: &Selection, cx| {
                if this.busy {
                    return;
                }
                this.minecraft = Some(selection.0.clone());
                this.update_name_placeholder(cx);
                this.clear_preparation();
                this.load_requirement(cx);
                this.load_loader(cx);
            }),
            cx.subscribe(&loader_select, |this, _, selection: &Selection, cx| {
                this.loader_version = Some(selection.0.clone());
                this.clear_preparation();
                cx.notify();
            }),
        ];
        let mut this = Self {
            store,
            runtime,
            name,
            last_name: String::new(),
            minecraft_select,
            loader_select,
            versions: Vec::new(),
            minecraft: None,
            snapshots: false,
            historical: false,
            loader: Loader::Vanilla,
            loader_versions: Vec::new(),
            loader_version: None,
            requirement: None,
            loading_versions: false,
            loading_java: false,
            loading_loader: false,
            busy: false,
            saving: false,
            create_requested: false,
            pending: None,
            packages: Vec::new(),
            selected_package: None,
            error: None,
            java_error: None,
            loader_error: None,
            status: None,
            versions_task: None,
            java_task: None,
            loader_task: None,
            create_task: None,
            _subscriptions: subscriptions,
        };
        this.load_versions(cx);
        this
    }
    /// Runs `future` on the network thread and `apply` back here. Dropping the task cancels
    /// it, so storing a new one in the same field replaces the request in flight.
    fn run<T: Send + 'static>(
        &self,
        future: impl Future<Output = Result<T, String>> + Send + 'static,
        apply: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let mut request = self.runtime.spawn(future);
        cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                apply(this, result, cx);
                cx.notify();
            });
        })
    }
    fn load_versions(&mut self, cx: &mut Context<Self>) {
        self.loading_versions = true;
        self.error = None;
        self.versions_task = Some(self.run(
            minecraft::version_catalog(),
            |this, result, cx| {
                this.loading_versions = false;
                match result {
                    Ok(catalog) => {
                        this.minecraft = Some(catalog.latest.release);
                        this.versions = catalog.versions;
                        this.update_options(cx);
                        this.load_requirement(cx);
                        this.load_loader(cx);
                    }
                    Err(error) => {
                        this.create_requested = false;
                        this.status = None;
                        this.error = Some(crate::i18n::localized_format!(
                            cx,
                            "Could not load versions: {error}",
                            "No se pudieron cargar las versiones: {error}",
                            error = error
                        ))
                    }
                }
            },
            cx,
        ));
        cx.notify();
    }
    /// The versions the two checkboxes allow. If that hides the chosen one, the newest
    /// one left takes its place and its Java and loader are looked up again.
    fn update_options(&mut self, cx: &mut Context<Self>) {
        let items: Vec<_> = self
            .versions
            .iter()
            .filter(|entry| {
                entry.version_type == "release"
                    || (self.snapshots && entry.version_type == "snapshot")
                    || (self.historical
                        && matches!(entry.version_type.as_str(), "old_alpha" | "old_beta"))
            })
            .map(|entry| {
                OptionItem::new(
                    entry.id.clone(),
                    format!(
                        "{}{}",
                        entry.id,
                        match entry.version_type.as_str() {
                            "snapshot" => " | Snapshot",
                            "old_alpha" => " | Alpha",
                            "old_beta" => " | Beta",
                            _ => "",
                        }
                    ),
                )
            })
            .collect();
        if !items
            .iter()
            .any(|item| Some(&item.value) == self.minecraft.as_ref())
        {
            self.minecraft = items.first().map(|item| item.value.clone());
            self.clear_preparation();
            self.load_requirement(cx);
            self.load_loader(cx);
        }
        self.update_name_placeholder(cx);
        let selected = self.minecraft.clone();
        self.minecraft_select
            .update(cx, |select, cx| select.set_items(items, selected, cx));
    }
    /// An empty name means the version, so the field shows it.
    fn update_name_placeholder(&mut self, cx: &mut Context<Self>) {
        let placeholder = self
            .minecraft
            .clone()
            .unwrap_or_else(|| "Nombre de la instancia".into());
        self.name
            .update(cx, |name, cx| name.set_placeholder(placeholder, cx));
    }

    /// Any change to the form makes what was prepared (and its Java choices) obsolete.
    fn clear_preparation(&mut self) {
        self.create_requested = false;
        self.pending = None;
        self.packages.clear();
        self.selected_package = None;
        self.status = None;
        self.error = None;
    }
    fn load_requirement(&mut self, cx: &mut Context<Self>) {
        self.java_task = None;
        self.requirement = None;
        self.java_error = None;
        self.loading_java = false;
        let Some(entry) = self
            .versions
            .iter()
            .find(|entry| Some(&entry.id) == self.minecraft.as_ref())
            .cloned()
        else {
            cx.notify();
            return;
        };
        self.loading_java = true;
        self.java_task = Some(self.run(
            async move { minecraft::runtime_requirement(&entry).await },
            |this, result, cx| {
                this.loading_java = false;
                match result {
                    Ok(requirement) => this.requirement = Some(requirement),
                    Err(error) => {
                        this.java_error = Some(crate::i18n::localized_format!(
                            cx,
                            "Could not determine Java: {error}",
                            "No se pudo determinar Java: {error}",
                            error = error
                        ))
                    }
                }
                this.resume_creation(cx);
            },
            cx,
        ));
        cx.notify();
    }
    fn load_loader(&mut self, cx: &mut Context<Self>) {
        self.loader_task = None;
        self.loader_versions.clear();
        self.loader_version = None;
        self.loader_error = None;
        self.loading_loader = false;
        self.loader_select
            .update(cx, |select, cx| select.set_items(Vec::new(), None, cx));
        let Some(minecraft) = self.minecraft.clone() else {
            cx.notify();
            return;
        };
        if self.loader == Loader::Vanilla {
            cx.notify();
            return;
        }
        self.loading_loader = true;
        let loader = self.loader;
        self.loader_task = Some(self.run(
            async move { loaders::versions(loader, &minecraft).await },
            |this, result, cx| {
                this.loading_loader = false;
                match result {
                    Ok(versions) => {
                        this.loader_version = versions.first().cloned();
                        let items = versions
                            .iter()
                            .map(|version| OptionItem::new(version.clone(), version.clone()))
                            .collect();
                        let selected = this.loader_version.clone();
                        this.loader_versions = versions;
                        this.loader_select
                            .update(cx, |select, cx| select.set_items(items, selected, cx));
                    }
                    Err(error) => {
                        this.loader_error = Some(crate::i18n::localized_format!(
                            cx,
                            "Could not load loader versions: {error}",
                            "No se pudieron cargar las versiones del loader: {error}",
                            error = error
                        ))
                    }
                }
                this.resume_creation(cx);
            },
            cx,
        ));
        cx.notify();
    }
    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.minecraft_select
            .update(cx, |select, cx| select.set_disabled(busy, cx));
        self.loader_select
            .update(cx, |select, cx| select.set_disabled(busy, cx));
        cx.notify();
    }
    fn resume_creation(&mut self, cx: &mut Context<Self>) {
        if self.create_requested
            && !self.loading_versions
            && !self.loading_java
            && !self.loading_loader
        {
            self.create_requested = false;
            if self.java_error.is_some() || self.loader_error.is_some() || self.error.is_some() {
                self.status = None;
            } else {
                self.prepare(cx);
            }
        }
    }

    /// Checks the form and looks for a Java that is already installed. Only without one
    /// does the player get the list to download from.
    fn prepare(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.loading_versions || self.loading_java || self.loading_loader {
            self.create_requested = true;
            self.error = None;
            self.status = Some("Preparando los datos de Minecraft y Java…".into());
            cx.notify();
            return;
        }
        let (Some(version), Some(requirement)) = (self.minecraft.clone(), self.requirement.clone())
        else {
            self.error = Some(
                "No se pudo determinar Minecraft o Java. Reintenta cargar las versiones.".into(),
            );
            cx.notify();
            return;
        };
        if self.loader != Loader::Vanilla && self.loader_version.is_none() {
            self.error = Some("Elige una versión compatible del modloader o usa Vanilla.".into());
            cx.notify();
            return;
        }
        let name = instance_name(&self.name.read(cx).value(), &version);
        if let Err(error) = noxmera_core::storage::validate_portable_name(&name) {
            self.error = Some(crate::i18n::message(cx, &error));
            cx.notify();
            return;
        }
        let mut instance = Instance::new(name, version);
        instance.loader = self.loader.key().map(str::to_owned);
        instance.loader_version = self.loader_version.clone();
        let paths = self.store.paths().clone();
        self.clear_preparation();
        self.pending = Some(Pending {
            instance,
            requirement: requirement.clone(),
        });
        self.set_busy(true, cx);
        self.status = Some("Buscando Java compatible…".into());
        self.create_task = Some(self.run(
            async move {
                let existing = tokio::task::spawn_blocking({
                    let requirement = requirement.clone();
                    move || java::discover(&paths, &requirement)
                })
                .await
                .map_err(|error| error.to_string())?;
                if let Some(java) = existing {
                    Ok(Preparation::Existing(java))
                } else {
                    Ok(Preparation::Missing(
                        java::available_packages(&requirement).await?,
                    ))
                }
            },
            |this, result, cx| match result {
                Ok(Preparation::Existing(java)) => this.save(java, None, cx),
                Ok(Preparation::Missing(packages)) => {
                    this.set_busy(false, cx);
                    this.packages = packages;
                    this.status = Some(
                        "No se encontró Java compatible. Elige una distribución para descargarlo."
                            .into(),
                    );
                }
                Err(error) => {
                    this.set_busy(false, cx);
                    this.status = None;
                    this.pending = None;
                    this.error = Some(crate::i18n::message(cx, &error));
                }
            },
            cx,
        ));
    }
    fn install(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(package) = self
            .selected_package
            .and_then(|index| self.packages.get(index))
            .cloned()
        else {
            return;
        };
        let Some(pending) = &self.pending else {
            return;
        };
        let requirement = pending.requirement.clone();
        let paths = self.store.paths().clone();
        let distribution = package.distribution.clone();
        self.set_busy(true, cx);
        self.error = None;
        self.status = Some(crate::i18n::localized_format!(
            cx,
            "Downloading and verifying {}…",
            "Descargando y verificando {}…",
            package.label()
        ));
        self.create_task = Some(self.run(
            java::install(paths, requirement, package),
            move |this, result, cx| match result {
                Ok(java) => this.save(java, Some(distribution), cx),
                Err(error) => {
                    this.set_busy(false, cx);
                    this.status = None;
                    this.error = Some(crate::i18n::message(cx, &error));
                }
            },
            cx,
        ));
    }
    fn save(
        &mut self,
        java: JavaInstallation,
        distribution: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut pending) = self.pending.take() else {
            self.set_busy(false, cx);
            return;
        };
        pending.instance.java_bin = Some(java.executable.to_string_lossy().into_owned());
        pending.instance.java_distro = distribution;
        pending
            .instance
            .extra
            .insert("javaMajor".into(), pending.requirement.major.into());
        let store = self.store.clone();
        self.saving = true;
        self.status = Some("Guardando instancia…".into());
        self.create_task = Some(self.run(
            async move {
                tokio::task::spawn_blocking(move || {
                    let saved = store
                        .create_unique(&pending.instance)
                        .map_err(|error| error.to_string())?;
                    Ok(saved.name)
                })
                .await
                .map_err(|error| error.to_string())?
            },
            |this, result, cx| {
                this.set_busy(false, cx);
                this.saving = false;
                this.status = None;
                match result {
                    Ok(name) => cx.emit(CreationEvent::Created(name)),
                    Err(error) => this.error = Some(crate::i18n::message(cx, &error)),
                }
            },
            cx,
        ));
    }
    pub fn name_focus(&self, cx: &gpui::App) -> gpui::FocusHandle {
        gpui::Focusable::focus_handle(self.name.read(cx), cx)
    }
    /// Stops at any point, except while the instance is being written.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.create_task = None;
        self.set_busy(false, cx);
        self.clear_preparation();
        cx.emit(CreationEvent::Cancelled);
    }
    fn section(label: &str, child: impl IntoElement, cx: &gpui::App) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(crate::i18n::text(cx, label)),
            )
            .child(child)
    }
}
impl Render for CreateInstance {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let mut card = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(620.0))
            .p_6()
            .gap_3()
            .rounded_none()
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.panel))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .map(crate::ui::typography::title(
                                crate::ui::typography::BODY_SIZE,
                                24.,
                                cx,
                            ))
                            .child(crate::i18n::text(cx, "Nueva instancia")),
                    )
                    .child(
                        button(
                            "close-create",
                            "×",
                            self.saving,
                            |this, _, cx| this.cancel(cx),
                            cx,
                        )
                        .border_0()
                        .bg(rgb(palette.panel)),
                    ),
            )
            .child(Self::section(
                "Nombre",
                if self.busy {
                    div()
                        .flex()
                        .items_center()
                        .h(px(FIELD_HEIGHT))
                        .px(px(FIELD_PADDING))
                        .text_size(crate::ui::typography::text(FIELD_TEXT_SIZE))
                        .child(self.pending.as_ref().map_or_else(
                            || {
                                instance_name(
                                    &self.name.read(cx).value(),
                                    self.minecraft.as_deref().unwrap_or(""),
                                )
                            },
                            |pending| pending.instance.name.clone(),
                        ))
                } else {
                    div().child(self.name.clone())
                },
                cx,
            ))
            .child(Self::section(
                "Versión de Minecraft",
                self.minecraft_select.clone(),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_5()
                    .child(checkbox(
                        "snapshots",
                        "Snapshots",
                        self.snapshots,
                        self.busy || self.loading_versions,
                        |this, _, cx| {
                            this.snapshots = !this.snapshots;
                            this.update_options(cx);
                        },
                        cx,
                    ))
                    .child(checkbox(
                        "historical",
                        crate::i18n::text(cx, "Alpha y Beta"),
                        self.historical,
                        self.busy || self.loading_versions,
                        |this, _, cx| {
                            this.historical = !this.historical;
                            this.update_options(cx);
                        },
                        cx,
                    )),
            );
        let java_label = self.requirement.as_ref().map_or_else(
            || {
                if self.loading_java {
                    "Consultando requisito…".into()
                } else {
                    "Sin determinar".into()
                }
            },
            |requirement| {
                format!(
                    "Java {} | {}",
                    requirement.major,
                    if requirement.architecture == "aarch64" {
                        "ARM64"
                    } else if requirement.architecture == "x86_64" {
                        "Intel / AMD 64 bits"
                    } else {
                        &requirement.architecture
                    }
                )
            },
        );
        card = card.child(Self::section(
            "Java requerido",
            div()
                .id("required-java")
                .role(gpui::Role::Label)
                .aria_label(crate::i18n::text(cx, &java_label))
                .flex()
                .items_center()
                .justify_between()
                .h(px(FIELD_HEIGHT))
                .px(px(FIELD_PADDING))
                .text_size(crate::ui::typography::text(FIELD_TEXT_SIZE))
                .line_height(crate::ui::typography::text(FIELD_LINE_HEIGHT))
                .rounded_none()
                .bg(rgb(palette.elevated))
                .border_1()
                .border_color(rgb(palette.border))
                .child(crate::i18n::text(cx, &java_label))
                .child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(palette.muted))
                        .child(crate::i18n::text(cx, "Automático")),
                ),
            cx,
        ));
        if self.requirement.as_ref().is_some_and(|requirement| {
            cfg!(all(target_os = "macos", target_arch = "aarch64"))
                && requirement.architecture == "x86_64"
        }) {
            card = card.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.warning))
                    .child(crate::i18n::text(
                        cx,
                        "Esta versión usa Java Intel y necesitará Rosetta para jugar.",
                    )),
            );
        }
        let mut tabs = div().flex().flex_wrap().gap_1();
        for loader in Loader::OFFERED {
            tabs = tabs.child(
                button(
                    ("loader-type", loader as usize),
                    loader.label(),
                    self.busy,
                    move |this, _, cx| {
                        if this.loader == loader {
                            return;
                        }
                        this.loader = loader;
                        this.clear_preparation();
                        this.minecraft_select
                            .update(cx, |select, cx| select.close(cx));
                        this.load_loader(cx);
                    },
                    cx,
                )
                .bg(rgb(if self.loader == loader {
                    palette.selection
                } else {
                    palette.elevated
                })),
            );
        }
        card = card.child(Self::section("Modloader", tabs, cx));
        if self.loader != Loader::Vanilla {
            card = card.child(Self::section(
                "Versión del modloader",
                self.loader_select.clone(),
                cx,
            ));
            if self.loading_loader {
                card = card.child(crate::ui::progress::loading(
                    "create-loader-loading",
                    crate::i18n::text(cx, "Cargando versiones compatibles…"),
                    cx,
                ));
            } else if self.loader_versions.is_empty() && self.loader_error.is_none() {
                card = card.child(
                    div()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(palette.warning))
                        .child(crate::i18n::text(
                            cx,
                            "No hay versiones de este loader para el Minecraft elegido.",
                        )),
                );
            }
        }
        if let Some(error) = &self.java_error {
            card = card
                .child(
                    div()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(palette.danger))
                        .child(crate::i18n::text(cx, error.as_str())),
                )
                .child(button(
                    "retry-java",
                    crate::i18n::text(cx, "Reintentar Java"),
                    self.busy,
                    |this, _, cx| this.load_requirement(cx),
                    cx,
                ));
        }
        if let Some(error) = &self.loader_error {
            card = card
                .child(
                    div()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(palette.danger))
                        .child(crate::i18n::text(cx, error.as_str())),
                )
                .child(button(
                    "retry-loader",
                    crate::i18n::text(cx, "Reintentar loader"),
                    self.busy,
                    |this, _, cx| this.load_loader(cx),
                    cx,
                ));
        }
        if let Some(status) = &self.status {
            card = card.child(if self.busy {
                crate::ui::progress::loading("create-status", crate::i18n::text(cx, status), cx)
            } else {
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(cx, status.as_str()))
            });
        }
        let choosing_java = self.pending.is_some() && !self.packages.is_empty();
        if choosing_java {
            let mut choices = div().flex().flex_col().gap_2();
            for (index, package) in self.packages.iter().enumerate() {
                choices = choices.child(
                    button(
                        ("java-distribution", index),
                        format!(
                            "{} | {} | {} | {:.0} MiB",
                            package.label(),
                            package.java_version,
                            package.package_type.to_uppercase(),
                            package.size as f64 / 1048576.0
                        ),
                        self.busy,
                        move |this, _, cx| {
                            this.selected_package = Some(index);
                            cx.notify();
                        },
                        cx,
                    )
                    .w_full()
                    .bg(rgb(if self.selected_package == Some(index) {
                        palette.selection
                    } else {
                        palette.elevated
                    })),
                );
            }
            card = card.child(Self::section("Distribución de Java", choices, cx));
        } else if self.pending.is_some() && !self.busy {
            card = card.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.warning))
                    .child(crate::i18n::text(
                        cx,
                        "No hay paquetes disponibles para este sistema y versión de Java.",
                    )),
            );
        }
        if let Some(error) = &self.error {
            card = card.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(palette.danger))
                    .child(crate::i18n::text(cx, error.as_str())),
            );
        }
        if self.versions.is_empty() && !self.loading_versions {
            card = card.child(button(
                "retry-versions",
                crate::i18n::text(cx, "Recargar versiones"),
                self.busy,
                |this, _, cx| this.load_versions(cx),
                cx,
            ));
        }
        card = card.child(
            div()
                .flex()
                .gap_3()
                .mt_1()
                .child(
                    button(
                        "cancel-create",
                        crate::i18n::text(cx, "Cancelar"),
                        self.saving,
                        |this, _, cx| this.cancel(cx),
                        cx,
                    )
                    .flex_1()
                    .py_2(),
                )
                .child(
                    crate::ui::button::accent_button(
                        "confirm-create",
                        crate::i18n::text(
                            cx,
                            if choosing_java {
                                "Descargar y crear"
                            } else {
                                "Crear instancia"
                            },
                        ),
                        self.busy,
                        |this, _, cx| {
                            if this.pending.is_some() && !this.packages.is_empty() {
                                if this.selected_package.is_none() {
                                    this.error = Some(
                                        "Elige una distribución de Java para continuar.".into(),
                                    );
                                    cx.notify();
                                } else {
                                    this.install(cx);
                                }
                            } else {
                                this.prepare(cx);
                            }
                        },
                        cx,
                    )
                    .flex_1()
                    .py_2(),
                ),
        );
        div().w_full().flex().justify_center().child(card)
    }
}

fn instance_name(name: &str, minecraft: &str) -> String {
    if name.trim().is_empty() {
        minecraft.to_owned()
    } else {
        name.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_name_uses_selected_minecraft_version() {
        assert_eq!(instance_name("", "26.3"), "26.3");
        assert_eq!(instance_name("   ", "1.21.1"), "1.21.1");
        assert_eq!(instance_name(" Mi instancia ", "26.3"), "Mi instancia");
    }
}
