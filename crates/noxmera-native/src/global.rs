//! Shared-instance catalog and per-instance publishing/permissions panel.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    accounts::Accounts,
    runtime::NetworkRuntime,
    theme,
    ui::button::{button, control},
    ui::input::TextInput,
    ui::select::{OptionItem, Select, Selection},
};
use futures::{StreamExt, stream};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Render, Task, UniformListScrollHandle,
    Window, div, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::{
    InstanceStore,
    game::GameLauncher,
    global::{
        self, Binding, Client, Details, Identity, Member, Role, ServiceSettings, ServiceStatus,
        Snapshot, Summary,
    },
    mod_catalog::DownloadControl,
};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::Arc,
    time::{Duration, Instant},
};
mod catalog;
mod changes;
mod disconnect;
pub(crate) mod launch_gate;
/// Wait before an automatic retry after a failed refresh.
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(5);
mod server;
pub(crate) use disconnect::Disconnect;
#[cfg(test)]
mod tests;

pub enum GlobalEvent {
    Changed,
}
fn update_available(
    bound: &Binding,
    rows: &[Summary],
    endpoint: &str,
    viewer: Option<&str>,
) -> bool {
    viewer.is_some()
        && bound.endpoint.trim_end_matches('/') == endpoint.trim_end_matches('/')
        && rows.iter().any(|row| {
            row.instance_id == bound.instance_id
                && row.owner.uuid == bound.owner.uuid
                && row.revision > bound.revision
        })
}
pub fn update_dot(cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
    div()
        .id("global-update-dot")
        .debug_selector(|| "global-update-dot".into())
        .role(gpui::Role::Status)
        .aria_label(tr(cx, "Update available", "Actualización disponible"))
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .size(px(10.))
        .rounded_full()
        .bg(rgb(theme::palette(cx).warning))
}
#[derive(Clone)]
enum Action {
    Disconnect(Disconnect),
    Publish,
    Update,
    UpdateLocal(String),
    Unpublish,
    Unfollow,
    Install(String),
    Role(Identity, Role),
    Publisher(Identity, bool),
    Retire(Summary),
}
#[derive(Default)]
struct Data {
    retired: HashSet<String>,
    all_rows: Vec<Summary>,
    hidden: std::collections::BTreeSet<String>,
    can_retire: bool,
    changes: Vec<global::PublishChange>,
    excluded: std::collections::BTreeSet<String>,
    content_supported: Option<bool>,
    pack_supported: Option<bool>,
    icon_entries: Vec<noxmera_core::icons::IconEntry>,
    capabilities: global::Capabilities,
    publishers: Vec<global::Publisher>,
    artwork: Option<global::Artwork>,
    bound: Option<Binding>,
    snapshot: Option<Snapshot>,
    details: Option<Details>,
    identity: Option<Identity>,
    status: Option<ServiceStatus>,
    rows: Vec<Summary>,
    members: Vec<Member>,
    local: HashMap<String, (String, u64)>,
    endpoint: String,
    error: Option<String>,
    prefetched: HashMap<String, CardIcon>,
}
/// Cards whose icons are resolved before an open catalog shows refreshed rows,
/// and how long that may delay them; later icons load on scroll as before.
const PREFETCH_ICONS: usize = 24;
const ICON_WAIT: Duration = Duration::from_millis(1500);
const ICON_REQUESTS: usize = 6;
type CardIcon = (Option<String>, Option<image::RgbaImage>);
/// Uses the identity listed by the catalog: verified disk cache or one
/// authorized download, decoded off the UI thread. Failures keep the loader art.
async fn card_icon(
    client: &Client,
    store: &InstanceStore,
    row: &Summary,
    control: &DownloadControl,
) -> CardIcon {
    let Some(artwork) = &row.artwork else {
        return (None, None);
    };
    match global::catalog_artwork(client, store, &row.instance_id, artwork, control).await {
        Ok(local) => {
            let image = match local.png {
                Some(png) => {
                    tokio::task::spawn_blocking(move || crate::images::decode_icon(png, 72))
                        .await
                        .ok()
                        .and_then(Result::ok)
                }
                None => None,
            };
            (local.reference, image)
        }
        Err(error) => {
            if !control.is_aborted() {
                log::warn!("Global icon: {error}");
            }
            (None, None)
        }
    }
}
async fn await_snapshot(
    task: Option<tokio::task::JoinHandle<Result<Snapshot, String>>>,
) -> Result<Option<Snapshot>, String> {
    match task {
        Some(task) => task
            .await
            .map_err(|_| "Could not read the local instance".to_owned())?
            .map(Some),
        None => Ok(None),
    }
}
impl Data {
    fn apply_base(&mut self, base: (ServiceStatus, global::Capabilities, bool, bool)) {
        let (status, capabilities, content, pack) = base;
        self.status = Some(status);
        self.capabilities = capabilities;
        self.content_supported = Some(content);
        self.pack_supported = Some(pack);
    }
    /// The early link read only serves the overlapped requests; once hashed,
    /// the snapshot's own binding is authoritative (as before the overlap).
    fn set_snapshot(&mut self, snapshot: Option<Snapshot>) {
        if snapshot.is_some() {
            self.bound = None;
        }
        self.snapshot = snapshot;
    }
}
pub struct GlobalPanel {
    menu: Option<catalog::Menu>,
    menu_focus: FocusHandle,
    show_hidden: bool,
    publish_excluded: Option<std::collections::BTreeSet<String>>,
    /// Changes the user checked among those unchecked by default (configs).
    publish_opted_in: std::collections::BTreeSet<String>,
    /// Collapsed groups of the change list.
    collapsed_categories: std::collections::BTreeSet<global::ChangeCategory>,
    changes_scroll: UniformListScrollHandle,
    /// Changes on their way as a group folds, and how tall the list is meanwhile.
    changes_sift: crate::ui::sift::Sift<changes::Row>,
    changes_height: (crate::ui::motion::Stretch, f32),
    installed: HashMap<String, Binding>,
    local_task: Option<Task<()>>,
    pending: HashSet<String>,
    pending_remote: HashSet<String>,
    marker_account: Option<String>,
    marker_log: Option<(usize, usize, usize, bool)>,
    last_refresh: Option<Instant>,
    /// The library's first check after opening Noxmera: linked copies wait for it
    /// (up to `launch_gate::OPENING_LIMIT`).
    opening: bool,
    selected: Option<usize>,
    /// The cards are one tab stop; arrows move the selection.
    cards_focus: FocusHandle,
    /// Refresh and its neighbours: one Tab, arrows inside.
    header_focus: FocusHandle,
    columns: usize,
    view_width: f32,
    thumbnails: HashMap<usize, Arc<gpui::RenderImage>>,
    icon_refs: HashMap<usize, Option<String>>,
    icon_task: Option<Task<()>>,
    icon_control: DownloadControl,
    retained: std::ops::Range<usize>,
    visible: bool,
    operators: bool,
    store: InstanceStore,
    game: GameLauncher,
    runtime: NetworkRuntime,
    accounts: Entity<Accounts>,
    name: Option<String>,
    data: Data,
    busy: bool,
    confirm: Option<Action>,
    leaving: crate::ui::closing::Closing<Action>,
    message: Option<String>,
    progress: Option<global::ProgressUpdate>,
    control: Option<DownloadControl>,
    task: Option<Task<()>>,
    /// Users and permissions: one player picked from the followers, then its buttons.
    member_select: Entity<Select>,
    selected_member: Option<String>,
    _member_subscription: gpui::Subscription,
    /// Default server chosen here (`Some(None)`: removed); None follows the published one.
    default_server: Option<Option<String>>,
    default_server_name: Entity<TextInput>,
    default_server_address: Entity<TextInput>,
    server_task: Option<Task<()>>,
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    focus_dialog: bool,
    restore_focus: bool,
    scroll: UniformListScrollHandle,
    last_account: Option<String>,
    account_dirty: bool,
    _account_observer: gpui::Subscription,
}
impl EventEmitter<GlobalEvent> for GlobalPanel {}
impl Focusable for GlobalPanel {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
use crate::i18n::tr;
/// From two minutes off, Global still works but Minecraft servers and Mojang may
/// not: say how far the clock is and how to fix it.
fn clock_warning(skew: Option<i64>, cx: &gpui::App) -> Option<String> {
    let skew = skew.filter(|skew| skew.abs() >= 120)?;
    let minutes = (skew.unsigned_abs() + 30) / 60;
    let fix = if cfg!(target_os = "windows") {
        tr(
            cx,
            "Turn on \"Set time automatically\" in Windows Settings → Time & language.",
            "Activa «Establecer la hora automáticamente» en Configuración de Windows → Hora e idioma.",
        )
    } else if cfg!(target_os = "macos") {
        tr(
            cx,
            "Turn on automatic date and time in System Settings → General → Date & Time.",
            "Activa la fecha y hora automáticas en Ajustes del Sistema → General → Fecha y hora.",
        )
    } else {
        tr(
            cx,
            "Turn on automatic time in the system settings.",
            "Activa la hora automática en los ajustes del sistema.",
        )
    };
    Some(if skew > 0 {
        crate::i18n::localized_format!(
            cx,
            "Your computer's clock is {minutes} min behind. {fix}",
            "El reloj de tu PC va {minutes} min atrasado. {fix}"
        )
    } else {
        crate::i18n::localized_format!(
            cx,
            "Your computer's clock is {minutes} min ahead. {fix}",
            "El reloj de tu PC va {minutes} min adelantado. {fix}"
        )
    })
}
fn error(cx: &gpui::App, value: &str) -> String {
    if value.starts_with("Signed Minecraft profile returned HTTP ")
        && ["403", "408", "429", "500", "502", "503", "504"]
            .iter()
            .any(|code| value.ends_with(code))
    {
        return tr(
            cx,
            "Mojang is temporarily unavailable. Use Refresh to retry; your installed instances are kept.",
            "Mojang no está disponible temporalmente. Pulsa Actualizar vista para reintentar; tus instancias instaladas se conservan.",
        );
    }
    let translated = match value {
        "Save your personal Sync settings and enable inheritance first" => {
            "Primero guarda tus ajustes en Sync y activa la herencia para instancias nuevas."
        }
        "There are no changes to publish" => "No hay cambios para publicar.",
        "Shared servers and resource packs require the Global service update" => {
            "Compartir servidores y packs requiere actualizar el servicio Global."
        }
        "Global changed; refresh the change list before publishing" => {
            "Global cambió; actualiza la lista de cambios antes de publicar."
        }
        "Global service is not configured yet" => "El servicio Global aún no está activado.",
        "Sign in with Minecraft to use Global" => "Inicia sesión con Minecraft para usar Global.",
        "Updates are blocked for this Global instance" => {
            "Las actualizaciones están bloqueadas solo para esta instancia."
        }
        "Global instance is no longer published" => {
            "Esta instancia ya no está publicada. Tu copia local se conserva."
        }
        "There are no mod changes to publish" => "No hay cambios de mods para publicar.",
        "Could not connect to Global" => {
            "No se pudo conectar con Global. Tu copia local se conserva."
        }
        "The local instance changed; refresh before publishing Global" => {
            "La instancia cambió; actualiza la vista antes de publicar."
        }
        "Global permissions changed; reload before saving" => {
            "Los permisos cambiaron; actualiza la vista antes de guardar."
        }
        "Only the configured creator can make instances global" => {
            "Solo el creador configurado puede publicar instancias nuevas."
        }
        "Global login expired" => "La sesión Global caducó. Actualiza la vista para reconectar.",
        "Include the default server in the publication" => {
            "Marca el servidor por defecto entre los cambios para publicarlo."
        }
        "The default server must be one of the shared servers" | "Invalid default server" => {
            "El servidor por defecto debe ser uno de los servidores compartidos."
        }
        _ => return crate::i18n::message(cx, value),
    };
    if crate::i18n::is_english(cx) {
        value.into()
    } else {
        translated.into()
    }
}
impl GlobalPanel {
    pub fn new(
        store: InstanceStore,
        game: GameLauncher,
        runtime: NetworkRuntime,
        accounts: Entity<Accounts>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let library = name.is_none();
        let mut panel = Self::unloaded(store, game, runtime, accounts, name, cx);
        if library {
            panel.opening = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(launch_gate::OPENING_LIMIT)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.opening {
                        log::info!(
                            "Global did not answer the opening check in time; linked copies launch with their local version"
                        );
                    }
                    this.end_opening(cx);
                });
            })
            .detach();
        }
        panel.refresh(cx);
        panel
    }
    /// Linked copies stop waiting: the opening check answered, failed or timed out.
    fn end_opening(&mut self, cx: &mut Context<Self>) {
        if self.opening {
            self.opening = false;
            self.publish_gate(cx);
            cx.notify();
        }
    }
    /// Shares the library's view of linked copies with every launch control.
    fn publish_gate(&self, cx: &mut Context<Self>) {
        if self.name.is_some() {
            return;
        }
        let account = self.accounts.read(cx).uuid();
        let pending = if self.marker_account.is_some() && self.marker_account.as_deref() == account
        {
            self.pending.clone()
        } else {
            HashSet::new()
        };
        launch_gate::publish(
            self.opening,
            self.installed.keys().cloned().collect(),
            pending,
            cx,
        );
    }
    #[cfg(test)]
    pub(crate) fn fixture(
        store: InstanceStore,
        game: GameLauncher,
        runtime: NetworkRuntime,
        accounts: Entity<Accounts>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::unloaded(store, game, runtime, accounts, name, cx)
    }
    fn unloaded(
        store: InstanceStore,
        game: GameLauncher,
        runtime: NetworkRuntime,
        accounts: Entity<Accounts>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let member_select = cx.new(|cx| Select::with_search("Player", "Search player…", cx));
        let member_subscription =
            cx.subscribe(&member_select, |this, _, selection: &Selection, cx| {
                this.selected_member = Some(selection.0.clone());
                cx.notify();
            });
        let default_server_name = cx.new(|cx| TextInput::new("Server name", 128, cx));
        let default_server_address = cx.new(|cx| TextInput::new("play.example.com", 255, cx));
        let observer = cx.observe(&accounts, |this, _, cx| {
            let account = this.accounts.read(cx).uuid().map(str::to_owned);
            if account != this.last_account {
                this.menu = None;
                this.show_hidden = false;
                this.pending.clear();
                this.pending_remote.clear();
                this.last_account = account;
                this.account_dirty = true;
                this.publish_gate(cx);
                if let Some(control) = &this.control {
                    control.abort();
                }
                if !this.busy {
                    this.refresh(cx);
                }
            }
        });
        cx.on_release(|this, cx| {
            this.clear_icons(cx);
            if let Some(control) = &this.control {
                control.abort();
            }
        })
        .detach();
        let last_account = accounts.read(cx).uuid().map(str::to_owned);
        Self {
            menu: None,
            menu_focus: cx.focus_handle(),
            show_hidden: false,
            publish_excluded: None,
            publish_opted_in: Default::default(),
            collapsed_categories: Default::default(),
            changes_scroll: UniformListScrollHandle::new(),
            changes_sift: Default::default(),
            changes_height: Default::default(),
            installed: HashMap::new(),
            local_task: None,
            pending: HashSet::new(),
            pending_remote: HashSet::new(),
            marker_account: None,
            marker_log: None,
            last_refresh: None,
            opening: false,
            selected: None,
            cards_focus: cx.focus_handle().tab_stop(true),
            header_focus: cx.focus_handle(),
            columns: 1,
            view_width: 140.,
            thumbnails: HashMap::new(),
            icon_refs: HashMap::new(),
            icon_task: None,
            icon_control: DownloadControl::default(),
            retained: 0..0,
            visible: name.is_some(),
            operators: false,
            store,
            game,
            runtime,
            accounts,
            name,
            data: Data::default(),
            busy: false,
            confirm: None,
            leaving: Default::default(),
            message: None,
            progress: None,
            control: None,
            task: None,
            member_select,
            selected_member: None,
            _member_subscription: member_subscription,
            default_server: None,
            default_server_name,
            default_server_address,
            server_task: None,
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            focus_dialog: false,
            restore_focus: false,
            scroll: UniformListScrollHandle::new(),
            last_account,
            account_dirty: false,
            _account_observer: observer,
        }
    }
    pub fn pending_updates(&self, cx: &gpui::App) -> usize {
        if self.marker_account.is_some()
            && self.marker_account.as_deref() == self.accounts.read(cx).uuid()
        {
            self.pending.len()
        } else {
            0
        }
    }
    pub fn needs_update(&self, name: &str, cx: &gpui::App) -> bool {
        self.marker_account.is_some()
            && self.marker_account.as_deref() == self.accounts.read(cx).uuid()
            && self.pending.contains(name)
    }
    fn update_markers(&mut self, cx: &mut Context<Self>) {
        self.marker_account = self.accounts.read(cx).uuid().map(str::to_owned);
        let viewer = self
            .accounts
            .read(cx)
            .uuid()
            .and_then(|id| global::uuid(id).ok());
        self.pending.clear();
        self.pending_remote.clear();
        for (name, bound) in &self.installed {
            if update_available(
                bound,
                if self.data.all_rows.is_empty() {
                    &self.data.rows
                } else {
                    &self.data.all_rows
                },
                &self.data.endpoint,
                viewer.as_deref(),
            ) {
                self.pending.insert(name.clone());
                self.pending_remote.insert(bound.instance_id.clone());
            }
        }
        let signature = (
            self.installed.len(),
            self.data.rows.len(),
            self.pending.len(),
            viewer.is_some(),
        );
        if self.marker_log != Some(signature) {
            log::info!(
                "Global update indicators: {} linked copies, {} catalog entries, {} pending; signed in={}",
                self.installed.len(),
                self.data.rows.len(),
                self.pending.len(),
                viewer.is_some()
            );
            self.marker_log = Some(signature);
        }
        self.publish_gate(cx);
    }
    pub fn reload_bindings(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            names
                .into_iter()
                .filter_map(|name| match global::binding(&store, &name) {
                    Ok(Some(mut bound)) => {
                        // Indicators need identity/revision only. Drop the validated
                        // mod inventory on this worker instead of retaining a second
                        // copy of every instance's full mod list in launcher RAM.
                        bound.mods = Vec::new();
                        bound.content = Default::default();
                        Some((name, bound))
                    }
                    Ok(None) => None,
                    Err(error) => {
                        log::warn!("Global update indicator: {error}");
                        None
                    }
                })
                .collect()
        });
        self.local_task = Some(cx.spawn(async move |this, cx| {
            let installed = task.await;
            let _ = this.update(cx, |this, cx| {
                this.installed = installed;
                this.update_markers(cx);
                this.local_task = None;
                cx.notify();
            });
        }));
    }
    #[cfg(not(test))]
    pub fn refresh_if_stale(&mut self, cx: &mut Context<Self>) {
        if self.needs_refresh(Instant::now()) {
            self.refresh(cx);
        }
    }
    pub(crate) fn invalidate_catalog(&mut self) {
        self.last_refresh = None;
    }
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            if !visible
                && (!self.thumbnails.is_empty()
                    || !self.icon_refs.is_empty()
                    || self.icon_task.is_some())
            {
                self.clear_icons(cx);
            }
            return;
        }
        self.visible = visible;
        if !visible {
            self.menu = None;
            self.clear_icons(cx);
        }
        // An editor keeps its instance's Global view while it stays open; Refresh
        // reloads it. Publishing still rejects a reviewed copy that changed since.
        let stale = if self.name.is_some() {
            self.last_refresh.is_none()
                || (self.data.error.is_some() && self.needs_refresh(Instant::now()))
        } else {
            self.needs_refresh(Instant::now())
        };
        if visible && !self.busy && stale {
            self.refresh(cx);
        }
        cx.notify();
    }
    fn needs_refresh(&self, now: Instant) -> bool {
        let ttl = if self.data.error.is_some() {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(60)
        };
        self.last_refresh
            .is_none_or(|last| now.saturating_duration_since(last) >= ttl)
    }
    /// An automatic retry after a failed refresh waits [`RETRY_AFTER_ERROR`].
    fn refresh_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETRY_AFTER_ERROR).await;
            let _ = this.update(cx, |this, cx| {
                if this.account_dirty {
                    this.refresh(cx);
                }
            });
        })
        .detach();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.confirm.is_some() {
            return;
        }
        self.account_dirty = false;
        self.menu = None;
        // Stop pending icon work but keep current thumbnails on screen until the
        // refreshed rows replace them (filter_catalog releases them then).
        self.icon_control.abort();
        self.icon_task = None;
        self.message = None;
        let store = self.store.clone();
        let name = self.name.clone();
        // Background refreshes (startup, hidden panel) never decode icons.
        let prefetch = self.visible && name.is_none();
        self.busy = true;
        self.progress = Some(tr(cx, "Connecting to Global…", "Conectando con Global…").into());
        let task = self.run(
            async move {
                let read = store.clone();
                let context = name.clone();
                let mut data = tokio::task::spawn_blocking(move || {
                    let settings = ServiceSettings::load(&read)?;
                    let mut data = Data {
                        icon_entries: noxmera_core::icons::IconStore::new(read.clone()).list()?,
                        endpoint: settings.endpoint,
                        ..Default::default()
                    };
                    if data.endpoint.is_empty() {
                        if let Some(name) = context {
                            data.bound = global::binding(&read, &name)?;
                        }
                        data.error = Some("Global service is not configured yet".into());
                        return Ok(data);
                    }
                    if let Some(name) = context {
                        data.excluded = global::read_publish_exclusions(&read, &name)?;
                        // Only the link here; hashing the copy overlaps the network below.
                        data.bound = global::binding(&read, &name)?;
                    } else {
                        for instance in read.list_summaries().map_err(|e| e.to_string())?.instances
                        {
                            if let Some(bound) = global::binding(&read, &instance.name)?
                                && bound.endpoint.trim_end_matches('/')
                                    == data.endpoint.trim_end_matches('/')
                            {
                                data.local
                                    .insert(bound.instance_id, (instance.name, bound.revision));
                            }
                        }
                    }
                    Ok::<_, String>(data)
                })
                .await
                .map_err(|_| "Could not read Global instances")??;
                if data.endpoint.is_empty() {
                    data.error = Some("Global service is not configured yet".into());
                    return Ok(data);
                }
                // The local hash and the service answer independently; the change
                // list needs both, so neither waits for the other.
                let snapshot = name.clone().map(|name| {
                    let read = store.clone();
                    tokio::task::spawn_blocking(move || {
                        global::snapshot(&read, &name, &DownloadControl::default())
                    })
                });
                let client = match Client::connect(&store).await {
                    Ok(client) => client,
                    Err(error) => {
                        data.error = Some(error);
                        data.set_snapshot(await_snapshot(snapshot).await?);
                        return Ok(data);
                    }
                };
                data.identity = Some(client.identity.clone());
                if name.is_none() {
                    let read = store.clone();
                    let endpoint = data.endpoint.clone();
                    let viewer = client.identity.uuid.clone();
                    data.hidden = tokio::task::spawn_blocking(move || {
                        global::hidden_instances(&read, &endpoint, &viewer)
                    })
                    .await
                    .map_err(|_| "Could not read local Global visibility")??;
                }
                // Independent requests run together: one round trip instead of
                // seven. Permission-gated answers are requested speculatively and
                // used only when the role allows them. Retirements wait for the
                // snapshot, whose binding they also clear.
                let mut retired = Vec::new();
                let remote = async {
                    let base = async {
                        tokio::try_join!(
                            client.status(),
                            client.capabilities(),
                            client.content_supported(),
                            client.pack_supported(),
                        )
                    };
                    if name.is_none() {
                        let (base, rows, can_retire, publishers) = tokio::join!(
                            base,
                            client.catalog(),
                            client.can_retire(),
                            client.publishers(),
                        );
                        data.apply_base(base?);
                        data.all_rows = rows?;
                        data.rows = data.all_rows.clone();
                        // Absence from the catalog alone is not proof of retirement.
                        // Confirm missing local links individually; errors keep the link.
                        for (id, (local_name, _)) in data.local.clone() {
                            if data.all_rows.iter().any(|row| row.instance_id == id) {
                                continue;
                            }
                            match global::refresh_with_client(&store, &local_name, &client).await {
                                Ok(None) => retired.push(id),
                                Ok(Some(_)) => {}
                                Err(error) => data.error = Some(error),
                            }
                        }
                        data.can_retire = can_retire?;
                        if data.capabilities.is_admin {
                            data.publishers = publishers?;
                        }
                        if prefetch {
                            // Cards appear with their icons: wait briefly for the first
                            // page; anything slower keeps loader art and loads later.
                            let rows: Vec<_> = data
                                .all_rows
                                .iter()
                                .filter(|row| !data.hidden.contains(&row.instance_id))
                                .take(PREFETCH_ICONS)
                                .cloned()
                                .collect();
                            let control = DownloadControl::default();
                            let deadline = tokio::time::Instant::now() + ICON_WAIT;
                            let mut icons = stream::iter(rows)
                                .map(|row| {
                                    let (client, store, control) =
                                        (client.clone(), store.clone(), control.clone());
                                    async move {
                                        let icon = card_icon(&client, &store, &row, &control).await;
                                        (row.instance_id, icon)
                                    }
                                })
                                .buffer_unordered(ICON_REQUESTS);
                            while let Ok(Some((id, icon))) =
                                tokio::time::timeout_at(deadline, icons.next()).await
                            {
                                data.prefetched.insert(id, icon);
                            }
                            control.abort();
                        }
                    } else if let Some(bound) = data.bound.clone() {
                        if bound.endpoint != client.endpoint() {
                            return Err("This instance follows another Global service".into());
                        }
                        let local = name.as_deref().ok_or("Missing local instance")?;
                        let (base, details, artwork, members) = tokio::join!(
                            base,
                            global::refresh_with_client(&store, local, &client),
                            client.artwork(&bound.instance_id),
                            client.members(&bound.instance_id),
                        );
                        data.apply_base(base?);
                        match details {
                            Ok(Some(details)) => {
                                if details.access.can_manage(&client.identity.uuid).is_ok() {
                                    data.members = members?;
                                }
                                data.details = Some(details);
                                data.artwork = artwork?;
                            }
                            Ok(None) => retired.push(bound.instance_id),
                            Err(error) => data.error = Some(error),
                        }
                    } else {
                        data.apply_base(base.await?);
                    }
                    Ok::<_, String>(())
                }
                .await;
                if let Err(error) = remote {
                    data.error = Some(error);
                }
                data.set_snapshot(await_snapshot(snapshot).await?);
                // Configs the game only re-dated are compared without the date
                // (published bytes downloaded once for older publications).
                if let (Some(source), Some(local)) = (data.snapshot.take(), name.as_deref()) {
                    data.snapshot =
                        Some(global::settle_noise(&client, &store, local, source).await?);
                }
                for id in retired {
                    data.mark_retired(id);
                }
                if let Some(source) = &data.snapshot {
                    data.changes = global::publish_changes(
                        &source.manifest,
                        data.details.as_ref().map(|d| &d.manifest),
                    );
                }
                Ok(data)
            },
            |this, result, cx| {
                this.busy = false;
                this.progress = None;
                this.last_refresh = Some(Instant::now());
                let failed = !matches!(&result, Ok(data) if data.error.is_none());
                match result {
                    Ok(mut data) => {
                        let current = this
                            .accounts
                            .read(cx)
                            .uuid()
                            .and_then(|id| global::uuid(id).ok());
                        if data
                            .identity
                            .as_ref()
                            .is_some_and(|actor| Some(&actor.uuid) != current.as_ref())
                        {
                            this.account_dirty = true;
                        } else {
                            if let Some(error) = &data.error {
                                log::warn!("Global connection: {error}");
                            }
                            let selected = this
                                .selected
                                .and_then(|i| this.data.rows.get(i))
                                .map(|row| row.instance_id.clone());
                            this.selected = selected.and_then(|id| {
                                data.rows.iter().position(|row| row.instance_id == id)
                            });
                            if cx
                                .try_global::<crate::instance_icons::IconLibrary>()
                                .is_some_and(|library| library.entries != data.icon_entries)
                            {
                                crate::instance_icons::replace(data.icon_entries.clone(), cx);
                            }
                            if this.publish_excluded.is_none() {
                                this.publish_excluded = Some(data.excluded.clone());
                            }
                            let prefetched = std::mem::take(&mut data.prefetched);
                            this.data = data;
                            this.sync_members(cx);
                            this.apply_retirements(cx);
                            this.filter_catalog(cx);
                            if this.visible {
                                this.seed_icons(prefetched);
                            }
                            this.update_markers(cx);
                        }
                    }
                    Err(error) => {
                        log::error!("Global refresh: {error}");
                        this.message = Some(error);
                    }
                }
                if this.account_dirty && failed {
                    // Each failed sign-in asks Mojang again: back-to-back retries
                    // with a wrong clock end in HTTP 429.
                    this.refresh_later(cx);
                } else if this.account_dirty {
                    this.refresh(cx);
                } else {
                    // Answered or failed (offline, signed out, not configured):
                    // either way linked copies stop waiting.
                    this.end_opening(cx);
                }
            },
            cx,
        );
        self.task = Some(task);
        cx.notify();
    }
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
                .map_err(|_| "Global operation interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                apply(this, result, cx);
                cx.notify();
            });
        })
    }
    fn bound(&self) -> Option<&Binding> {
        self.data.bound.as_ref().or_else(|| {
            self.data
                .snapshot
                .as_ref()
                .and_then(|source| source.binding.as_ref())
        })
    }
    fn role(&self) -> Option<Role> {
        self.data
            .details
            .as_ref()?
            .access
            .role(&self.data.identity.as_ref()?.uuid)
            .ok()
    }
    fn can_make(&self) -> bool {
        self.pack_selection_supported()
            && self
                .data
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.binding.is_none())
            && self
                .data
                .identity
                .as_ref()
                .zip(self.data.status.as_ref())
                .is_some_and(|(actor, status)| {
                    status.schema == 1
                        && (status.publisher_uuid == actor.uuid
                            || self.data.capabilities.can_publish)
                })
    }
    fn can_publish(&self) -> bool {
        self.pack_selection_supported()
            && self.data.identity.as_ref().is_some_and(|actor| {
                self.data
                    .snapshot
                    .as_ref()
                    .zip(self.data.details.as_ref())
                    .is_some_and(|(source, remote)| {
                        remote.manifest.instance_id == source.manifest.instance_id
                            && remote
                                .access
                                .can_publish(&source.manifest.instance_id, &actor.uuid)
                                .is_ok()
                            && (self.has_selected_changes()
                                || self.default_server_changed()
                                || source.manifest.name != remote.manifest.name
                                || !self.data.capabilities.legacy
                                    && source.artwork.reference.as_ref()
                                        != self
                                            .data
                                            .artwork
                                            .as_ref()
                                            .and_then(|icon| icon.reference.as_ref()))
                    })
            })
    }
    fn request(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.busy {
            self.confirm = Some(action);
            self.focus_dialog = true;
            cx.notify();
        }
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.restore_focus = true;
        cx.notify();
    }
    fn perform(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.confirm.take() else {
            return;
        };
        self.restore_focus = true;
        let store = self.store.clone();
        let name = self.name.clone();
        let game = self.game.clone();
        let reviewed = self.data.snapshot.clone();
        let publication = global::PublishReview {
            baseline: self.data.details.as_ref().map(|d| d.manifest.clone()),
            excluded: self.effective_exclusions(),
            default_server: self.effective_default_server(),
        };
        let access = self
            .data
            .details
            .as_ref()
            .map(|details| details.access.clone());
        let control = DownloadControl::default();
        self.control = matches!(
            &action,
            Action::Publish | Action::Update | Action::UpdateLocal(_) | Action::Install(_)
        )
        .then(|| control.clone());
        self.busy = true;
        self.message = None;
        self.progress = Some(
            tr(
                cx,
                "Preparing Global operation…",
                "Preparando operación Global…",
            )
            .into(),
        );
        let (send, mut events) = tokio::sync::watch::channel(None);
        let progress: Arc<dyn Fn(global::ProgressUpdate) + Send + Sync> =
            Arc::new(move |message| {
                let _ = send.send(Some(message));
            });
        let cancellation = self.control.clone();
        let mut request = self.runtime.spawn(async move {
            let operation=async move {
            match action {
                Action::Disconnect(target)=>target.execute(store).await?,
                Action::Publish => {
                    global::publish_selected(
                        store,
                        name.ok_or("Missing local instance")?,
                        game,
                        control,
                        progress,
                        reviewed,
                        Some(publication),
                    )
                    .await?;
                }
                Action::Update => {
                    global::update(
                        store,
                        name.ok_or("Missing local instance")?,
                        game,
                        control,
                        progress,
                    )
                    .await?;
                }
                Action::UpdateLocal(name) => {
                    global::update(store, name, game, control, progress).await?;
                }
                Action::Install(id) => {
                    global::install(store, id, control, progress).await?;
                }
                Action::Unpublish => {
                    global::unpublish(store, name.ok_or("Missing local instance")?).await?;
                }
                Action::Unfollow => {
                    let name = name.ok_or("Missing local instance")?;
                    let read = store.clone();
                    let n = name.clone();
                    let bound = tokio::task::spawn_blocking(move || global::binding(&read, &n))
                        .await
                        .map_err(|_| "Could not read Global instance")??;
                    if let Some(bound) = bound
                        && let Ok(client) = Client::connect(&store).await
                    {
                        let _ = client.unfollow(&bound.instance_id).await;
                    }
                    tokio::task::spawn_blocking(move || global::stop_following(&store, &name))
                        .await
                        .map_err(|_| "Could not stop following")??;
                }
                Action::Role(member, role) => {
                    let rules = access.ok_or("Missing Global permissions")?;
                    let client = Client::connect(&store).await?;
                    client
                        .set_role(&rules.instance_id, &member, role, rules.revision)
                        .await?;
                }
                Action::Publisher(member, enabled) => {
                    Client::connect(&store)
                        .await?
                        .set_publisher(&member.uuid, enabled)
                        .await?;
                }
                Action::Retire(target) => {
                    Client::connect(&store).await?.admin_retire(&target.instance_id, target.revision).await?;
                }
            }
            Ok::<_, String>(())
            };
            if let Some(cancellation)=cancellation {
                tokio::select! {biased;
                    _=cancellation.cancelled()=>Err(noxmera_core::mod_catalog::DOWNLOAD_ABORTED.into()),
                    result=operation=>result,
                }
            } else {operation.await}
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while events.changed().await.is_ok() {
                let message = events.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        this.progress = message;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = (&mut request.handle)
                .await
                .map_err(|_| "Global operation interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.progress = None;
                this.control = None;
                let cancelled = result
                    .as_ref()
                    .is_err_and(|error| error == noxmera_core::mod_catalog::DOWNLOAD_ABORTED);
                let message = Some(match result {
                    Ok(()) => {
                        cx.emit(GlobalEvent::Changed);
                        if this.name.is_some() {
                            cx.defer(|cx| {
                                if let Some(root) =
                                    cx.try_global::<crate::launch_ui::LauncherRoot>().cloned()
                                {
                                    let _ = root.0.update(cx, |root, cx| root.global_changed(cx));
                                }
                            });
                        }
                        "Global updated".into()
                    }
                    Err(error) => {
                        log::error!("Global operation failed: {error}");
                        error
                    }
                });
                if !cancelled || this.account_dirty {
                    this.refresh(cx);
                }
                this.message = message;
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn loading_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = theme::palette(cx);
        let bytes = self
            .progress
            .as_ref()
            .and_then(|progress| progress.bytes)
            .filter(|(_, total)| *total > 0);
        let fraction = bytes.map(|(done, total)| (done as f32 / total as f32).clamp(0., 1.));
        let label = self
            .progress
            .as_ref()
            .map(|progress| progress.message.clone())
            .unwrap_or_else(|| tr(cx, "Loading Global…", "Cargando Global…"));
        let track = crate::ui::progress::bar("global-progress-bar", fraction, cx)
            .flex_1()
            .min_w_0();
        let mut row = div().flex().items_center().gap_2().min_w_0().child(track);
        if let Some(control) = &self.control {
            let control = control.clone();
            row = row.child(
                button(
                    "global-abort",
                    tr(cx, "Cancel transfer", "Cancelar transferencia"),
                    !control.can_abort(),
                    move |_: &mut Self, _, _| {
                        control.abort();
                    },
                    cx,
                )
                .debug_selector(|| "global-abort".into())
                .flex_shrink_0(),
            );
        }
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::xs())
                            .truncate()
                            .child(label),
                    )
                    .children(bytes.map(|(done, total)| {
                        let (scale, unit) = if total < 1048576 {
                            (1024., "KiB")
                        } else {
                            (1048576., "MiB")
                        };
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .child(format!(
                                "{:.0}% | {:.1}/{:.1} {unit}",
                                100. * done as f64 / total as f64,
                                done as f64 / scale,
                                total as f64 / scale
                            ))
                    })),
            )
            .child(row)
            .into_any_element()
    }
    fn confirmation(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let action = self.confirm.as_ref().unwrap();
        let description = match action {
            Action::Disconnect(target) => target.description(crate::i18n::is_english(cx)),
            Action::Retire(target) => format!(
                "{} «{}» ({})? {}",
                tr(cx, "Delete from Global", "Eliminar de Global"),
                target.name,
                target.owner.name,
                tr(
                    cx,
                    "Sharing will be disabled and its remote files removed. Everyone keeps their local copy.",
                    "Se desactivará la publicación y se retirarán sus archivos remotos. Todos conservan su copia local."
                )
            ),
            Action::Publisher(member, enabled) => format!(
                "{} {}. {}",
                tr(
                    cx,
                    if *enabled {
                        "Allow creating Global modpacks for"
                    } else {
                        "Revoke permission to create new modpacks for"
                    },
                    if *enabled {
                        "Permitir crear modpacks Global a"
                    } else {
                        "Quitar permiso para crear nuevos modpacks a"
                    }
                ),
                member.name,
                tr(
                    cx,
                    "Existing packs and per-instance permissions are kept.",
                    "Se conservan los packs existentes y los permisos por instancia."
                )
            ),
            Action::Publish => tr(
                cx,
                "Publish the selected changes? Deselected changes stay local. Other settings, keys and worlds stay local.",
                "¿Publicar los cambios seleccionados? Los desmarcados quedan locales. Los demás ajustes, teclas y mundos quedan locales.",
            ),
            Action::Update | Action::UpdateLocal(_) => tr(
                cx,
                "Download shared mods, modpack configuration, resource packs and servers? Local conflicts will be kept and reported.",
                "¿Descargar los mods, configuración del modpack, packs de recursos y servidores compartidos? Los conflictos locales se conservarán y se mostrarán.",
            ),
            Action::Unpublish => tr(
                cx,
                "Stop publishing and remove this instance's shared files from GitHub? Everyone keeps their downloaded copy.",
                "¿Dejar de publicar y quitar de GitHub los archivos compartidos de esta instancia? Todos conservan su copia descargada.",
            ),
            Action::Unfollow => tr(
                cx,
                "Stop following updates? Your local instance and mods will be kept.",
                "¿Dejar de seguir actualizaciones? Se conservarán tu instancia local y sus mods.",
            ),
            Action::Install(_) => tr(
                cx,
                "Download a linked instance? Its mods will update before launching; your personal settings stay local.",
                "¿Descargar una instancia vinculada? Sus mods se actualizarán antes de iniciar; tus ajustes personales quedan locales.",
            ),
            Action::Role(member, Role::Blocked) => format!(
                "{} {}",
                tr(
                    cx,
                    "Block future updates of this instance for",
                    "Bloquear futuras actualizaciones de esta instancia para"
                ),
                member.name
            ),
            Action::Role(member, Role::Editor) => format!(
                "{} {}",
                tr(
                    cx,
                    "Allow publishing updates of this instance for",
                    "Permitir publicar actualizaciones de esta instancia a"
                ),
                member.name
            ),
            Action::Role(member, _) => format!(
                "{} {}",
                tr(
                    cx,
                    "Restore follower permissions for",
                    "Restaurar permisos de seguidor a"
                ),
                member.name
            ),
        };
        let p = theme::palette(cx);
        crate::ui::closing::deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(crate::ui::panels::modal_dim(cx))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(crate::ui::motion::dialog(
                    div()
                        .id("global-dialog")
                        .debug_selector(|| "global-dialog".into())
                        .role(gpui::Role::Dialog)
                        .track_focus(&self.dialog_focus)
                        .tab_group()
                        .w_full()
                        .max_w(px(560.))
                        .max_h(window.viewport_size().height - px(40.))
                        .overflow_y_scroll()
                        .with_scrollbars()
                        .p_4()
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.border))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_size(crate::ui::typography::sm())
                                .child(description),
                        )
                        .children(
                            self.data
                                .snapshot
                                .as_ref()
                                .filter(|_| matches!(action, Action::Publish))
                                .map(|source| {
                                    div()
                                        .text_size(crate::ui::typography::sm())
                                        .text_color(rgb(p.muted))
                                        .child(format!(
                                            "{} {}",
                                            source.manifest.mods.len(),
                                            tr(cx, "mods", "mods")
                                        ))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_end()
                                .gap_2()
                                .child(button(
                                    "global-confirm-cancel",
                                    tr(cx, "Cancel", "Cancelar"),
                                    false,
                                    |this: &mut Self, _, cx| {
                                        this.cancel(cx);
                                    },
                                    cx,
                                ))
                                .child(button(
                                    "global-confirm-apply",
                                    tr(cx, "Confirm", "Confirmar"),
                                    false,
                                    |this: &mut Self, _, cx| this.perform(cx),
                                    cx,
                                )),
                        ),
                    cx,
                )),
        )
        .with_priority(10)
        .into_any_element()
    }
    /// ←→ (h/l) one card, ↑↓ (k/j) one row, Inicio/Fin.
    fn cards_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.data.rows.len();
        if !self.cards_focus.is_focused(window) || self.busy || self.confirm.is_some() || count == 0
        {
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let columns = self.columns.max(1);
        let last = count - 1;
        let at = self.selected.unwrap_or(0).min(last);
        let next = match event.keystroke.key.as_str() {
            "left" | "h" => at.saturating_sub(1),
            "right" | "l" => (at + 1).min(last),
            "up" | "k" => at.saturating_sub(columns),
            "down" | "j" => (at + columns).min(last),
            "home" => 0,
            "end" => last,
            "space" | "enter" => at,
            _ => return,
        };
        self.selected = Some(next);
        self.scroll
            .scroll_to_item(next / columns, gpui::ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
    fn row(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(row) = self.data.rows.get(index) else {
            return div().into_any_element();
        };
        let p = theme::palette(cx);
        let selected = self.selected == Some(index);
        let local = self.data.local.get(&row.instance_id);
        let caption = if self.data.hidden.contains(&row.instance_id) {
            tr(cx, "Hidden on this device", "Oculta en este dispositivo")
        } else if let Some((_, revision)) = local {
            if *revision < row.revision {
                tr(cx, "Update available", "Actualización disponible")
            } else {
                tr(cx, "Installed", "Instalada")
            }
        } else {
            String::new()
        };
        let artwork = div().size(px(72.)).flex_shrink_0().map(|tile| {
            if let Some(image) = self.thumbnails.get(&index) {
                tile.child(
                    gpui::img(image.clone())
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain),
                )
            } else {
                tile.child(crate::instance_icons::render(
                    self.icon_refs.get(&index).and_then(|id| id.as_deref()),
                    row.loader.as_deref(),
                    72.,
                    cx,
                ))
            }
        });
        div()
            .w(px(140.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                control(
                    ("global-card", index),
                    format!(
                        "{} | {} | {} mods | v{}",
                        row.name, row.owner.name, row.mod_count, row.revision
                    ),
                    self.busy || self.confirm.is_some(),
                    move |this: &mut Self, _, cx| {
                        this.selected = Some(index);
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(move || format!("global-card-{index}"))
                .tab_stop(false)
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        this.open_catalog_menu(index, event.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .size(px(140.))
                .p_2()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .map(|card| crate::ui::motion::card(card, &row.instance_id, selected, p.panel, cx))
                .when(focused && self.selected.unwrap_or(0) == index, |card| {
                    card.border_2().border_color(rgb(p.focus))
                })
                .relative()
                .when(
                    self.marker_account.as_deref() == self.accounts.read(cx).uuid()
                        && self.pending_remote.contains(&row.instance_id),
                    |card| card.child(update_dot(cx)),
                )
                .child(artwork)
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .map(crate::ui::typography::title(
                            crate::ui::typography::DISPLAY_CARD,
                            14.,
                            cx,
                        ))
                        .truncate()
                        .child(row.name.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .truncate()
                        .child(format!(
                            "{} {}",
                            row.minecraft,
                            row.loader.as_deref().unwrap_or("Vanilla")
                        )),
                ),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .truncate()
                    .child(caption),
            )
            .into_any_element()
    }
    fn catalog_action(&self) -> Option<Action> {
        let row = self.data.rows.get(self.selected?)?;
        if let Some((name, revision)) = self.data.local.get(&row.instance_id) {
            (*revision < row.revision).then(|| Action::UpdateLocal(name.clone()))
        } else {
            Some(Action::Install(row.instance_id.clone()))
        }
    }
    fn clear_icons(&mut self, cx: &mut gpui::App) {
        self.icon_control.abort();
        self.icon_task = None;
        for (_, image) in self.thumbnails.drain() {
            crate::images::release(image, cx);
        }
        self.icon_refs.clear();
        self.retained = 0..0;
    }
    /// Applies icons resolved during the refresh, by instance, to the filtered rows.
    fn seed_icons(&mut self, mut icons: HashMap<String, CardIcon>) {
        for (index, row) in self.data.rows.iter().enumerate() {
            let Some((reference, image)) = icons.remove(&row.instance_id) else {
                continue;
            };
            self.icon_refs.insert(index, reference);
            if let Some(image) = image {
                self.thumbnails.insert(
                    index,
                    Arc::new(gpui::RenderImage::new([image::Frame::new(image)])),
                );
            }
        }
    }
    fn load_icons(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        if self.name.is_some() || !self.visible || self.busy {
            return;
        }
        let range = range.start.saturating_sub(2).min(self.data.rows.len())
            ..range
                .end
                .saturating_add(2)
                .min(self.data.rows.len())
                .min(range.start.saturating_add(128));
        let evicted = self
            .thumbnails
            .keys()
            .copied()
            .filter(|i| !range.contains(i))
            .collect::<Vec<_>>();
        for i in evicted {
            if let Some(image) = self.thumbnails.remove(&i) {
                crate::images::release(image, cx);
            }
        }
        self.icon_refs.retain(|i, _| range.contains(i));
        self.retained = range.clone();
        if self.icon_task.is_some() {
            return;
        }
        let mut requests = Vec::new();
        let missing: Vec<_> = range.filter(|i| !self.icon_refs.contains_key(i)).collect();
        for i in missing {
            let Some(row) = self.data.rows.get(i) else {
                continue;
            };
            // Cards without catalog artwork keep loader art: no request at all.
            self.icon_refs.insert(i, None);
            if row.artwork.is_some() {
                requests.push((i, row.clone()));
            }
        }
        if requests.is_empty() {
            return;
        }
        let store = self.store.clone();
        let control = DownloadControl::default();
        self.icon_control = control.clone();
        self.icon_task = Some(self.run(
            async move {
                let client = Client::connect(&store).await?;
                let images = stream::iter(requests)
                    .map(|(i, row)| {
                        let (client, store, control) =
                            (client.clone(), store.clone(), control.clone());
                        async move {
                            let (reference, image) =
                                card_icon(&client, &store, &row, &control).await;
                            (i, reference, image)
                        }
                    })
                    .buffer_unordered(ICON_REQUESTS)
                    .collect::<Vec<_>>()
                    .await;
                if control.is_aborted() {
                    return Err(noxmera_core::mod_catalog::DOWNLOAD_ABORTED.into());
                }
                Ok(images)
            },
            |this, result, cx| {
                this.icon_task = None;
                if this.visible
                    && let Ok(images) = result
                {
                    for (i, reference, image) in images {
                        if !this.retained.contains(&i) {
                            continue;
                        }
                        this.icon_refs.insert(i, reference);
                        if let Some(image) = image {
                            this.thumbnails.insert(
                                i,
                                Arc::new(gpui::RenderImage::new([image::Frame::new(image)])),
                            );
                        }
                    }
                    this.load_icons(this.retained.clone(), cx);
                }
            },
            cx,
        ));
    }
    fn publishers_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let items = self
            .data
            .publishers
            .iter()
            .filter(|user| {
                self.data
                    .status
                    .as_ref()
                    .is_some_and(|status| status.publisher_uuid != user.uuid)
            })
            .enumerate()
            .map(|(index, user)| {
                let identity = user.identity();
                let enabled = user.enabled;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::sm())
                            .truncate()
                            .child(user.name.clone()),
                    )
                    .child(button(
                        ("global-op", index),
                        tr(
                            cx,
                            if enabled { "Revoke OP" } else { "Grant OP" },
                            if enabled { "Quitar OP" } else { "Dar OP" },
                        ),
                        self.busy || self.confirm.is_some(),
                        move |this: &mut Self, _, cx| {
                            this.request(Action::Publisher(identity.clone(), !enabled), cx)
                        },
                        cx,
                    ))
            })
            .collect::<Vec<_>>();
        div().flex_shrink_0().flex().flex_col().gap_2()
            .child(div().text_size(crate::ui::typography::xs()).child(tr(cx,"Only you can grant OP. Players appear after opening Global with Minecraft.","Solo tú puedes dar OP. Los jugadores aparecen después de abrir Global con Minecraft.")))
            .child(div().id("global-publishers").max_h(px(160.)).overflow_y_scroll().with_scrollbars().children(items)).into_any_element()
    }
    /// One picker with every follower and editor (the owner is not listed), then the
    /// two actions for the chosen player.
    fn members_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = theme::palette(cx);
        if !self
            .data
            .members
            .iter()
            .any(|member| member.role != Role::Owner)
        {
            return div()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(tr(
                    cx,
                    "Players appear here once they download this instance.",
                    "Los jugadores aparecen aquí cuando descargan esta instancia.",
                ))
                .into_any_element();
        }
        let owner = self.role() == Some(Role::Owner);
        let member = self.selected_member().map(|member| {
            (
                Identity {
                    uuid: member.uuid.clone(),
                    name: member.name.clone(),
                },
                member.role,
            )
        });
        let disabled = self.busy || self.confirm.is_some() || !owner || member.is_none();
        let editor = member
            .as_ref()
            .is_some_and(|(_, role)| *role == Role::Editor);
        let blocked = member
            .as_ref()
            .is_some_and(|(_, role)| *role == Role::Blocked);
        let edit = member.as_ref().map(|(identity, _)| identity.clone());
        let block = edit.clone();
        div()
            .id("global-members")
            .debug_selector(|| "global-members".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .max_w(px(420.))
                    .child(self.member_select.clone()),
            )
            .child(button(
                "global-editor",
                if editor {
                    tr(cx, "Remove editor", "Quitar editor")
                } else {
                    tr(cx, "Make editor", "Hacer editor")
                },
                disabled,
                move |this: &mut Self, _, cx| {
                    if let Some(identity) = &edit {
                        let role = if editor { Role::Follower } else { Role::Editor };
                        this.request(Action::Role(identity.clone(), role), cx)
                    }
                },
                cx,
            ))
            .child(button(
                "global-block",
                if blocked {
                    tr(cx, "Allow updates", "Permitir updates")
                } else {
                    tr(cx, "Block updates", "Bloquear updates")
                },
                disabled,
                move |this: &mut Self, _, cx| {
                    if let Some(identity) = &block {
                        let role = if blocked {
                            Role::Follower
                        } else {
                            Role::Blocked
                        };
                        this.request(Action::Role(identity.clone(), role), cx)
                    }
                },
                cx,
            ))
            .into_any_element()
    }
    fn selected_member(&self) -> Option<&Member> {
        let id = self.selected_member.as_ref()?;
        self.data
            .members
            .iter()
            .find(|member| &member.uuid == id && member.role != Role::Owner)
    }
    /// The picker lists the current members; a chosen player that left is cleared.
    fn sync_members(&mut self, cx: &mut Context<Self>) {
        let items: Vec<_> = self
            .data
            .members
            .iter()
            .filter(|member| member.role != Role::Owner)
            .map(|member| OptionItem::new(member.uuid.clone(), member_label(member, cx)))
            .collect();
        if self.selected_member().is_none() {
            self.selected_member = None;
        }
        let selected = self.selected_member.clone();
        self.member_select
            .update(cx, |select, cx| select.set_items(items, selected, cx));
    }
}

