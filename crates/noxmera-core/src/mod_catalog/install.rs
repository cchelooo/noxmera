//! Working out what a mod needs, and downloading it. Every file is verified in a temporary
//! folder before any reaches the instance.
use super::installed::InstalledRelease;
use super::*;
use crate::{
    InstanceStore,
    content::ContentKind,
    game::GameLauncher,
    mods::{Leaving, ModStore},
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tokio::io::AsyncWriteExt;

/// What a plan is made from.
#[derive(Default)]
pub(super) struct Request {
    pub choices: Vec<ChosenMod>,
    /// Versions already decided for other mods: dependencies, or installed mods that
    /// have to change too. They win over the version an author names.
    pub settled: HashMap<ModKey, ChosenMod>,
    pub dependencies: bool,
    pub optimization: Option<Leaving>,
}
/// Why a plan could not be made.
enum Unplanned {
    /// Two mods name different versions of the same dependency; this one is newer.
    Newer(ChosenMod),
    Failed(String),
}
impl<T: Into<String>> From<T> for Unplanned {
    fn from(error: T) -> Self {
        Self::Failed(error.into())
    }
}

impl CatalogApi {
    pub async fn plan(
        &self,
        store: InstanceStore,
        name: String,
        expected: Compatibility,
        choices: Vec<ChosenMod>,
    ) -> Result<InstallPlan, String> {
        let request = Request {
            choices,
            dependencies: true,
            ..Default::default()
        };
        self.plan_request(store, name, expected, request).await
    }
    /// A plan of Optimize instance: `leaving` is judged as already out of the way.
    pub async fn plan_optimization(
        &self,
        store: InstanceStore,
        name: String,
        expected: Compatibility,
        choices: Vec<ChosenMod>,
        leaving: Leaving,
    ) -> Result<InstallPlan, String> {
        let request = Request {
            choices,
            dependencies: true,
            optimization: Some(leaving),
            ..Default::default()
        };
        self.plan_request(store, name, expected, request).await
    }
    /// Explicit opt-out: validate selected releases without resolving their requirements.
    pub async fn plan_roots(
        &self,
        store: InstanceStore,
        name: String,
        expected: Compatibility,
        choices: Vec<ChosenMod>,
    ) -> Result<InstallPlan, String> {
        let request = Request {
            choices,
            ..Default::default()
        };
        self.plan_request(store, name, expected, request).await
    }
    pub(super) async fn plan_request(
        &self,
        store: InstanceStore,
        name: String,
        expected: Compatibility,
        mut request: Request,
    ) -> Result<InstallPlan, String> {
        // An author names the version they built with, rarely the only one that works:
        // the newest of them is tried, and the JARs' own ranges have the last word.
        for _ in 0..=MAX_MODS {
            match self.plan_once(&store, &name, &expected, &request).await {
                Ok(plan) => return Ok(plan),
                Err(Unplanned::Failed(error)) => return Err(error),
                Err(Unplanned::Newer(choice)) => {
                    let key = (choice.provider, choice.project.clone());
                    request.settled.insert(key, choice);
                }
            }
        }
        Err("El mod declara demasiadas dependencias".into())
    }
    async fn plan_once(
        &self,
        store: &InstanceStore,
        name: &str,
        expected: &Compatibility,
        request: &Request,
    ) -> Result<InstallPlan, Unplanned> {
        let choices = request.choices.clone();
        let optimization = &request.optimization;
        // A repair changes only mods of the instance: nobody picks any.
        if choices.len() > MAX_MODS || (choices.is_empty() && request.settled.is_empty()) {
            return Err(format!("Selecciona entre 1 y {MAX_MODS} mods").into());
        }
        if !expected.can_install() {
            return Err(
                "Esta instancia necesita Fabric, Quilt, Forge o NeoForge para instalar mods".into(),
            );
        }
        let mods = ModStore::for_content(store.clone(), name.to_owned(), expected.kind);
        let (instances, instance_name) = (store.clone(), name.to_owned());
        let (document, linked) = tokio::task::spawn_blocking(move || {
            let document = instances.load(&instance_name).map_err(|e| e.to_string())?;
            let linked = crate::global::binding(&instances, &instance_name)
                .is_ok_and(|binding| binding.is_some());
            Ok::<_, String>((document, linked))
        })
        .await
        .map_err(|_| "No se pudo leer la instancia")??;
        let compatibility = Compatibility::for_content(&document.instance, expected.kind);
        if &compatibility != expected {
            return Err(
                "El Minecraft o modloader de la instancia cambió. Vuelve a abrir Descargar".into(),
            );
        }
        let selected: HashMap<_, _> = choices
            .iter()
            .map(|choice| ((choice.provider, choice.project.clone()), choice.clone()))
            .collect();
        if selected.len() != choices.len() {
            return Err("No puedes seleccionar dos versiones del mismo proyecto".into());
        }
        let local = if expected.kind == ContentKind::Mod && optimization.is_none() {
            self.local_releases(&selected, &mods).await
        } else {
            vec![]
        };
        let settled = request
            .settled
            .iter()
            .filter(|(key, _)| !selected.contains_key(*key))
            .map(|(_, choice)| (choice.clone(), true));
        let mut pending: Vec<_> = settled
            .chain(choices.into_iter().map(|choice| (choice, false)))
            .collect();
        let mut resolved: HashMap<(Provider, String), String> = HashMap::new();
        let mut files: Vec<PlannedMod> = vec![];
        let mut published = vec![];
        let mut filenames = HashSet::new();
        let mut constraints = vec![];
        let mut total = 0u64;
        while let Some((mut choice, dependency)) = pending.pop() {
            let key = (choice.provider, choice.project.clone());
            if let Some(previous) = resolved.get(&key) {
                if previous != &choice.version {
                    let other = ChosenMod {
                        version: previous.clone(),
                        ..choice.clone()
                    };
                    let first = self.version(&other, &compatibility).await;
                    let second = self.version(&choice, &compatibility).await;
                    return Err(match (first, second) {
                        (Ok(first), Ok(second)) if first.published > second.published => {
                            Unplanned::Newer(other)
                        }
                        (_, Ok(_)) => Unplanned::Newer(choice),
                        _ => format!(
                            "Las dependencias requieren versiones distintas de {}",
                            choice.title
                        )
                        .into(),
                    });
                }
                continue;
            }
            if resolved.len() >= MAX_MODS {
                return Err(
                    format!("La selección y sus dependencias superan {MAX_MODS} mods").into(),
                );
            }
            let version = self.version(&choice, &compatibility).await?;
            if dependency
                && !selected.contains_key(&key)
                && let Ok(project) = self.project(choice.provider, &choice.project).await
            {
                choice.title = project.title;
                choice.icon = project.icon;
            }
            let file = version.file.clone().ok_or_else(|| {
                format!(
                    "{} no permite descargar ese archivo desde el launcher",
                    choice.title
                )
            })?;
            check_files(&file, choice.provider)?;
            if !compatibility.kind.accepts(&file.name) || file.name.ends_with(".disabled") {
                return Err("El tipo de archivo no corresponde a esta sección".into());
            }
            if !filenames.insert(file.name.to_lowercase()) {
                return Err(
                    format!("Dos selecciones descargan el mismo archivo: {}", file.name).into(),
                );
            }
            let installed = installed_match(&mods, std::slice::from_ref(&file)).await?;
            total = total
                .checked_add(if installed.is_some() { 0 } else { file.size })
                .ok_or("Tamaño de descarga inválido")?;
            if total > 1024 * 1024 * 1024 {
                return Err(
                    "La selección supera 1 GiB de descargas. Instala menos mods a la vez".into(),
                );
            }
            resolved.insert(key, choice.version.clone());
            if version.required.len() > MAX_MODS || version.incompatible.len() > MAX_MODS {
                return Err("El mod declara demasiadas dependencias".into());
            }
            for dep in version.incompatible {
                constraints.push((choice.provider, choice.title.clone(), dep));
            }
            let mut required_keys = vec![];
            for dep in version
                .required
                .into_iter()
                .filter(|_| request.dependencies)
            {
                let known = Known {
                    selected: &selected,
                    settled: &request.settled,
                    local: &local,
                    mods: &mods,
                };
                let required = self
                    .dependency(choice.provider, dep, &compatibility, known)
                    .await?;
                required_keys.push((required.provider, required.project.clone()));
                pending.push((required, true));
            }
            published.push(version.published);
            files.push(PlannedMod {
                choice,
                version_name: version.name,
                dependency: false,
                file,
                required: required_keys,
                installed,
                replaces: vec![],
            });
        }
        // Settled mods that nobody requires are shown with the selected ones.
        let required: HashSet<_> = files
            .iter()
            .flat_map(|item| item.required.iter().cloned())
            .collect();
        for (item, published) in files.iter_mut().zip(&published) {
            let key = (item.choice.provider, item.choice.project.clone());
            let needed = required.contains(&key);
            item.dependency = needed && !selected.contains_key(&key);
            if item.installed.is_none() {
                super::update::announce(item, published, needed, &local);
            }
        }
        for (provider, title, dep) in &constraints {
            if dep
                .project
                .as_ref()
                .is_some_and(|project| resolved.contains_key(&(*provider, project.clone())))
                || dep.version.as_ref().is_some_and(|version| {
                    resolved
                        .iter()
                        .any(|((source, _), id)| source == provider && id == version)
                })
            {
                return Err(format!(
                    "{title} declara una incompatibilidad con otro mod de la selección"
                )
                .into());
            }
        }
        // Declared incompatibilities also apply to what is already active in the instance.
        // Identification is by exact file hash; only done when a release declares one.
        let mut providers: Vec<Provider> = vec![];
        for (provider, _, _) in &constraints {
            if !providers.contains(provider) {
                providers.push(*provider);
            }
        }
        let mut leaving = optimization.clone().unwrap_or_default().files();
        leaving.extend(super::update::replaced_files(&files));
        for provider in providers {
            let installed = self
                .installed_identities(provider, mods.clone(), true, leaving.clone())
                .await
                .map_err(|e| format!("No se pudieron comprobar los mods instalados: {e}"))?;
            for (_, title, dep) in constraints.iter().filter(|(p, _, _)| *p == provider) {
                if dep
                    .project
                    .as_ref()
                    .is_some_and(|project| installed.projects.contains(project))
                    || dep
                        .version
                        .as_ref()
                        .is_some_and(|version| installed.versions.contains(version))
                {
                    return Err(format!("{title} es incompatible con un mod ya instalado").into());
                }
            }
        }
        files.sort_by(|a, b| {
            a.dependency
                .cmp(&b.dependency)
                .then(a.choice.title.cmp(&b.choice.title))
        });
        Ok(InstallPlan {
            files,
            enables: vec![],
            compatibility,
            name: name.to_owned(),
            revision: document.revision().to_vec(),
            mod_snapshot: None,
            optimization: optimization.clone(),
            dependencies: request.dependencies,
            omitted: HashSet::new(),
            from_modpack: modpack::is_installed(&document.instance),
            linked,
        })
    }
    /// Files of the instance that the providers of a selection publish. Without an
    /// answer nothing is announced: the check after the download still finds them.
    async fn local_releases(
        &self,
        selected: &HashMap<ModKey, ChosenMod>,
        mods: &ModStore,
    ) -> Vec<(Provider, InstalledRelease)> {
        let providers: HashSet<_> = selected.keys().map(|(provider, _)| *provider).collect();
        let mut local = vec![];
        for provider in providers {
            match self
                .installed_identities(provider, mods.clone(), false, vec![])
                .await
            {
                Ok(found) => local.extend(found.releases.into_iter().map(|r| (provider, r))),
                Err(error) => log::warn!("Installed mods could not be identified: {error}"),
            }
        }
        local
    }
    async fn dependency(
        &self,
        provider: Provider,
        dep: Dependency,
        compatibility: &Compatibility,
        known: Known<'_>,
    ) -> Result<ChosenMod, String> {
        let Known {
            selected,
            settled,
            local,
            mods,
        } = known;
        let mut project = dep.project;
        if project.is_none() {
            if provider != Provider::Modrinth {
                return Err("Una dependencia necesita instalación manual".into());
            }
            let id = dep.version.as_deref().ok_or(
                "Una dependencia no identifica su proyecto ni versión; necesita instalación manual",
            )?;
            validate_id(id)?;
            project = Some(self.mr_version(id).await?.project);
        }
        let project = project.ok_or("Dependencia sin proyecto")?;
        validate_id(&project)?;
        if let Some(choice) = selected.get(&(provider, project.clone())) {
            if dep
                .version
                .as_ref()
                .is_some_and(|version| version != &choice.version)
            {
                return Err(format!(
                    "Una dependencia requiere otra versión de {}",
                    choice.title
                ));
            }
            return Ok(choice.clone());
        }
        if let Some(choice) = settled.get(&(provider, project.clone())) {
            return Ok(choice.clone());
        }
        let choice = |version: String, title: String| ChosenMod {
            provider,
            project: project.clone(),
            version,
            title,
            icon: None,
        };
        let (id, title) = if let Some(version) = dep.version {
            let title = format!("Dependencia {project}");
            // The installed copy stays when it is not older than the one named.
            let own = local.iter().find(|(source, release)| {
                *source == provider && release.enabled() && release.identity.project == project
            });
            if let Some((_, own)) = own
                && own.identity.version != version
                && validate_id(&own.identity.version).is_ok()
            {
                let own = choice(own.identity.version.clone(), title.clone());
                let named = choice(version.clone(), title.clone());
                if let (Ok(installed), Ok(named)) = (
                    self.version(&own, compatibility).await,
                    self.version(&named, compatibility).await,
                ) && installed.published >= named.published
                {
                    return Ok(own);
                }
            }
            (version, title)
        } else {
            let versions = self
                .versions(provider, &project, compatibility)
                .await?
                .items;
            let files: Vec<_> = versions
                .iter()
                .filter_map(|version| version.file.clone())
                .filter(|file| check_files(file, provider).is_ok())
                .collect();
            let existing = installed_match(mods, &files).await?;
            let version = versions
                .iter()
                .find(|release| {
                    existing.as_ref().is_some_and(|existing| {
                        release
                            .file
                            .as_ref()
                            .is_some_and(|file| file.sha1.eq_ignore_ascii_case(&existing.sha1))
                    })
                })
                .or_else(|| {
                    versions
                        .iter()
                        .find(|release| release.channel == "release" && release.file.is_some())
                })
                .or_else(|| versions.first())
                .ok_or("No hay una versión compatible de una dependencia requerida")?;
            self.remember_release(provider, version.clone());
            (
                version.id.clone(),
                version.file.as_ref().map_or_else(
                    || format!("Dependencia {project}"),
                    |file| file.name.clone(),
                ),
            )
        };
        Ok(choice(id, title))
    }
}

/// What `CatalogApi::dependency` looks at before picking a version.
struct Known<'a> {
    selected: &'a HashMap<ModKey, ChosenMod>,
    settled: &'a HashMap<ModKey, ChosenMod>,
    local: &'a [(Provider, InstalledRelease)],
    mods: &'a ModStore,
}

