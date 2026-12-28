//! Native game preparation and process management, independent of any UI framework.
mod arguments;
mod assets;
mod classpath;
pub mod console;
mod install;
#[cfg(all(test, any(windows, target_os = "macos")))]
mod launch_matrix;
mod legacy;
mod models;
mod options;
mod progress;
use crate::{
    Instance, InstanceStore, LauncherPaths,
    accounts::{AccountStore, MinecraftProfile},
    minecraft::RuntimeRequirement,
};
use arguments::*;
use models::*;
use progress::Stage;
pub use progress::{AssetProgress, PreparationCallback, PreparationProgress};
use std::{
    collections::{HashMap, HashSet},
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};
/// A shorter session does not prove that the instance works: it may have been closed while
/// it was loading.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(60);
/// One that the player stopped has to be longer: it may have been frozen while loading.
const PLAYED: std::time::Duration = std::time::Duration::from_secs(600);
/// Whether a session that lasted `lasted` is one to go back to.
fn worked(folder: &Path, lasted: std::time::Duration, stopped: bool, failed: bool) -> bool {
    let enough = if stopped { PLAYED } else { SETTLED };
    // The exit code of a stopped one tells no failure.
    lasted >= enough && crate::crash_analysis::ended_well(folder, failed && !stopped)
}
pub type Progress = Arc<dyn Fn(&str) + Send + Sync>;
/// Same cached metadata and native architecture policy used by actual game preparation.
pub async fn runtime_requirement(
    paths: &LauncherPaths,
    version: &str,
) -> Result<RuntimeRequirement, String> {
    let progress: Progress = Arc::new(|_| {});
    let details = install::vanilla(paths, version, &progress).await?;
    requirement_from_details(&details)
}
fn requirement_from_details(details: &VersionDetails) -> Result<RuntimeRequirement, String> {
    let major = details
        .java_version
        .as_ref()
        .map_or(8, |java| java.major_version);
    if !(6..=100).contains(&major) {
        return Err("Requisito Java inválido en el manifiesto".into());
    }
    Ok(RuntimeRequirement {
        major,
        architecture: game_architecture(&details.libraries).into(),
    })
}
#[derive(Clone, Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("{0}")]
    Message(String),
    #[error("No se encuentra Java {} ({}). {message}", requirement.major, requirement.architecture)]
    JavaRequired {
        requirement: RuntimeRequirement,
        message: String,
    },
}
impl From<&str> for LaunchError {
    fn from(value: &str) -> Self {
        Self::Message(value.into())
    }
}
impl From<String> for LaunchError {
    fn from(value: String) -> Self {
        Self::Message(value)
    }
}
impl LaunchError {
    pub fn java_requirement(&self) -> Option<&RuntimeRequirement> {
        match self {
            Self::JavaRequired { requirement, .. } => Some(requirement),
            _ => None,
        }
    }
}
#[derive(Clone)]
pub struct GameLauncher {
    active: Arc<Mutex<HashMap<String, GameState>>>,
    status_changes: Arc<Mutex<HashSet<String>>>,
    generation: Arc<AtomicU64>,
    processes: Arc<Mutex<HashMap<String, mpsc::Sender<Request>>>>,
    java_removing: Arc<std::sync::atomic::AtomicBool>,
    /// The games whose last session was ended with Kill.
    killed: Arc<Mutex<std::collections::HashSet<String>>>,
    changes: tokio::sync::watch::Sender<u64>,
}
/// What the worker that owns a running game is asked. Nobody else touches its process.
enum Request {
    Kill(tokio::sync::oneshot::Sender<Result<(), String>>),
    Memory(mpsc::Sender<Option<crate::memory::Used>>),
}
impl Default for GameLauncher {
    fn default() -> Self {
        Self {
            active: Default::default(),
            status_changes: Default::default(),
            generation: Default::default(),
            processes: Default::default(),
            java_removing: Default::default(),
            killed: Default::default(),
            changes: tokio::sync::watch::channel(0).0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameState {
    Modifying,
    Preparing,
    Running { pid: u32, generation: u64 },
}
pub struct StartedGame {
    pub pid: u32,
    pub settings: crate::instance_options::LaunchSettings,
    pub exit: tokio::sync::oneshot::Receiver<Result<i32, String>>,
}
struct Reservation {
    launcher: GameLauncher,
    name: String,
    committed: bool,
}
/// Serializes a short mod publication with preparation or execution of the same instance.
pub struct InstanceModification {
    _reservation: Reservation,
}
/// A short file change (enable/disable, add, delete, a catalog download) that
/// may coexist with a running game, but never preparation or another file
/// operation. It must not replace the running PID/generation.
pub struct InstanceFileChange {
    launcher: GameLauncher,
    name: String,
    idle: Option<InstanceModification>,
}
impl Drop for InstanceFileChange {
    fn drop(&mut self) {
        if let Ok(mut changes) = self.launcher.status_changes.lock() {
            changes.remove(&self.name);
        }
        self.idle.take();
        self.launcher.changed();
    }
}
/// Prevents a launch racing a short managed-Java removal in this launcher.
pub struct JavaRemoval(GameLauncher);
impl Drop for JavaRemoval {
    fn drop(&mut self) {
        self.0.java_removing.store(false, Ordering::Release);
        self.0.changed();
    }
}
impl Reservation {
    fn commit(&mut self) {
        self.committed = true;
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.committed
            && let Ok(mut active) = self.launcher.active.lock()
        {
            active.remove(&self.name);
            self.launcher.changed();
        }
    }
}
impl GameLauncher {
    /// Event-driven notifications for every editor, including hidden consoles.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }
    fn changed(&self) {
        self.changes
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }
    /// Ask the worker which owns Child to kill it. Never signal an arbitrary PID.
    pub async fn kill(&self, name: &str) -> Result<(), String> {
        let process = self
            .processes
            .lock()
            .map_err(|_| "No se pudo comprobar el proceso")?
            .get(name)
            .cloned()
            .ok_or("Minecraft no está en ejecución")?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        process
            .send(Request::Kill(sender))
            .map_err(|_| "Minecraft no está en ejecución")?;
        receiver
            .await
            .map_err(|_| "Minecraft no está en ejecución")?
    }
    /// The player ended its last session with Kill: its exit code tells no failure.
    pub fn was_killed(&self, name: &str) -> bool {
        self.killed.lock().is_ok_and(|names| names.contains(name))
    }
    /// The games that are open and the memory each one has now. Blocking.
    pub fn memory_in_use(&self) -> Vec<(String, u64)> {
        let processes = self.processes.lock().map(|processes| processes.clone());
        let mut games: Vec<_> = processes
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(name, process)| {
                let (sender, receiver) = mpsc::channel();
                process.send(Request::Memory(sender)).ok()?;
                let used = receiver.recv_timeout(std::time::Duration::from_secs(1));
                Some((name, used.ok()??.now))
            })
            .collect();
        games.sort_by_key(|(name, used)| (std::cmp::Reverse(*used), name.clone()));
        games
    }
    /// Marks `name` as running without a process, for tests of live changes.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn mark_running(&self, name: &str) {
        self.active.lock().unwrap().insert(
            name.into(),
            GameState::Running {
                pid: 1,
                generation: self.generation.fetch_add(1, Ordering::Relaxed) + 1,
            },
        );
        self.changed();
    }
    #[cfg(test)]
    fn track_process(
        &self,
        name: String,
        child: Child,
        natives: tempfile::TempDir,
        reservation: &mut Reservation,
    ) -> Result<StartedGame, String> {
        self.track_session(name, child, natives, reservation, None)
    }
    fn track_session(
        &self,
        name: String,
        mut child: Child,
        natives: tempfile::TempDir,
        reservation: &mut Reservation,
        session: Option<(
            InstanceStore,
            crate::instance_options::LaunchSettings,
            Option<String>,
        )>,
    ) -> Result<StartedGame, String> {
        let settings = session
            .as_ref()
            .map(|(_, settings, _)| settings.clone())
            .unwrap_or_default();
        let start = std::time::Instant::now();
        let pid = child.id();
        let (kill, requests) = mpsc::channel::<Request>();
        let register = (|| {
            let mut active = self
                .active
                .lock()
                .map_err(|_| "No se pudo comprobar el proceso")?;
            let mut processes = self
                .processes
                .lock()
                .map_err(|_| "No se pudo comprobar el proceso")?;
            processes.insert(name.clone(), kill);
            if let Ok(mut killed) = self.killed.lock() {
                killed.remove(&name);
            }
            active.insert(
                name.clone(),
                GameState::Running {
                    pid,
                    generation: self.generation.fetch_add(1, Ordering::Relaxed) + 1,
                },
            );
            Ok::<_, String>(())
        })();
        if let Err(error) = register {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        if let Some((store, _, _)) = &session
            && let Err(error) = store.record_started(&name)
        {
            eprintln!("Could not record instance recency: {error}");
        }
        reservation.commit();
        self.changed();
        let launcher = self.clone();
        let (sender, exit) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let result = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Ok(status.code().unwrap_or(-1)),
                    Err(error) => break Err(error.to_string()),
                    Ok(None) => {}
                }
                // This worker exists only while a game runs. It owns the process
                // handle for both termination and reaping on every platform.
                match requests.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok(Request::Memory(reply)) => {
                        let _ = reply.send(crate::memory::used(&child));
                    }
                    Ok(Request::Kill(reply)) => {
                        let done = child.kill();
                        if done.is_ok()
                            && let Ok(mut killed) = launcher.killed.lock()
                        {
                            killed.insert(name.clone());
                        }
                        let _ =
                            reply.send(done.map_err(|_| "No se pudo terminar Minecraft".into()));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break child
                            .wait()
                            .map(|status| status.code().unwrap_or(-1))
                            .map_err(|e| e.to_string());
                    }
                }
            };
            // The instance is still reserved as running: nothing can launch it meanwhile.
            if let Some((store, _, _)) = &session {
                let messages = crate::live_sync::collect(store, &name)
                    .unwrap_or_else(|error| vec![format!("[Noxmera Sync] Live Sync: {error}")]);
                if !messages.is_empty()
                    && let Ok(directory) = store.directory(&name)
                    && let Ok(log) = crate::storage::safe_relative(&directory, "noxmera-launch.log")
                    && let Ok(mut file) = OpenOptions::new().append(true).open(log)
                {
                    for message in messages {
                        let _ = writeln!(file, "{message}");
                    }
                }
            }
            // One that did not get to load took less than the instance needs.
            if let Some((store, _, _)) = &session
                && start.elapsed() >= SETTLED
                && let Some(used) = crate::memory::used(&child)
                && let Err(error) = crate::memory::remember(store, &name, used)
            {
                log::warn!("Could not write down the memory the game used: {error}");
            }
            if let Some((store, _, _)) = &session
                && let Ok(directory) = store.directory(&name)
            {
                let (stopped, failed) = (launcher.was_killed(&name), !matches!(result, Ok(0)));
                let well = worked(&directory, start.elapsed(), stopped, failed);
                if let Err(error) = crate::last_good::session_ended(store, &name, well) {
                    log::warn!("Could not remember the session that ended: {error}");
                }
            }
            if let Some((store, settings, uuid)) = session
                && settings.time().record
            {
                let seconds = start.elapsed().as_secs();
                if let Some(uuid) = uuid {
                    for error in AccountStore::new(store.paths().clone())
                        .record_instance_session(&name, &uuid, seconds)
                    {
                        eprintln!("No se pudo registrar el tiempo jugado: {error}");
                    }
                } else if let Err(error) = store.record_play_time(&name, seconds) {
                    eprintln!("No se pudo registrar el tiempo jugado: {error}");
                }
            }
            if let Ok(mut processes) = launcher.processes.lock() {
                processes.remove(&name);
            }
            if let Ok(mut active) = launcher.active.lock() {
                active.remove(&name);
            }
            launcher.changed();
            drop(natives);
            let _ = sender.send(result);
        });
        Ok(StartedGame {
            pid,
            settings,
            exit,
        })
    }
    pub fn reserve_modification(&self, name: &str) -> Result<InstanceModification, String> {
        Ok(InstanceModification {
            _reservation: self.reserve_state(name, GameState::Modifying)?,
        })
    }
    /// Allows a file change during Running only when the caller allows it (the
    /// user acknowledged the warning, or the content reloads in game). Serializes the
    /// write without holding the state mutex across filesystem work.
    pub fn reserve_file_change(
        &self,
        name: &str,
        allow_running: bool,
    ) -> Result<InstanceFileChange, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "No se pudo comprobar Minecraft")?;
        let mut changes = self
            .status_changes
            .lock()
            .map_err(|_| "No se pudo comprobar los archivos")?;
        if self.java_removing.load(Ordering::Acquire) || changes.contains(name) {
            return Err("Espera a que termine la operación actual".into());
        }
        let idle = match active.get(name) {
            Some(GameState::Running { .. }) if allow_running => None,
            Some(GameState::Running { .. }) => {
                return Err(
                    "La instancia está ocupada; confirma el cambio si Minecraft está abierto"
                        .into(),
                );
            }
            Some(_) => return Err("Espera a que termine la operación actual".into()),
            None => {
                active.insert(name.into(), GameState::Modifying);
                Some(InstanceModification {
                    _reservation: Reservation {
                        launcher: self.clone(),
                        name: name.into(),
                        committed: false,
                    },
                })
            }
        };
        changes.insert(name.into());
        self.changed();
        Ok(InstanceFileChange {
            launcher: self.clone(),
            name: name.into(),
            idle,
        })
    }
    pub fn reserve_java_removal(&self) -> Result<JavaRemoval, String> {
        let active = self
            .active
            .lock()
            .map_err(|_| "No se pudo comprobar Minecraft")?;
        if !active.is_empty()
            || !self
                .status_changes
                .lock()
                .map_err(|_| "No se pudo comprobar los archivos")?
                .is_empty()
            || self.java_removing.swap(true, Ordering::AcqRel)
        {
            return Err("Cierra Minecraft antes de eliminar Java".into());
        }
        self.changed();
        Ok(JavaRemoval(self.clone()))
    }
    pub fn state(&self, name: &str) -> Option<GameState> {
        self.active.lock().ok()?.get(name).copied()
    }
    pub fn has_active_games(&self) -> bool {
        self.java_removing.load(Ordering::Acquire)
            || self.active.lock().map_or(true, |active| !active.is_empty())
    }
    pub fn has_running_games(&self) -> bool {
        self.active.lock().map_or(true, |active| {
            active
                .values()
                .any(|state| matches!(state, GameState::Running { .. }))
        })
    }
    pub fn is_active(&self, name: &str) -> bool {
        self.active
            .lock()
            .is_ok_and(|active| active.contains_key(name))
    }
    fn reserve(&self, name: &str) -> Result<Reservation, String> {
        self.reserve_state(name, GameState::Preparing)
    }
    fn reserve_state(&self, name: &str, state: GameState) -> Result<Reservation, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "No se pudo comprobar el proceso")?;
        if self.java_removing.load(Ordering::Acquire) {
            return Err("Espera a que termine la eliminación de Java".into());
        }
        if self
            .status_changes
            .lock()
            .map_err(|_| "No se pudo comprobar los archivos")?
            .contains(name)
        {
            return Err("Espera a que termine el cambio de archivos".into());
        }
        if active.contains_key(name) {
            return Err("Esta instancia ya se está preparando o está en ejecución".into());
        }
        active.insert(name.to_owned(), state);
        self.changed();
        Ok(Reservation {
            launcher: self.clone(),
            name: name.to_owned(),
            committed: false,
        })
    }
    pub async fn launch(
        &self,
        store: InstanceStore,
        name: String,
        progress: PreparationCallback,
    ) -> Result<StartedGame, LaunchError> {
        self.launch_with_auth(store, name, progress, crate::auth::AuthService::default())
            .await
    }
    async fn launch_with_auth(
        &self,
        store: InstanceStore,
        name: String,
        progress: PreparationCallback,
        auth: crate::auth::AuthService,
    ) -> Result<StartedGame, LaunchError> {
        self.launch_with_auth_and_server(store, name, progress, auth, None)
            .await
    }
    /// Join one server without changing the instance's saved auto-join preference.
    pub async fn launch_server(
        &self,
        store: InstanceStore,
        name: String,
        progress: PreparationCallback,
        server: String,
    ) -> Result<StartedGame, LaunchError> {
        crate::instance_options::server_address(&server)?;
        self.launch_with_auth_and_server(
            store,
            name,
            progress,
            crate::auth::AuthService::default(),
            Some(server),
        )
        .await
    }
    async fn launch_with_auth_and_server(
        &self,
        store: InstanceStore,
        name: String,
        progress: PreparationCallback,
        auth: crate::auth::AuthService,
        server: Option<String>,
    ) -> Result<StartedGame, LaunchError> {
        let read = store.clone();
        let instance_name = name.clone();
        let followed = tokio::task::spawn_blocking(move || {
            crate::global::recover_instance(&read, &instance_name)?;
            crate::global::binding(&read, &instance_name)
        })
        .await
        .map_err(|_| "No se pudo recuperar la instancia Global")??
        .is_some();
        let mut global_messages = Vec::new();
        if followed {
            let stage = Stage::new(&progress, 0., 0.02);
            let result = crate::global::update(
                store.clone(),
                name.clone(),
                self.clone(),
                crate::mod_catalog::DownloadControl::default(),
                Arc::new(move |update| {
                    stage.report(
                        &update.message,
                        update
                            .bytes
                            .filter(|(_, total)| *total > 0)
                            .map(|(done, total)| {
                                ((done as f64 / total as f64 * 1000.) as usize, 1000)
                            }),
                    )
                }),
            )
            .await;
            if let Err(error) = result {
                global_messages.push(format!("Global: {error}. Se conserva la versión local."));
            }
        }
        let mut reservation = self.reserve(&name)?;
        Stage::new(&progress, 0., 0.05).report("Preparando Minecraft…", None);
        let read = store.clone();
        let instance_name = name.clone();
        let (mut instance, snapshot, mut sync_messages) = tokio::task::spawn_blocking(move || {
            let document = read.load(&instance_name).map_err(|e| e.to_string())?;
            let snapshot = AccountStore::new(read.paths().clone()).load()?;
            if snapshot.profile.is_none() {
                return Err("Inicia sesión desde el perfil antes de lanzar Minecraft".into());
            }
            let defaults = crate::launcher_settings::LauncherSettings::load(read.paths().root())?;
            let directory = read.directory(&instance_name).map_err(|e| e.to_string())?;
            let mut sync_messages =
                crate::mod_settings::prepare_pending(&directory, &document.instance.version);
            // Live Sync compares against what the game starts with, Noxmera's writes included.
            if let Err(error) = crate::live_sync::snapshot(read.paths(), &directory) {
                sync_messages.push(format!("[Noxmera Sync] Live Sync: {error}"));
            }
            Ok::<_, String>((
                defaults.resolve_instance(&document.instance)?,
                snapshot,
                sync_messages,
            ))
        })
        .await
        .map_err(|_| "No se pudo leer la instancia")??;
        sync_messages.extend(global_messages);
        if let Some(server) = server {
            instance.launch_settings.auto_join =
                Some(crate::instance_options::AutoJoin::Server(server));
        }
        // Modpack installation requires its overrides and manifest; never silently launch an incomplete pack.
        if instance.modpack_version.is_some()
            && !crate::mod_catalog::modpack::is_installed(&instance)
        {
            return Err(
                "Este modpack no tiene una instalación completa. Instálalo desde el catálogo"
                    .into(),
            );
        }
        let paths = store.paths().clone();
        let lock_paths = paths.clone();
        let _installation_lock = tokio::task::spawn_blocking(move || {
            let path =
                crate::storage::safe_relative(lock_paths.root(), ".noxmera-game-install.lock")?;
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(path)
                .map_err(|e| e.to_string())?;
            file.try_lock()
                .map_err(|_| "Hay otra preparación del juego en curso. Espera a que termine")?;
            Ok::<_, String>(file)
        })
        .await
        .map_err(|_| "No se pudo coordinar la instalación")??;
        let details = install::vanilla(
            &paths,
            &instance.version,
            &Stage::new(&progress, 0., 0.05).text(),
        )
        .await?;
        let architecture = game_architecture(&details.libraries);
        let requirement = requirement_from_details(&details)?;
        Stage::new(&progress, 0.05, 0.10).report("Localizando Java…", None);
        let find_paths = paths.clone();
        let java = instance.java_bin.clone();
        let java = tokio::task::spawn_blocking(move || -> Result<PathBuf, LaunchError> {
            if let Some(java) = java.filter(|path| !path.trim().is_empty()) {
                let java = PathBuf::from(java);
                if !java.is_file() {
                    return Err(LaunchError::JavaRequired {
                        requirement,
                        message: "El ejecutable configurado ya no existe.".into(),
                    });
                }
                crate::java::check_architecture(&java, &requirement.architecture).map_err(
                    |message| LaunchError::JavaRequired {
                        requirement,
                        message,
                    },
                )?;
                Ok(java)
            } else {
                crate::java::discover(&find_paths, &requirement)
                    .map(|java| java.executable)
                    .ok_or_else(|| LaunchError::JavaRequired {
                        requirement,
                        message: "Descarga una instalación compatible.".into(),
                    })
            }
        })
        .await
        .map_err(|_| "No se pudo localizar Java")??;
        let game_dir = store.directory(&name).map_err(|e| e.to_string())?;
        let client = install::client(
            &paths,
            &instance.version,
            &details,
            &Stage::new(&progress, 0.10, 0.20).text(),
        )
        .await?;
        let loader = install::loader(
            &paths,
            &instance,
            &java,
            &Stage::new(&progress, 0.20, 0.35).text(),
        )
        .await?;
        let mut classpath = if let Some(loader) = &loader {
            install::libraries(
                &paths,
                loader,
                architecture,
                &Stage::new(&progress, 0.35, 0.42),
            )
            .await?
        } else {
            Vec::new()
        };
        classpath.extend(
            install::libraries(
                &paths,
                &details,
                architecture,
                &Stage::new(&progress, 0.42, 0.50),
            )
            .await?,
        );
        classpath = classpath::merge(&paths, &details, loader.as_ref(), architecture, classpath)?;
        if !instance
            .loader
            .as_deref()
            .is_some_and(|loader| loader.eq_ignore_ascii_case("neoforge"))
        {
            classpath.push(client);
        }
        let asset_index = install::assets(
            &paths,
            &details,
            &game_dir,
            &Stage::new(&progress, 0.50, 0.95),
        )
        .await?;
        Stage::new(&progress, 0.95, 1.).report("Comprobando sesión e iniciando Java…", None);
        let profile = auth
            .validate(snapshot.profile.ok_or("No hay cuenta")?)
            .await?;
        // Minecraft loads the player's own skin from Mojang's session server, which
        // answers the same profile about once a minute. If Global just asked for it,
        // wait out the rest so the game does not start without its skin.
        let wait = crate::global::profile_quota_wait(&profile.uuid);
        if !wait.is_zero() {
            log::info!(
                "Waiting {} ms before launch so Minecraft can load the player skin",
                wait.as_millis()
            );
            Stage::new(&progress, 0.95, 1.).report("Esperando a Mojang para cargar tu skin…", None);
            tokio::time::sleep(wait).await;
        }
        let accounts = AccountStore::new(paths.clone());
        let revision = snapshot.revision;
        let launch_self = self.clone();
        let process_name = name.clone();
        let started = tokio::task::spawn_blocking(move || {
            // CAS prevents a logout/account change during downloads from restoring or launching the old session.
            accounts.save(&profile, &revision)?;
            if let Some(message) = crate::mod_settings::prepare_fullscreen(&game_dir, &profile.uuid)
            {
                sync_messages.push(message);
            }
            let natives_root = crate::storage::safe_relative(&game_dir, ".noxmera-natives")?;
            std::fs::create_dir_all(&natives_root).map_err(|e| e.to_string())?;
            let natives = tempfile::tempdir_in(natives_root).map_err(|e| e.to_string())?;
            extract_natives(&paths, &details, architecture, natives.path())?;
            let mut command = command(
                &instance,
                &details,
                loader.as_ref(),
                &profile,
                &paths,
                &game_dir,
                natives.path(),
                &classpath,
                &asset_index,
                &java,
            )?;
            // Before the log of the previous session is lost.
            if let Err(error) = crate::last_good::session_started(&store, &process_name) {
                log::warn!("Could not write down what the instance has: {error}");
            }
            let log_path = crate::storage::safe_relative(&game_dir, "noxmera-launch.log")?;
            let mut log = File::create(log_path).map_err(|e| e.to_string())?;
            for message in sync_messages {
                writeln!(log, "{message}").map_err(|e| e.to_string())?;
            }
            command
                .stdout(log.try_clone().map_err(|e| e.to_string())?)
                .stderr(log)
                .stdin(Stdio::null());
            let child = command.spawn().map_err(|e| java_start_error(&e))?;
            launch_self.track_session(
                process_name,
                child,
                natives,
                &mut reservation,
                Some((
                    store,
                    instance.launch_settings.clone(),
                    Some(profile.uuid.clone()),
                )),
            )
        })
        .await
        .map_err(|_| "No se pudo iniciar el proceso")??;
        Stage::new(&progress, 1., 1.).report("Minecraft iniciado", None);
        Ok(started)
    }
}
#[allow(clippy::too_many_arguments)]
fn command(
    instance: &Instance,
    vanilla: &VersionDetails,
    loader: Option<&VersionDetails>,
    profile: &MinecraftProfile,
    paths: &LauncherPaths,
    game: &Path,
    natives: &Path,
    classpath: &[PathBuf],
    asset_index: &str,
    java: &Path,
) -> Result<Command, String> {
    let mut seen = HashSet::new();
    let classpath =
        std::env::join_paths(classpath.iter().filter(|path| seen.insert((*path).clone())))
            .map_err(|_| "Classpath inválido")?;
    let metadata = LaunchMetadata {
        player_name: profile.name.clone(),
        uuid: profile.uuid.clone(),
        access_token: profile.access_token.clone(),
        user_type: "msa".into(),
        version_id: instance.version.clone(),
        asset_index: asset_index.into(),
        game_directory: game.to_string_lossy().into(),
        assets_root: paths.root().join("assets").to_string_lossy().into(),
        natives_directory: natives.to_string_lossy().into(),
        classpath: classpath.to_string_lossy().into(),
        library_directory: paths.root().join("libraries").to_string_lossy().into(),
        architecture: game_architecture(&vanilla.libraries),
        version_type: vanilla.version_type.clone().unwrap_or("release".into()),
    };
    let mut jvm = Vec::new();
    let mut game_args = Vec::new();
    let legacy_loader_args = loader.and_then(|loader| loader._minecraft_arguments.as_ref());
    if let Some(arguments) = &vanilla.arguments {
        if let Some(args) = &arguments.jvm {
            jvm.extend(parse_args_list(args, &metadata));
        }
        if let Some(args) = &arguments.game
            && legacy_loader_args.is_none()
        {
            game_args.extend(parse_args_list(args, &metadata));
        }
    } else if let Some(arguments) = legacy_loader_args.or(vanilla._minecraft_arguments.as_ref()) {
        game_args.extend(
            arguments
                .split_whitespace()
                .map(|arg| expand_string(arg, &metadata)),
        );
    }
    if vanilla.arguments.is_some()
        && let Some(arguments) = legacy_loader_args
    {
        game_args.extend(
            arguments
                .split_whitespace()
                .map(|arg| expand_string(arg, &metadata)),
        );
    }
    if let Some(arguments) = loader.and_then(|loader| loader.arguments.as_ref()) {
        if let Some(args) = &arguments.jvm {
            jvm.extend(parse_args_list(args, &metadata));
        }
        if let Some(args) = &arguments.game {
            game_args.extend(parse_args_list(args, &metadata));
        }
    }
    options::game_arguments(instance, vanilla, game, &mut game_args)?;
    let custom_jvm =
        crate::instance_options::java_arguments(&instance.launch_settings.java_arguments)?;
    let mut command = Command::new(java);
    command.current_dir(game).args(crate::memory::arguments(
        instance.min_memory,
        instance.max_memory,
    )?);
    command.arg("-Djava.net.preferIPv4Stack=true");
    let lwjgl3 = vanilla
        .libraries
        .iter()
        .any(|library| library.name.starts_with("org.lwjgl:lwjgl:"));
    if cfg!(target_os = "macos") && lwjgl3 && !jvm.iter().any(|arg| arg == "-XstartOnFirstThread") {
        command.arg("-XstartOnFirstThread");
    }
    command
        .args(without_classpath(jvm))
        .args(custom_jvm)
        .arg(format!(
            "-Djava.library.path={}",
            metadata.natives_directory
        ));
    command
        .arg("-cp")
        .arg(classpath)
        .arg(loader.map_or(&vanilla.main_class, |loader| &loader.main_class));
    command.args(game_args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    Ok(command)
}
fn without_classpath(args: Vec<String>) -> Vec<String> {
    let mut result = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if matches!(arg.as_str(), "-cp" | "-classpath" | "--class-path") {
            iter.next();
        } else if !arg.starts_with("--class-path=") {
            result.push(arg);
        }
    }
    result
}
fn extract_natives(
    paths: &LauncherPaths,
    details: &VersionDetails,
    architecture: &str,
    output: &Path,
) -> Result<(), String> {
    let mut total = 0;
    for library in &details.libraries {
        if !should_use_artifact(library, architecture) {
            continue;
        }
        if let Some(classifiers) = library
            .downloads
            .as_ref()
            .and_then(|d| d.classifiers.as_ref())
        {
            for (key, artifact) in classifiers {
                if !is_correct_arch(key, architecture) {
                    continue;
                }
                let path =
                    crate::storage::safe_relative(&paths.root().join("libraries"), &artifact.path)?;
                let mut zip = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                for index in 0..zip.len() {
                    let mut file = zip.by_index(index).map_err(|e| e.to_string())?;
                    let entry = file.name().map_err(|e| e.to_string())?.into_owned();
                    if ![".dll", ".so", ".dylib", ".jnilib"]
                        .iter()
                        .any(|suffix| entry.ends_with(suffix))
                    {
                        continue;
                    }
                    total += file.size();
                    if total > 128 * 1024 * 1024 {
                        return Err(
                            "Las bibliotecas nativas superan el límite de extracción".into()
                        );
                    }
                    let name = Path::new(&entry)
                        .file_name()
                        .ok_or("Biblioteca nativa sin nombre")?
                        .to_string_lossy();
                    let target = crate::storage::safe_relative(output, &name)?;
                    let mut out = File::create(target).map_err(|e| e.to_string())?;
                    let size = file.size();
                    let count = std::io::copy(&mut file.by_ref().take(size + 1), &mut out)
                        .map_err(|e| e.to_string())?;
                    if count != file.size() {
                        return Err("Biblioteca nativa truncada".into());
                    }
                    out.flush().map_err(|e| e.to_string())?;
                }
            }
        }
    }
    Ok(())
}
/// macOS without Rosetta cannot run the Intel Java of versions older than Apple
/// silicon support (EBADARCH, "Bad CPU type in executable").
const ROSETTA_MISSING: &str = "Esta versión necesita Rosetta. Instálala con «softwareupdate --install-rosetta» en Terminal y vuelve a jugar.";