/// "Name | Role | v5": the role and the revision the player reported installing.
fn member_label(member: &Member, cx: &gpui::App) -> String {
    let role = match member.role {
        Role::Owner => tr(cx, "Owner", "Creador"),
        Role::Editor => tr(cx, "Editor", "Editor"),
        Role::Follower => tr(cx, "Follower", "Seguidor"),
        Role::Blocked => tr(cx, "Blocked", "Bloqueado"),
    };
    if member.installed_revision == 0 {
        format!("{} | {role}", member.name)
    } else {
        format!("{} | {role} | v{}", member.name, member.installed_revision)
    }
}

impl Render for GlobalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_dialog {
            self.dialog_focus.focus(window, cx);
            self.focus_dialog = false;
        } else if self.restore_focus {
            self.focus.focus(window, cx);
            self.restore_focus = false;
        }
        let p = theme::palette(cx);
        let locked = self.busy || self.confirm.is_some();
        let in_game = self
            .name
            .as_ref()
            .is_some_and(|name| self.game.is_active(name));
        let owner = self.role() == Some(Role::Owner);
        let bound = self.bound().is_some();
        let can_unpublish = owner
            || self
                .bound()
                .zip(self.data.identity.as_ref())
                .is_some_and(|(bound, actor)| bound.owner.uuid == actor.uuid);
        let mut root = div()
            .id("global-panel")
            .debug_selector(|| "global-panel".into())
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .size_full()
            .min_h_0()
            .min_w_0()
            .relative()
            .flex()
            .flex_col()
            .gap_3()
            .when(self.name.is_some(), |root| root.overflow_y_scroll())
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.confirm.is_some() && event.keystroke.key == "escape" {
                    this.cancel(cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &crate::CloseWindow, _, cx| {
                if this.confirm.is_some() {
                    this.cancel(cx);
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .child(
                crate::ui::zone::zone(div(), &self.header_focus)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_size(crate::ui::typography::sm()).child(if self.name.is_some() {
                        tr(cx, "Global instance", "Instancia global")
                    } else {
                        tr(cx, "Global instances", "Instancias globales")
                    }))
                    .child(button(
                        "global-refresh",
                        tr(cx, "Refresh", "Actualizar vista"),
                        locked,
                        |this: &mut Self, _, cx| this.refresh(cx),
                        cx,
                    ))
                    .when(self.name.is_none() && !self.data.hidden.is_empty(), |header| header.child(button(
                        "global-show-hidden", if self.show_hidden { tr(cx,"Hide hidden instances","Ocultar instancias ocultas") } else { tr(cx,"Show hidden instances","Ver instancias ocultas") }, locked,
                        |this: &mut Self, _, cx| {
                            this.show_hidden = !this.show_hidden;
                            this.filter_catalog(cx);
                            cx.notify();
                        }, cx))),
            )
            .child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(
                cx,
                "Share selected mods, modpack configuration, resource packs and servers. Downloads inherit your personal Sync settings.",
                "Comparte mods, configuración del modpack, packs de recursos y servidores seleccionados. Las descargas heredan tus ajustes personales de Sync.",
            )));
        let administrator = self
            .data
            .identity
            .as_ref()
            .zip(self.data.status.as_ref())
            .is_some_and(|(identity, status)| identity.uuid == status.publisher_uuid);
        if self.name.is_none() && administrator {
            root = root.child(button(
                "global-operators",
                tr(cx, "Publishers (OP)", "Publicadores (OP)"),
                locked || !self.data.capabilities.is_admin,
                |this: &mut Self, _, cx| {
                    this.operators = !this.operators;
                    cx.notify();
                },
                cx,
            ));
            if self.operators && self.data.capabilities.is_admin {
                root = root.child(self.publishers_view(cx));
            }
        }
        if self.data.capabilities.legacy {
            root=root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(cx,"Global mods are available. OP and shared icons require the pending service update.","Los mods de Global están disponibles. OP e iconos compartidos requieren la actualización pendiente del servicio.")));
        }
        if self.busy {
            root = root.child(self.loading_view(cx));
        }
        if self.name.is_some() {
            let can_make = self.can_make();
            let can_publish = self.can_publish();
            let newer = self
                .data
                .details
                .as_ref()
                .zip(self.bound())
                .is_some_and(|(details, bound)| details.manifest.revision > bound.revision);
            root = root.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(!bound, |actions| {
                        actions.child(button(
                            "global-make",
                            tr(cx, "Publish instance", "Publicar instancia"),
                            locked || in_game || !can_make,
                            |this: &mut Self, _, cx| this.request(Action::Publish, cx),
                            cx,
                        ))
                    })
                    .when(
                        bound && matches!(self.role(), Some(Role::Owner | Role::Editor)),
                        |actions| {
                            actions.child(button(
                                "global-publish-update",
                                tr(cx, "Commit changes", "Publicar cambios"),
                                locked || in_game || !can_publish,
                                |this: &mut Self, _, cx| this.request(Action::Publish, cx),
                                cx,
                            ))
                        },
                    )
                    .when(bound, |actions| {
                        actions.child(button(
                            "global-update-mods",
                            tr(cx, "Pull changes", "Traer cambios"),
                            locked || in_game || !newer,
                            |this: &mut Self, _, cx| this.request(Action::Update, cx),
                            cx,
                        ))
                    })
                    .when(can_unpublish, |actions| {
                        actions.child(button(
                            "global-unpublish",
                            tr(cx, "Stop sharing", "Dejar de compartir"),
                            locked || !can_unpublish,
                            |this: &mut Self, _, cx| this.request(Action::Unpublish, cx),
                            cx,
                        ))
                    })
                    .when(bound && !can_unpublish, |actions| {
                        actions.child(button(
                            "global-unfollow",
                            tr(cx, "Stop following", "Dejar de seguir"),
                            locked || !bound || owner,
                            |this: &mut Self, _, cx| this.request(Action::Unfollow, cx),
                            cx,
                        ))
                    }),
            );
            root = root.child(self.default_server_view(locked || in_game, cx));
            if bound {
                root = root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(cx,
                    "Commit changes publishes your selection. Pull changes downloads the shared revision.",
                    "Publicar cambios sube lo seleccionado. Traer cambios descarga la versión compartida.")));
            }
            if let Some(bound) = self.bound() {
                root = root.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(format!(
                            "{} | v{} | {}",
                            bound.owner.name, bound.revision, bound.instance_id
                        )),
                );
            }
            self.follow_changes(window, cx);
            root = root.child(self.changes_view(cx));
            if owner {
                root = root
                    .child(div().text_size(crate::ui::typography::sm()).child(tr(
                        cx,
                        "Users and permissions",
                        "Usuarios y permisos",
                    )))
                    .child(self.members_view(cx));
            } else {
                root = root.child(div().flex_1());
            }
        } else {
            let view = cx.entity().downgrade();
            root = root.child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        let width = bounds.size.width.to_f64() as f32;
                        let _ = view.update(cx, |this, cx| {
                            if (this.view_width - width).abs() > 1. {
                                this.view_width = width;
                                cx.defer_in(window, |_, _, cx| cx.notify());
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
            let columns = ((self.view_width + 12.) / 152.).floor().max(1.) as usize;
            if columns != self.columns {
                let first = (-self.scroll.0.borrow().base_handle.offset().y.to_f64() / 176.)
                    .floor()
                    .max(0.) as usize
                    * self.columns;
                self.scroll
                    .scroll_to_item(first / columns, gpui::ScrollStrategy::Top);
                self.columns = columns;
            }
            root = root.child(
                uniform_list(
                    "global-catalog",
                    self.data.rows.len().div_ceil(columns),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let focused = crate::ui::keyboard_focused(&this.cards_focus, window);
                        let indices = range.start * columns..range.end * columns;
                        let view = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            let _ = view.update(cx, |this, cx| this.load_icons(indices, cx));
                        });
                        range
                            .map(|row| {
                                div().h(px(176.)).w_full().flex().gap_3().children(
                                    (row * columns
                                        ..((row + 1) * columns).min(this.data.rows.len()))
                                        .map(|i| this.row(i, focused, cx))
                                        .collect::<Vec<_>>(),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .with_tracked_scrollbars(&self.scroll)
                .track_focus(&self.cards_focus)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    this.cards_key(event, window, cx)
                }))
                .flex_1()
                .min_h_0(),
            );
            let action = self.catalog_action();
            let updating = matches!(action, Some(Action::UpdateLocal(_)));
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::xs())
                            .truncate()
                            .child(
                                self.selected
                                    .and_then(|i| self.data.rows.get(i))
                                    .map(|row| {
                                        format!(
                                            "{} | {} mods | v{}",
                                            row.owner.name, row.mod_count, row.revision
                                        )
                                    })
                                    .unwrap_or_else(|| {
                                        tr(cx, "Select an instance", "Selecciona una instancia")
                                    }),
                            ),
                    )
                    .child(button(
                        "global-download-selected",
                        tr(
                            cx,
                            if updating {
                                "Pull changes"
                            } else {
                                "Download selected"
                            },
                            if updating {
                                "Traer cambios"
                            } else {
                                "Descargar seleccionada"
                            },
                        ),
                        locked || action.is_none(),
                        move |this: &mut Self, _, cx| {
                            if let Some(action) = action.clone() {
                                this.request(action, cx);
                            }
                        },
                        cx,
                    )),
            );
        }
        if !self.busy
            && let Some(message) = self.message.as_ref().or(self.data.error.as_ref())
        {
            root = root.child(crate::ui::motion::notice(
                message,
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(error(cx, message)),
                cx,
            ));
        }
        if let Some(warning) = clock_warning(global::clock_skew(), cx) {
            root = root.child(
                div()
                    .id("global-clock-warning")
                    .debug_selector(|| "global-clock-warning".into())
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.warning))
                    .child(warning),
            );
        }
        let fading =
            crate::ui::closing::begin(self, crate::ui::closing::slot!(confirm, leaving), cx);
        if self.confirm.is_some() {
            root = root.child(self.confirmation(window, cx));
        }
        crate::ui::closing::end(self, fading);
        if let Some(menu) = self.catalog_menu(cx) {
            root = root.child(menu);
        }
        root.with_scrollbars()
            .hide_scrollbars(self.confirm.is_some())
    }
}