async fn installed_match(
    mods: &ModStore,
    files: &[DownloadFile],
) -> Result<Option<crate::mods::ExistingFile>, String> {
    let candidates = files
        .iter()
        .map(|file| (file.sha1.clone(), file.size))
        .collect::<Vec<_>>();
    let mods = mods.clone();
    tokio::task::spawn_blocking(move || mods.find_installed(&candidates))
        .await
        .map_err(|_| "No se pudieron comprobar los mods instalados")?
}
impl InstallPlan {
    /// A plan without a catalog, for tests of what is shown.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn fixture(name: &str, compatibility: Compatibility, files: Vec<PlannedMod>) -> Self {
        Self {
            files,
            enables: vec![],
            compatibility,
            name: name.into(),
            revision: vec![],
            mod_snapshot: None,
            optimization: None,
            dependencies: true,
            omitted: HashSet::new(),
            from_modpack: false,
            linked: false,
        }
    }
    /// The instance this plan installs into.
    pub fn target(&self) -> &str {
        &self.name
    }
    pub fn guard_mod_snapshot(&mut self, snapshot: crate::mods::InstalledModIds) {
        self.mod_snapshot = Some(snapshot);
    }
    /// Where a repair starts: nothing to install yet.
    pub(super) fn nothing(name: String, compatibility: Compatibility, revision: Vec<u8>) -> Self {
        Self {
            files: vec![],
            enables: vec![],
            compatibility,
            name,
            revision,
            mod_snapshot: None,
            optimization: None,
            dependencies: true,
            omitted: HashSet::new(),
            from_modpack: false,
            linked: false,
        }
    }
    pub fn with_selection(&self, include_dependencies: bool, omitted: &HashSet<ModKey>) -> Self {
        let mut plan = self.clone();
        plan.files.retain(|item| {
            (!item.dependency || include_dependencies)
                && !omitted.contains(&(item.choice.provider, item.choice.project.clone()))
        });
        plan.dependencies &= include_dependencies;
        plan.omitted.extend(omitted.iter().cloned());
        plan
    }
    pub fn download_count(&self) -> usize {
        self.files
            .iter()
            .filter(|item| item.installed.is_none())
            .count()
    }
    pub fn download_bytes(&self) -> u64 {
        self.files
            .iter()
            .filter(|item| item.installed.is_none())
            .map(|item| item.file.size)
            .sum()
    }
}