fn java_start_error(error: &std::io::Error) -> String {
    if cfg!(target_os = "macos") && error.raw_os_error() == Some(86) {
        return ROSETTA_MISSING.to_owned();
    }
    format!("No se pudo iniciar Java: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Whoever always ends with Stop also has a session to go back to.
    #[test]
    fn a_stopped_session_counts_when_it_was_long_and_did_not_crash() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("noxmera-launch.log");
        std::fs::write(&log, "[main/INFO]: Loading Minecraft\n").unwrap();
        let after = |seconds, stopped, failed| {
            let lasted = std::time::Duration::from_secs(seconds);
            worked(folder.path(), lasted, stopped, failed)
        };
        assert!(after(60, false, false) && !after(59, false, false));
        assert!(!after(3600, false, true), "it closed with an error");
        assert!(after(600, true, true) && !after(599, true, true));
        let error = "Mod 'Extra' (extra) 1.0 requires any version of lib, which is missing!\n";
        std::fs::write(&log, error).unwrap();
        assert!(!after(3600, true, true), "it was stopped because it failed");
    }
    #[test]
    fn status_changes_preserve_running_games_and_block_racing_launches() {
        let game = GameLauncher::default();
        let running = GameState::Running {
            pid: 42,
            generation: 7,
        };
        game.active.lock().unwrap().insert("live".into(), running);
        assert!(game.reserve_file_change("live", false).is_err());
        let change = game.reserve_file_change("live", true).unwrap();
        assert_eq!(game.state("live"), Some(running));
        assert!(game.reserve_file_change("live", true).is_err());
        assert!(game.reserve_modification("live").is_err());
        // Reaping a game cannot allow a new launch through an unfinished rename.
        game.active.lock().unwrap().remove("live");
        assert!(game.reserve("live").is_err());
        assert!(game.reserve_java_removal().is_err());
        drop(change);
        let idle = game.reserve_file_change("live", false).unwrap();
        assert_eq!(game.state("live"), Some(GameState::Modifying));
        assert!(game.reserve("live").is_err());
        drop(idle);
        assert_eq!(game.state("live"), None);
        for state in [GameState::Preparing, GameState::Modifying] {
            let guard = game.reserve_state("live", state).unwrap();
            assert!(game.reserve_file_change("live", true).is_err());
            drop(guard);
        }
        let java = game.reserve_java_removal().unwrap();
        assert!(game.reserve_file_change("live", true).is_err());
        drop(java);
        let change = game.reserve_file_change("live", false).unwrap();
        drop(change);
        assert!(game.reserve("live").is_ok());
    }
    use std::fs;
    #[tokio::test]
    async fn missing_configured_java_preserves_actual_requirement_for_recovery() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let store = InstanceStore::new(paths.clone());
        let mut instance = Instance::new("Legacy".into(), "1.12.2".into());
        instance.java_bin = Some(
            root.path()
                .join("missing-java")
                .to_string_lossy()
                .into_owned(),
        );
        store.create(&instance).unwrap();
        let accounts = AccountStore::new(paths.clone());
        accounts
            .save(
                &MinecraftProfile {
                    name: "Fixture".into(),
                    uuid: "fixture".into(),
                    skin_url: "".into(),
                    access_token: "FAKE-TOKEN".into(),
                    refresh_token: None,
                },
                &accounts.load().unwrap().revision,
            )
            .unwrap();
        let folder = root.path().join("versions/1.12.2");
        fs::create_dir_all(&folder).unwrap();
        let launcher = GameLauncher::default();
        for major in [8, 21] {
            fs::write(folder.join("1.12.2.json"),serde_json::to_vec(&serde_json::json!({
                "mainClass":"fixture.Main","libraries":[],"javaVersion":{"component":"fixture","majorVersion":major}
            })).unwrap()).unwrap();
            let result = launcher
                .launch(store.clone(), "Legacy".into(), Arc::new(|_| {}))
                .await;
            let error = match result {
                Err(error) => error,
                Ok(_) => panic!("Missing Java must block launch"),
            };
            assert_eq!(
                error.java_requirement(),
                Some(&RuntimeRequirement {
                    major,
                    architecture: game_architecture(&[]).into()
                })
            );
            assert!(!launcher.is_active("Legacy"));
        }
    }
    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn kill_targets_only_owned_processes_and_notifies_editors() {
        let launcher = GameLauncher::default();
        let mut changes = launcher.subscribe();
        let mut first = launcher.reserve("First").unwrap();
        assert!(!launcher.has_running_games());
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        assert!(launcher.kill("First").await.is_err()); // Preparing has no game to kill.
        let spawn = || {
            #[cfg(unix)]
            let mut command = Command::new("sleep");
            #[cfg(unix)]
            command.arg("30");
            #[cfg(windows)]
            let mut command = Command::new("ping.exe");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command
                    .args(["-n", "31", "127.0.0.1"])
                    .creation_flags(0x08000000);
            }
            command
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let natives = tempfile::tempdir().unwrap();
        let natives_path = natives.path().to_owned();
        let started = launcher
            .track_process("First".into(), spawn(), natives, &mut first)
            .unwrap();
        assert!(launcher.has_running_games());
        assert!(matches!(
            launcher.state("First"),
            Some(GameState::Running { .. })
        ));
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        let mut second = launcher.reserve("Second").unwrap();
        let other = launcher
            .track_process(
                "Second".into(),
                spawn(),
                tempfile::tempdir().unwrap(),
                &mut second,
            )
            .unwrap();
        assert!(launcher.kill("Missing").await.is_err());
        changes.borrow_and_update();
        // Each worker answers for its own process.
        let mut open = launcher.memory_in_use();
        open.sort();
        #[cfg(windows)]
        assert!(matches!(&open[..], [(a, 1..), (b, 1..)] if a == "First" && b == "Second"));
        #[cfg(not(windows))]
        assert!(open.is_empty());
        launcher.kill("First").await.unwrap();
        let code = tokio::time::timeout(std::time::Duration::from_secs(2), started.exit)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_ne!(code, 0);
        assert!(launcher.was_killed("First") && !launcher.was_killed("Second"));
        assert!(!launcher.is_active("First"));
        assert!(!natives_path.exists());
        assert!(launcher.is_active("Second"));
        assert!(launcher.has_running_games());
        assert!(changes.has_changed().unwrap());
        assert!(launcher.kill("First").await.is_err());
        launcher.kill("Second").await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), other.exit)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!launcher.is_active("Second"));
        assert!(!launcher.has_running_games());
        // A terminated instance can reserve a new launch immediately.
        assert!(launcher.reserve("First").is_ok());
        let modification = launcher.reserve_modification("Modifying").unwrap();
        assert!(launcher.kill("Modifying").await.is_err());
        drop(modification);
    }
    #[test]
    fn java_removal_and_game_preparation_cannot_race() {
        let game = GameLauncher::default();
        let removal = game.reserve_java_removal().unwrap();
        assert!(game.reserve("Fixture").is_err());
        assert!(game.reserve_java_removal().is_err());
        drop(removal);
        let launch = game.reserve("Fixture").unwrap();
        assert!(game.reserve_java_removal().is_err());
        drop(launch);
        assert!(game.reserve_java_removal().is_ok());
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn launch_downloads_verified_files_spawns_and_reaps_a_fixture_process() {
        use sha1::{Digest, Sha1};
        use std::{net::TcpListener, os::unix::fs::PermissionsExt};
        let root = tempfile::Builder::new()
            .prefix("noxmera game fixture ")
            .tempdir()
            .unwrap();
        let paths = LauncherPaths::new(root.path());
        let store = InstanceStore::new(paths.clone());
        let java = root.path().join("fake-java");
        std::fs::write(
            &java,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\nprintf 'fixture-game\\n'\nprintf 'fixture-error\\n' >&2\nprintf partial\nexit 7\n",
        )
        .unwrap();
        std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut instance = Instance::new("Fixture".into(), "fixture".into());
        let mut defaults = crate::launcher_settings::LauncherSettings::default();
        defaults.java.executable = Some(java.to_string_lossy().into_owned());
        defaults.java.minimum_memory = 768;
        defaults.java.maximum_memory = 4096;
        defaults.java.arguments = "-Dglobal=ignored".into();
        defaults.minecraft.window.width = 1000;
        defaults.minecraft.console.show_on_launch = false;
        defaults.save(root.path()).unwrap();
        instance.launch_settings.java_arguments = r#"-XX:+UseG1GC "-Dlabel=two words""#.into();
        instance.launch_settings.game_window = Some(crate::instance_options::GameWindow {
            width: 1280,
            height: 720,
            ..Default::default()
        });
        instance.launch_settings.auto_join = Some(crate::instance_options::AutoJoin::Server(
            "localhost:25566".into(),
        ));
        store.create(&instance).unwrap();
        let account_store = AccountStore::new(paths.clone());
        let revision = account_store.load().unwrap().revision;
        account_store
            .save(
                &MinecraftProfile {
                    name: "Fixture".into(),
                    uuid: "fixture-uuid".into(),
                    skin_url: "".into(),
                    access_token: "FAKE-TOKEN".into(),
                    refresh_token: None,
                },
                &revision,
            )
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let client = b"fixture-client".to_vec();
        let client_sha = hex::encode(Sha1::digest(&client));
        let index = b"{\"objects\":{}}".to_vec();
        let index_sha = hex::encode(Sha1::digest(&index));
        let details = serde_json::json!({
            "mainClass": "net.minecraft.client.main.Main", "libraries": [],
            "downloads": {"client": {"url": format!("{base}/client"), "size": client.len(), "sha1": client_sha}},
            "assetIndex": {"id":"fixture-index", "url":format!("{base}/index"), "size":index.len(), "sha1":index_sha},
            "arguments":{"game":["--username","${auth_player_name}"]}
        });
        let version = root.path().join("versions/fixture");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(version.join("fixture.json"), details.to_string()).unwrap();
        // Existing corrupt files are replaced only after a valid download.
        std::fs::write(version.join("fixture.jar"), b"corrupt").unwrap();
        let server = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut requests = 0;
            while requests < 3 {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Fixture server timed out"
                );
                let (mut stream, _) = match listener.accept() {
                    Ok(stream) => stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let request = String::from_utf8(request).unwrap();
                let body: &[u8] = if request.starts_with("GET /client ") {
                    &client
                } else if request.starts_with("GET /index ") {
                    &index
                } else {
                    assert!(request.starts_with("GET /profile "));
                    b"{\"id\":\"fixture-uuid\",\"name\":\"Fixture\",\"skins\":[]}"
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
                requests += 1;
            }
        });
        let launcher = GameLauncher::default();
        let started = launcher
            .launch_with_auth_and_server(
                store.clone(),
                "Fixture".into(),
                Arc::new(|_| {}),
                crate::auth::AuthService::profile_at(format!("{base}/profile")),
                Some("localhost:25567".into()),
            )
            .await
            .unwrap();
        assert!(started.pid > 0);
        assert!(!started.settings.console().show_on_launch);
        assert_eq!(started.exit.await.unwrap().unwrap(), 7);
        assert!(!launcher.is_active("Fixture"));
        let game = store.directory("Fixture").unwrap();
        let args = std::fs::read_to_string(game.join("args.txt")).unwrap();
        assert!(args.contains("net.minecraft.client.main.Main"));
        assert!(args.contains("--username\nFixture"));
        assert!(args.contains("-Dlabel=two words\n"));
        assert!(args.contains("-Xms768M\n-Xmx4096M"));
        assert!(!args.contains("-Dglobal=ignored"));
        assert_eq!(store.load("Fixture").unwrap().instance, instance);
        assert!(args.contains("--width\n1280\n--height\n720"));
        assert!(args.contains("--server\nlocalhost\n--port\n25567"));
        assert_eq!(store.play_time("Fixture").unwrap().sessions, 1);
        assert!(account_store.played_time("fixture-uuid").unwrap().is_some());
        assert_eq!(
            std::fs::read(game.join("noxmera-launch.log")).unwrap(),
            b"fixture-game\nfixture-error\npartial"
        );
        assert_eq!(
            std::fs::read(version.join("fixture.jar")).unwrap(),
            b"fixture-client"
        );
        assert_eq!(
            std::fs::read_dir(game.join(".noxmera-natives"))
                .unwrap()
                .count(),
            0
        );
        server.join().unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn recording_disabled_never_writes_play_time_on_process_exit() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("Fixture".into(), "1.21.1".into()))
            .unwrap();
        let launcher = GameLauncher::default();
        let mut reservation = launcher.reserve("Fixture").unwrap();
        let child = Command::new("true").spawn().unwrap();
        let settings = crate::instance_options::LaunchSettings {
            game_time: Some(crate::instance_options::GameTime {
                show: true,
                record: false,
            }),
            ..Default::default()
        };
        let started = launcher
            .track_session(
                "Fixture".into(),
                child,
                tempfile::tempdir().unwrap(),
                &mut reservation,
                Some((store.clone(), settings, Some("fixture-account".into()))),
            )
            .unwrap();
        assert_eq!(started.exit.await.unwrap().unwrap(), 0);
        assert_eq!(store.play_time("Fixture").unwrap().sessions, 0);
        assert!(!root.path().join("account-playtime.json").exists());
        assert!(
            !store
                .directory("Fixture")
                .unwrap()
                .join("noxmera-playtime.json")
                .exists()
        );
    }
    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn completed_session_keeps_original_account_after_switch_and_logout() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let store = InstanceStore::new(paths.clone());
        store
            .create(&Instance::new("Fixture".into(), "26.2".into()))
            .unwrap();
        let accounts = AccountStore::new(paths);
        for uuid in ["original", "current"] {
            accounts
                .save(
                    &MinecraftProfile {
                        uuid: uuid.into(),
                        name: uuid.into(),
                        skin_url: String::new(),
                        access_token: "FAKE-TOKEN".into(),
                        refresh_token: None,
                    },
                    &accounts.load().unwrap().revision,
                )
                .unwrap();
        }
        accounts
            .logout_account("original", &accounts.load().unwrap().revision)
            .unwrap();
        let launcher = GameLauncher::default();
        let mut reservation = launcher.reserve("Fixture").unwrap();
        #[cfg(unix)]
        let mut command = Command::new("true");
        #[cfg(windows)]
        let mut command = Command::new("cmd.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.args(["/C", "exit", "0"]).creation_flags(0x08000000);
        }
        let started = launcher
            .track_session(
                "Fixture".into(),
                command.spawn().unwrap(),
                tempfile::tempdir().unwrap(),
                &mut reservation,
                Some((store.clone(), Default::default(), Some("original".into()))),
            )
            .unwrap();
        assert_eq!(started.exit.await.unwrap().unwrap(), 0);
        assert!(accounts.played_time("original").unwrap().is_some());
        assert_eq!(accounts.played_time("current").unwrap(), None);
        assert_eq!(accounts.load().unwrap().profile.unwrap().uuid, "current");
        store.delete("Fixture").unwrap();
        assert!(accounts.played_time("original").unwrap().is_some());
    }
    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn successful_spawn_records_recency_even_without_duration_tracking() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        store
            .create(&Instance::new("Fixture".into(), "26.2".into()))
            .unwrap();
        let before = store.activity("Fixture").unwrap();
        let launcher = GameLauncher::default();
        let mut reservation = launcher.reserve("Fixture").unwrap();
        assert_eq!(store.activity("Fixture").unwrap(), before);
        #[cfg(unix)]
        let mut command = Command::new("true");
        #[cfg(windows)]
        let mut command = Command::new("cmd.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.args(["/C", "exit", "0"]).creation_flags(0x08000000);
        }
        let child = command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let settings = crate::instance_options::LaunchSettings {
            game_time: Some(crate::instance_options::GameTime {
                show: false,
                record: false,
            }),
            ..Default::default()
        };
        let started = launcher
            .track_session(
                "Fixture".into(),
                child,
                tempfile::tempdir().unwrap(),
                &mut reservation,
                Some((store.clone(), settings, Some("fixture-account".into()))),
            )
            .unwrap();
        assert!(store.activity("Fixture").unwrap().last_started_at > before.latest());
        assert_eq!(started.exit.await.unwrap().unwrap(), 0);
        assert!(!root.path().join("account-playtime.json").exists());
        assert!(
            !store
                .directory("Fixture")
                .unwrap()
                .join("noxmera-playtime.json")
                .exists()
        );
    }
    #[test]
    fn reservations_reject_duplicate_launches_and_release_on_failure() {
        let launcher = GameLauncher::default();
        let reservation = launcher.reserve("Example").unwrap();
        assert!(launcher.is_active("Example"));
        assert_eq!(launcher.state("Example"), Some(GameState::Preparing));
        assert!(launcher.reserve("Example").is_err());
        drop(reservation);
        assert!(!launcher.is_active("Example"));
        let modification = launcher.reserve_modification("Example").unwrap();
        assert_eq!(launcher.state("Example"), Some(GameState::Modifying));
        assert!(launcher.reserve("Example").is_err());
        drop(modification);
        assert!(launcher.reserve("Example").is_ok());
    }
    #[test]
    fn command_preserves_spaces_macos_options_and_exact_loader_profile() {
        let details: VersionDetails = serde_json::from_value(serde_json::json!({"mainClass":"Vanilla", "libraries":[{"name":"org.lwjgl:lwjgl:3.3.3"}], "arguments":{"jvm":["-cp","${classpath}","-Dsome=${game_directory}"],"game":["--username","${auth_player_name}","--accessToken","${auth_access_token}"]}})).unwrap();
        let loader: VersionDetails = serde_json::from_value(serde_json::json!({"mainClass":"Fabric", "libraries":[], "arguments":{"jvm":["-Dloader=0.16.10"]}})).unwrap();
        let profile = MinecraftProfile {
            name: "Player".into(),
            uuid: "uuid".into(),
            skin_url: "".into(),
            access_token: "FAKE-TOKEN".into(),
            refresh_token: None,
        };
        let instance = Instance::new("Test".into(), "1.21.1".into());
        let paths = LauncherPaths::new("/path with spaces");
        let command = command(
            &instance,
            &details,
            Some(&loader),
            &profile,
            &paths,
            Path::new("/game with spaces"),
            Path::new("/natives"),
            &[
                PathBuf::from("/lib with spaces.jar"),
                PathBuf::from("/lib with spaces.jar"),
            ],
            "17",
            Path::new("/java"),
        )
        .unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args.iter().filter(|arg| arg.as_str() == "-cp").count(), 1);
        assert!(args.contains(&"/lib with spaces.jar".into()));
        assert!(args.contains(&"-Dsome=/game with spaces".into()));
        assert!(args.contains(&"Fabric".into()));
        assert!(args.contains(&"-Dloader=0.16.10".into()));
        #[cfg(target_os = "macos")]
        assert!(args.contains(&"-XstartOnFirstThread".into()));
    }
    #[test]
    fn java_that_cannot_start_says_why() {
        let missing = std::io::Error::from_raw_os_error(86);
        let message = java_start_error(&missing);
        if cfg!(target_os = "macos") {
            assert_eq!(message, ROSETTA_MISSING);
        } else {
            assert!(message.starts_with("No se pudo iniciar Java: "));
        }
        let other = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert!(java_start_error(&other).starts_with("No se pudo iniciar Java: "));
    }
    #[test]
    fn legacy_forge_arguments_replace_vanilla_and_lwjgl2_avoids_first_thread() {
        let vanilla: VersionDetails = serde_json::from_value(serde_json::json!({
            "mainClass":"net.minecraft.client.main.Main", "libraries":[{"name":"org.lwjgl.lwjgl:lwjgl:2.9.0"}],
            "minecraftArguments":"--username ${auth_player_name} --versionType release"
        })).unwrap();
        let loader: VersionDetails = serde_json::from_value(serde_json::json!({
            "mainClass":"net.minecraft.launchwrapper.Launch", "libraries":[],
            "minecraftArguments":"--username ${auth_player_name} --gameDir ${game_directory} --tweakClass net.minecraftforge.fml.common.launcher.FMLTweaker --versionType Forge"
        })).unwrap();
        let profile = MinecraftProfile {
            name: "Player".into(),
            uuid: "fixture".into(),
            skin_url: "".into(),
            access_token: "FAKE".into(),
            refresh_token: None,
        };
        let instance = Instance::new("Fixture".into(), "1.10.2".into());
        let command = command(
            &instance,
            &vanilla,
            Some(&loader),
            &profile,
            &LauncherPaths::new("/root"),
            Path::new("/game with spaces"),
            Path::new("/natives"),
            &[PathBuf::from("/forge.jar"), PathBuf::from("/minecraft.jar")],
            "1.10",
            Path::new("/java"),
        )
        .unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args.iter()
                .filter(|arg| arg.as_str() == "--username")
                .count(),
            1
        );
        assert!(!args.contains(&"release".into()));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--versionType", "Forge"])
        );
        assert!(args.windows(2).any(|pair| pair
            == [
                "--tweakClass",
                "net.minecraftforge.fml.common.launcher.FMLTweaker"
            ]));
        assert!(args.contains(&"net.minecraft.launchwrapper.Launch".into()));
        assert!(args.contains(&"/game with spaces".into()));
        assert!(!args.contains(&"-XstartOnFirstThread".into()));
    }
}