/// Compatibility entry point for callers that only need textual progress.
pub async fn install(
    plan: InstallPlan,
    store: InstanceStore,
    game: GameLauncher,
    progress: crate::game::Progress,
) -> Result<usize, String> {
    install_controlled(
        plan,
        store,
        game,
        DownloadControl::default(),
        std::sync::Arc::new(move |value| {
            if value.phase == DownloadPhase::Installing {
                progress("Comprobando y guardando mods…");
            } else if matches!(
                value.phase,
                DownloadPhase::CheckingLocal | DownloadPhase::Reusing
            ) {
                progress(&format!("Reutilizando archivo local | {}", value.file));
            } else {
                progress(&format!(
                    "Descargando {} / {} | {}",
                    value.file_index, value.file_count, value.file
                ));
            }
        }),
    )
    .await
}

/// Downloads the whole batch to staging. Abort drops partial and complete files.
/// Publication checks the instance revision and owns a game reservation.
pub async fn install_controlled(
    plan: InstallPlan,
    store: InstanceStore,
    game: GameLauncher,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<usize, String> {
    let fetched = fetch(&plan, &store, &game, &control, progress).await?;
    publish(plan, fetched, store, game, &control).await
}

/// A plan's files, downloaded and verified, with their final names. Dropping it deletes them.
pub(super) struct Fetched {
    pub files: Vec<DownloadFile>,
    pub paths: Vec<std::path::PathBuf>,
    pub reporter: Reporter,
    staging: tempfile::TempDir,
}

impl Fetched {
    pub(super) fn nothing() -> Result<Self, String> {
        Ok(Self {
            files: vec![],
            paths: vec![],
            reporter: Reporter::new(&[], std::sync::Arc::new(|_| {})),
            staging: tempfile::tempdir().map_err(|e| e.to_string())?,
        })
    }
}

/// Installing with Minecraft open is allowed, as in Prism: packs, shaders and
/// data packs reload in game (F3+T, the shader menu, /reload) and new mods load
/// at the next start (the download review warns about it). Preparation or
/// another file operation on the instance still blocks the publication, and a mod
/// the game has loaded cannot be replaced.
/// Resource packs never wait: preparation does not touch them.
fn requires_reservation(plan: &InstallPlan) -> bool {
    plan.compatibility.kind != ContentKind::ResourcePack
}
pub(super) fn check_game(plan: &InstallPlan, game: &GameLauncher) -> Result<(), String> {
    let state = game.state(&plan.name);
    if !plan.leaving().is_empty() && matches!(state, Some(crate::game::GameState::Running { .. })) {
        return Err("Cierra Minecraft para actualizar o reemplazar mods".into());
    }
    if requires_reservation(plan)
        && matches!(
            state,
            Some(crate::game::GameState::Preparing | crate::game::GameState::Modifying)
        )
    {
        return Err("Espera a que termine la operación actual".into());
    }
    Ok(())
}

pub(super) async fn fetch(
    plan: &InstallPlan,
    store: &InstanceStore,
    game: &GameLauncher,
    control: &DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Fetched, String> {
    control.check()?;
    check_game(plan, game)?;
    let nothing = plan.files.is_empty() && plan.enables.is_empty();
    if nothing || plan.files.len() > MAX_MODS {
        return Err("Plan de instalación inválido".into());
    }
    let read = store.clone();
    let name = plan.name.clone();
    let expected = plan.compatibility.clone();
    tokio::task::spawn_blocking(move || {
        let doc = read.load(&name).map_err(|e| e.to_string())?;
        if Compatibility::for_content(&doc.instance, expected.kind) != expected {
            return Err("La instancia cambió".into());
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "No se pudo comprobar la instancia")??;
    control.check()?;
    let mut downloads = vec![];
    for item in plan.files.iter().filter(|item| item.installed.is_none()) {
        check_files(&item.file, item.choice.provider)?;
        downloads.push(item.file.clone());
    }
    if downloads.iter().map(|file| file.size).sum::<u64>() > 1024 * 1024 * 1024 {
        return Err("La selección supera 1 GiB de descargas. Instala menos mods a la vez".into());
    }
    let (staging, mut paths, reporter) = stage_downloads(
        &downloads,
        control,
        progress,
        tempfile::tempdir().map_err(|e| e.to_string())?,
        Some(super::reuse::LocalFiles::new(
            store.clone(),
            plan.compatibility.kind,
            &downloads,
        )),
    )
    .await?;
    // A new version of a disabled mod is saved disabled too.
    let new = plan.files.iter().filter(|item| item.installed.is_none());
    for (item, path) in new.zip(&mut paths) {
        if item.stays_disabled() {
            super::update::disable(path)?;
        }
    }
    // What is turned on is saved again with its other name, after the downloads: it is
    // checked and undone like any other change.
    if !plan.enables.is_empty() {
        let mods = ModStore::new(store.clone(), plan.name.clone());
        let enables = plan.enables.clone();
        // Apart: a download may have the same name.
        let folder = staging.path().join("on");
        let copied = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let copies = enables.iter().map(|copy| {
                let target = crate::storage::safe_relative(&folder, copy.on())?;
                mods.export(&copy.file, &target)?;
                Ok::<_, String>(target)
            });
            copies.collect::<Result<Vec<_>, _>>()
        });
        let copied = copied.await;
        paths.extend(copied.map_err(|_| "No se pudieron comprobar los mods instalados")??);
    }
    Ok(Fetched {
        files: downloads,
        paths,
        reporter,
        staging,
    })
}

pub(super) async fn publish(
    plan: InstallPlan,
    fetched: Fetched,
    store: InstanceStore,
    game: GameLauncher,
    control: &DownloadControl,
) -> Result<usize, String> {
    let Fetched {
        files: downloads,
        paths,
        mut reporter,
        staging,
    } = fetched;
    let existing: Vec<_> = plan
        .files
        .iter()
        .filter_map(|item| item.installed.clone())
        .collect();
    let leaving = plan.leaving();
    let brought: Vec<String> = plan
        .files
        .iter()
        .filter(|item| item.dependency && item.installed.is_none() && item.replaces.is_empty())
        .map(|item| item.file.name.clone())
        .collect();
    // The short final transaction must complete or roll back. A late Abort must
    // not announce cancellation after a blocking publisher has taken ownership.
    control.begin_commit()?;
    reporter.value.phase = DownloadPhase::Installing;
    reporter.emit(true);
    let cache = super::reuse::LocalFiles::new(store.clone(), plan.compatibility.kind, &downloads);
    let cache_paths = paths.clone();
    let staging = std::sync::Arc::new(staging);
    let publisher_staging = staging.clone();
    let published = tokio::task::spawn_blocking(move || {
        let _staging = publisher_staging;
        let _reservation = requires_reservation(&plan)
            .then(|| game.reserve_file_change(&plan.name, leaving.is_empty()))
            .transpose()?;
        let mods = ModStore::for_content(store, plan.name, plan.compatibility.kind);
        if plan.compatibility.kind == ContentKind::Mod {
            mods.apply_change(crate::mods::Incoming {
                sources: &paths,
                revision: &plan.revision,
                existing: &existing,
                snapshot: plan.mod_snapshot.as_ref(),
                leaving: &leaving,
                needs: plan.dependencies,
                brought: &brought,
                known: false,
            })
        } else {
            mods.add_downloads(&paths, &plan.revision, &existing)
        }
    })
    .await
    .map_err(|_| "No se pudo publicar la descarga")??;
    for (file, path) in downloads.iter().zip(&cache_paths) {
        cache.remember(file, path, control).await?;
    }
    drop(staging);
    Ok(published)
}

pub(super) struct Reporter {
    pub(super) value: DownloadProgress,
    callback: DownloadProgressCallback,
    last: std::time::Instant,
}
impl Reporter {
    pub(super) fn new(files: &[DownloadFile], callback: DownloadProgressCallback) -> Self {
        Self {
            value: DownloadProgress {
                phase: DownloadPhase::Downloading,
                file: String::new(),
                file_index: 0,
                file_count: files.len(),
                downloaded_bytes: 0,
                reused_bytes: 0,
                total_bytes: files.iter().map(|file| file.size).sum(),
            },
            callback,
            last: std::time::Instant::now(),
        }
    }
    pub(super) fn emit(&mut self, force: bool) {
        // Watch channels coalesce updates; also avoid cloning a label per chunk.
        if force || self.last.elapsed() >= std::time::Duration::from_millis(100) {
            (self.callback)(self.value.clone());
            self.last = std::time::Instant::now();
        }
    }
}
async fn stage_downloads(
    files: &[DownloadFile],
    control: &DownloadControl,
    progress: DownloadProgressCallback,
    staging: tempfile::TempDir,
    local: Option<super::reuse::LocalFiles>,
) -> Result<(tempfile::TempDir, Vec<std::path::PathBuf>, Reporter), String> {
    let local = tokio::sync::Mutex::new(local);
    let reporter = Reporter::new(files, progress);
    let (paths, reporter) = super::batch::run(reporter, files.len(), |index, mut reporter| {
        let local = &local;
        let staging = &staging;
        async move {
            let file = &files[index];
            control.check()?;
            reporter.value.file_index = index + 1;
            reporter.value.file = file.name.clone();
            let path = staging.path().join(&file.name);
            if let Some(local) = &mut *local.lock().await {
                reporter.value.phase = DownloadPhase::CheckingLocal;
                reporter.emit(true);
                if local.copy(file, &path, control).await? {
                    reporter.value.phase = DownloadPhase::Reusing;
                    reporter.value.reused_bytes += file.size;
                    reporter.emit(true);
                    return Ok(path);
                }
            }
            reporter.value.phase = DownloadPhase::Downloading;
            reporter.emit(true);
            download(file, &path, control, &mut reporter).await?;
            Ok(path)
        }
    })
    .await?;
    control.check()?;
    Ok((staging, paths, reporter))
}

/// Save an individual catalog file without overwriting an existing file.
pub async fn save_download(
    provider: Provider,
    file: DownloadFile,
    target: std::path::PathBuf,
) -> Result<(), String> {
    save_download_controlled(
        provider,
        file,
        target,
        DownloadControl::default(),
        std::sync::Arc::new(|_| {}),
    )
    .await
}
pub async fn save_download_controlled(
    provider: Provider,
    file: DownloadFile,
    target: std::path::PathBuf,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<(), String> {
    control.check()?;
    check_files(&file, provider)?;
    let parent = target.parent().ok_or("Destino inválido")?;
    let staging = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut reporter = Reporter::new(std::slice::from_ref(&file), progress);
    reporter.value.file_index = 1;
    reporter.value.file = file.name.clone();
    reporter.emit(true);
    download(&file, staging.path(), &control, &mut reporter).await?;
    control.begin_commit()?;
    reporter.value.phase = DownloadPhase::Installing;
    reporter.emit(true);
    tokio::task::spawn_blocking(move || {
        staging
            .persist_noclobber(target)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "No se pudo guardar el archivo")?
}

async fn download(
    file: &DownloadFile,
    target: &Path,
    control: &DownloadControl,
    reporter: &mut Reporter,
) -> Result<(), String> {
    download_with_client(file, target, control, reporter, network::client()).await
}

pub(super) async fn download_with_client(
    file: &DownloadFile,
    target: &Path,
    control: &DownloadControl,
    reporter: &mut Reporter,
    client: &reqwest::Client,
) -> Result<(), String> {
    download_with_hashes(file, target, control, reporter, client, None).await
}

pub(super) async fn download_with_hashes(
    file: &DownloadFile,
    target: &Path,
    control: &DownloadControl,
    reporter: &mut Reporter,
    client: &reqwest::Client,
    sha512: Option<&str>,
) -> Result<(), String> {
    // A dropped or stalled CDN transfer is repeated from the start, so one
    // flaky file does not abort a whole modpack.
    let before = reporter.value.downloaded_bytes;
    let mut attempt = 1_u32;
    loop {
        match download_attempt(file, target, control, reporter, client, sha512).await {
            Ok(()) => return Ok(()),
            Err((true, error)) if attempt < 3 => {
                log::warn!(
                    "Download attempt {attempt} of {} failed: {error}",
                    file.name
                );
                reporter.value.downloaded_bytes = before;
                reporter.emit(true);
                let pause = std::time::Duration::from_secs(u64::from(attempt) * 2);
                control.run(tokio::time::sleep(pause)).await?;
                attempt += 1;
            }
            Err((_, error)) => return Err(error),
        }
    }
}

/// One transfer; the flag marks failures that a new attempt may fix.
async fn download_attempt(
    file: &DownloadFile,
    target: &Path,
    control: &DownloadControl,
    reporter: &mut Reporter,
    client: &reqwest::Client,
    sha512: Option<&str>,
) -> Result<(), (bool, String)> {
    let stop = |error: String| (false, error);
    let _slot = control
        .run(crate::network::transfer_slot())
        .await
        .map_err(stop)?;
    let request = client
        .get(&file.url)
        .timeout(crate::network::TRANSFER)
        .send();
    let response = control
        .run(request)
        .await
        .map_err(stop)?
        .map_err(|_| (true, "No se pudo descargar el mod".to_owned()))?;
    if response.status().is_server_error() {
        return Err((true, "El CDN rechazó la descarga del mod".into()));
    }
    let mut response = response
        .error_for_status()
        .map_err(|_| stop("El CDN rechazó la descarga del mod".into()))?;
    // A few mrpacks publish stale fileSize values despite correct dual digests.
    // Only the dual-hash pack path may use the actual, still bounded byte count.
    if response
        .content_length()
        .is_some_and(|size| size > 512 * 1024 * 1024 || (sha512.is_none() && size != file.size))
    {
        return Err(stop(format!("Tamaño incorrecto de {}", file.name)));
    }
    control.check().map_err(stop)?;
    let mut output = tokio::fs::File::create(target)
        .await
        .map_err(|e| stop(e.to_string()))?;
    let mut hash = super::transfer_hash::TransferHash::new(sha512);
    let mut size = 0u64;
    loop {
        let chunk = control
            .run(crate::network::next_chunk(&mut response))
            .await
            .map_err(stop)?
            .map_err(|error| (true, format!("La descarga se interrumpió: {error}")))?;
        let Some(chunk) = chunk else {
            break;
        };
        size = size
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| stop("Tamaño inválido".into()))?;
        if (sha512.is_none() && size > file.size) || size > 512 * 1024 * 1024 {
            return Err(stop("El archivo supera el tamaño anunciado".into()));
        }
        hash.update(&chunk);
        output
            .write_all(&chunk)
            .await
            .map_err(|e| stop(e.to_string()))?;
        reporter.value.downloaded_bytes += chunk.len() as u64;
        reporter.emit(false);
    }
    control.check().map_err(stop)?;
    if (sha512.is_none() && size != file.size) || !hash.verify(&file.sha1).map_err(stop)? {
        return Err(stop(format!(
            "El tamaño o SHA-1 de {} no coincide",
            file.name
        )));
    }
    output.flush().await.map_err(|e| stop(e.to_string()))?;
    reporter.emit(true);
    Ok(())
}
#[cfg(test)]
pub(super) async fn download_fixture(file: &DownloadFile, target: &Path) -> Result<(), String> {
    let mut reporter = Reporter::new(std::slice::from_ref(file), std::sync::Arc::new(|_| {}));
    download(file, target, &DownloadControl::default(), &mut reporter).await
}

#[cfg(test)]
mod transfer_tests {
    use super::*;
    use sha1::{Digest, Sha1};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        time::Duration,
    };

    fn fixture_file(url: String, name: &str, body: &[u8]) -> DownloadFile {
        DownloadFile {
            url,
            name: name.into(),
            size: body.len() as u64,
            sha1: hex::encode(Sha1::digest(body)),
        }
    }

    #[tokio::test]
    async fn streaming_checks_both_pack_hashes_including_an_incorrect_sha512() {
        use sha2::Sha512;
        let root = tempfile::tempdir().unwrap();
        let body = vec![37; 140_000];
        for (valid_sha1, valid_sha512, delta) in [
            (true, true, 0i64),
            (true, true, -2),
            (true, true, 2),
            (false, true, -2),
            (true, false, 2),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut file = fixture_file(
                format!("http://{}", listener.local_addr().unwrap()),
                "pack-file.jar",
                &body,
            );
            file.size = (file.size as i64 + delta) as u64;
            if !valid_sha1 {
                file.sha1 = "0".repeat(40);
            }
            let sha512 = if valid_sha512 {
                hex::encode(Sha512::digest(&body))
            } else {
                "0".repeat(128)
            };
            let payload = body.clone();
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = vec![];
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                )
                .unwrap();
                socket.write_all(&payload).unwrap();
            });
            let target = root.path().join("staged.jar");
            let mut reporter = Reporter::new(std::slice::from_ref(&file), Arc::new(|_| {}));
            let result = download_with_hashes(
                &file,
                &target,
                &DownloadControl::default(),
                &mut reporter,
                network::client(),
                Some(&sha512),
            )
            .await;
            server.join().unwrap();
            if valid_sha1 && valid_sha512 {
                result.unwrap();
                assert_eq!(std::fs::read(&target).unwrap(), body);
                assert_eq!(reporter.value.downloaded_bytes, body.len() as u64);
            } else {
                assert!(
                    result
                        .unwrap_err()
                        .contains(if valid_sha1 { "SHA-512" } else { "SHA-1" })
                );
            }
        }
    }

    #[tokio::test]
    async fn batch_overlaps_four_http_transfers_and_preserves_file_order_and_hashes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let bodies: Vec<_> = (0..9)
            .map(|index| vec![index as u8; 1024 + index])
            .collect();
        let files: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(index, body)| {
                fixture_file(format!("{base}/{index}"), &format!("{index}.jar"), body)
            })
            .collect();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let (arrived, mut arrivals) = tokio::sync::mpsc::channel(9);
        let server_gate = gate.clone();
        let server_peak = peak.clone();
        let server = tokio::spawn(async move {
            let mut handlers = vec![];
            for _ in 0..9 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let gate = server_gate.clone();
                let active = active.clone();
                let peak = server_peak.clone();
                let arrived = arrived.clone();
                handlers.push(tokio::spawn(async move {
                    let mut request = vec![];
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(socket.read_u8().await.unwrap());
                    }
                    let request = String::from_utf8(request).unwrap();
                    let index: usize = request.split_whitespace().nth(1).unwrap().trim_start_matches('/').parse().unwrap();
                    peak.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    arrived.send(()).await.unwrap();
                    let permit = gate.acquire().await.unwrap();
                    permit.forget();
                    let body = vec![index as u8; 1024 + index];
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await.unwrap();
                    active.fetch_sub(1, Ordering::SeqCst);
                    socket.write_all(&body).await.unwrap();
                }));
            }
            for handler in handlers {
                handler.await.unwrap();
            }
        });
        let descriptors = files.clone();
        let worker = tokio::spawn(async move {
            stage_downloads(
                &descriptors,
                &DownloadControl::default(),
                Arc::new(|_| {}),
                tempfile::tempdir().unwrap(),
                None,
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(3), async {
            for _ in 0..4 {
                arrivals.recv().await.unwrap();
            }
        })
        .await
        .expect("Four requests must arrive before any response completes");
        assert!(
            tokio::time::timeout(Duration::from_millis(50), arrivals.recv())
                .await
                .is_err(),
            "A fifth request must wait for a slot"
        );
        gate.add_permits(9);
        let (_staging, paths, reporter) = tokio::time::timeout(Duration::from_secs(3), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        server.await.unwrap();
        assert_eq!(peak.load(Ordering::SeqCst), 4);
        for ((path, file), body) in paths.iter().zip(&files).zip(&bodies) {
            assert_eq!(path.file_name().unwrap().to_str().unwrap(), file.name);
            assert_eq!(std::fs::read(path).unwrap(), *body);
        }
        assert_eq!(
            reporter.value.downloaded_bytes,
            files.iter().map(|file| file.size).sum::<u64>()
        );
        assert_eq!(reporter.value.fraction(), 1.);
    }

    #[tokio::test]
    async fn corrupt_transfer_drops_stalled_siblings_and_removes_entire_staging() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let files: Vec<_> = (0..4)
            .map(|index| fixture_file(url.clone(), &format!("{index}.jar"), b"valid"))
            .collect();
        let server = tokio::spawn(async move {
            let mut sockets = vec![];
            for _ in 0..4 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![];
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                sockets.push(socket);
            }
            sockets[0]
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nwrong",
                )
                .await
                .unwrap();
            for mut socket in sockets.into_iter().skip(1) {
                let mut byte = [0];
                assert_eq!(
                    socket.read(&mut byte).await.unwrap(),
                    0,
                    "Failed batch must close sibling connections"
                );
            }
        });
        let staging = tempfile::tempdir().unwrap();
        let path = staging.path().to_owned();
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            stage_downloads(
                &files,
                &DownloadControl::default(),
                Arc::new(|_| {}),
                staging,
                None,
            ),
        )
        .await
        .unwrap();
        assert!(result.err().unwrap().contains("SHA-1"));
        tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn corrupt_cached_mod_falls_back_to_cdn_and_repairs_the_cache() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        let body = b"correct fixture file";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let file = fixture_file(
            format!("http://{}", listener.local_addr().unwrap()),
            "fixture.jar",
            body,
        );
        let cache = root
            .path()
            .join(format!("cache/content/{}/{}", &file.sha1[..2], file.sha1));
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, vec![0; body.len()]).unwrap();
        store
            .create(&crate::Instance::new("other".into(), "1.21.1".into()))
            .unwrap();
        let other = crate::mods::ModStore::new(store.clone(), "other".into())
            .folder(false)
            .unwrap();
        std::fs::write(other.join("fixture.jar"), vec![0; body.len()]).unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = [0; 1024];
            assert!(socket.read(&mut request).unwrap() > 0);
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            socket.write_all(body).unwrap();
        });
        let files = [file.clone()];
        let (_staging, paths, reporter) = stage_downloads(
            &files,
            &DownloadControl::default(),
            Arc::new(|_| {}),
            tempfile::tempdir().unwrap(),
            Some(super::super::reuse::LocalFiles::new(
                store.clone(),
                crate::content::ContentKind::Mod,
                &files,
            )),
        )
        .await
        .unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read(&paths[0]).unwrap(), body);
        assert!(!cache.exists(), "a damaged copy is not kept");
        let local = super::super::reuse::LocalFiles::new(
            store.clone(),
            crate::content::ContentKind::Mod,
            &files,
        );
        local
            .remember(&file, &paths[0], &DownloadControl::default())
            .await
            .unwrap();
        assert_eq!(std::fs::read(cache).unwrap(), body);
        assert_eq!(reporter.value.downloaded_bytes, file.size);
        assert_eq!(reporter.value.reused_bytes, 0);
        // The repaired shared cache is reusable even with a different filename.
        let renamed = DownloadFile {
            name: "renamed.jar".into(),
            url: "http://127.0.0.1:1/no-network".into(),
            ..file
        };
        let files = [renamed];
        let (_staging, paths, reporter) = stage_downloads(
            &files,
            &DownloadControl::default(),
            Arc::new(|_| {}),
            tempfile::tempdir().unwrap(),
            Some(super::super::reuse::LocalFiles::new(
                store,
                crate::content::ContentKind::Mod,
                &files,
            )),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&paths[0]).unwrap(), body);
        assert_eq!(reporter.value.downloaded_bytes, 0);
        assert_eq!(reporter.value.reused_bytes, files[0].size);
        assert_eq!(reporter.value.fraction(), 1.);
    }

    #[tokio::test]
    async fn abort_during_local_lookup_cleans_staging_and_preserves_source() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        store
            .create(&crate::Instance::new("source".into(), "1.21.1".into()))
            .unwrap();
        let folder = crate::mods::ModStore::new(store.clone(), "source".into())
            .folder(false)
            .unwrap();
        let source = folder.join("source.jar");
        std::fs::write(&source, b"source fixture").unwrap();
        let files = [fixture_file(
            "http://127.0.0.1:1/no-network".into(),
            "source.jar",
            b"source fixture",
        )];
        let staging = tempfile::tempdir().unwrap();
        let staging_path = staging.path().to_owned();
        let control = DownloadControl::default();
        let abort = control.clone();
        let result = stage_downloads(
            &files,
            &control,
            Arc::new(move |value| {
                if value.phase == DownloadPhase::CheckingLocal {
                    assert!(abort.abort());
                }
            }),
            staging,
            Some(super::super::reuse::LocalFiles::new(
                store,
                crate::content::ContentKind::Mod,
                &files,
            )),
        )
        .await;
        assert_eq!(result.err().unwrap(), DOWNLOAD_ABORTED);
        assert!(!staging_path.exists());
        assert_eq!(std::fs::read(source).unwrap(), b"source fixture");
    }

    #[tokio::test]
    async fn abort_removes_complete_and_partial_batch_files_even_when_cdn_stalls() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let first = b"already downloaded";
        let second = vec![42; 4096];
        let files = vec![
            fixture_file(format!("{url}/first"), "first.jar", first),
            fixture_file(format!("{url}/second"), "second.jar", &second),
        ];
        let (ready, waiting) = tokio::sync::oneshot::channel();
        let server = std::thread::spawn(move || {
            let mut sockets = vec![];
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 1024];
                let count = socket.read(&mut request).unwrap();
                assert!(count > 0);
                let is_first =
                    String::from_utf8_lossy(&request[..count]).starts_with("GET /first ");
                sockets.push((!is_first, socket));
            }
            sockets.sort_by_key(|(second, _)| *second);
            for (second_file, mut socket) in sockets {
                let is_first = !second_file;
                let body = if is_first {
                    first.as_slice()
                } else {
                    &second[..1024]
                };
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    if is_first { first.len() } else { second.len() }
                )
                .unwrap();
                socket.write_all(body).unwrap();
                if !is_first {
                    ready.send(()).unwrap();
                    // Wait for the client to close a stalled response, without a timer in production.
                    let _ = socket.read(&mut [0; 1024]);
                    break;
                }
            }
        });
        let staging = tempfile::tempdir().unwrap();
        let path = staging.path().to_owned();
        let installed = tempfile::tempdir().unwrap();
        let existing = installed.path().join("existing.jar");
        std::fs::write(&existing, b"keep existing mod").unwrap();
        let store = crate::InstanceStore::new(crate::LauncherPaths::new(installed.path()));
        let sentinel = installed.path().join("cache/content/aa/preexisting");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, b"keep existing cache").unwrap();
        let first_hash = files[0].sha1.clone();
        let local =
            super::super::reuse::LocalFiles::new(store, crate::content::ContentKind::Mod, &files);
        let control = DownloadControl::default();
        let worker_control = control.clone();
        let values = Arc::new(Mutex::new(Vec::new()));
        let updates = values.clone();
        let worker = tokio::spawn(async move {
            stage_downloads(
                &files,
                &worker_control,
                Arc::new(move |value| updates.lock().unwrap().push(value)),
                staging,
                Some(local),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if std::fs::metadata(path.join("second.jar")).is_ok_and(|m| m.len() == 1024)
                    && std::fs::metadata(path.join("first.jar"))
                        .is_ok_and(|m| m.len() == first.len() as u64)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(path.join("first.jar")).unwrap(), first);
        assert!(control.abort());
        let result = tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.err().unwrap(), DOWNLOAD_ABORTED);
        assert!(
            !path.exists(),
            "both complete and partial staging files must be removed"
        );
        assert_eq!(std::fs::read(existing).unwrap(), b"keep existing mod");
        assert_eq!(std::fs::read(sentinel).unwrap(), b"keep existing cache");
        assert!(
            !installed
                .path()
                .join(format!("cache/content/{}/{first_hash}", &first_hash[..2]))
                .exists(),
            "Abort must not cache a completed file from an unpublished batch"
        );
        let values = values.lock().unwrap();
        assert_eq!(values[0].downloaded_bytes, 0);
        assert!(values.iter().any(|value| value.file_index == 2));
        assert!(values.last().unwrap().downloaded_bytes >= first.len() as u64);
        assert!(
            values
                .windows(2)
                .all(|pair| pair[0].downloaded_bytes <= pair[1].downloaded_bytes)
        );
        assert!(
            values
                .iter()
                .all(|value| value.total_bytes == first.len() as u64 + 4096)
        );
        server.join().unwrap();
    }

    #[tokio::test]
    async fn progress_counts_bytes_across_files_and_reaches_one_only_for_complete_batch() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let bodies = [vec![1; 1024], vec![2; 3072]];
        let files: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(i, body)| fixture_file(format!("{url}/{i}"), &format!("{i}.jar"), body))
            .collect();
        let server = std::thread::spawn(move || {
            for _ in 0..bodies.len() {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 1024];
                let count = socket.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..count]);
                let index: usize = request
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .trim_start_matches('/')
                    .parse()
                    .unwrap();
                let body = &bodies[index];
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(body).unwrap();
            }
        });
        let values = Arc::new(Mutex::new(Vec::new()));
        let updates = values.clone();
        let (staging, paths, _) = stage_downloads(
            &files,
            &DownloadControl::default(),
            Arc::new(move |value| updates.lock().unwrap().push(value)),
            tempfile::tempdir().unwrap(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().all(|path| path.is_file()));
        let values = values.lock().unwrap();
        assert!(values.iter().any(|value| value.downloaded_bytes == 0));
        assert!(
            values
                .iter()
                .any(|value| value.fraction() > 0. && value.fraction() < 1.)
        );
        assert!(
            values
                .windows(2)
                .all(|pair| pair[0].downloaded_bytes <= pair[1].downloaded_bytes)
        );
        let final_value = values.last().unwrap();
        assert_eq!(final_value.downloaded_bytes, 4096);
        assert_eq!(final_value.total_bytes, 4096);
        assert_eq!(final_value.fraction(), 1.);
        assert_eq!(final_value.file_count, 2);
        drop(staging);
        server.join().unwrap();
    }

    #[tokio::test]
    async fn abort_interrupts_waiting_for_response_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (ready, waiting) = tokio::sync::oneshot::channel();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = [0; 1024];
            assert!(socket.read(&mut request).unwrap() > 0);
            ready.send(()).unwrap();
            let _ = socket.read(&mut request);
        });
        let staging = tempfile::tempdir().unwrap();
        let path = staging.path().to_owned();
        let control = DownloadControl::default();
        let worker_control = control.clone();
        let worker = tokio::spawn(async move {
            stage_downloads(
                &[fixture_file(url, "waiting.jar", b"data")],
                &worker_control,
                Arc::new(|_| {}),
                staging,
                None,
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(control.abort());
        let result = tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.err().unwrap(), DOWNLOAD_ABORTED);
        assert!(!path.exists());
        server.join().unwrap();
    }
}
