//! Updating a modpack from the catalog. The install left an inventory with the hash of every
//! file it wrote. A file that still matches belongs to the pack and can be replaced or
//! removed; one that changed, or was never there, is the player's and stays.
use super::*;
use crate::mod_catalog::{
    BrowseCompatibility, CatalogApi, ChosenMod, DownloadFile, DownloadProgressCallback, Provider,
    Release, modpack,
};
use serde::{Deserialize, Serialize};

pub(crate) const INVENTORY: &str = ".noxmera-pack-files.json";
const INVENTORY_LIMIT: u64 = 8 * 1024 * 1024;
const FABRIC_OVERRIDES: &str = "config/fabric_loader_dependencies.json";

#[derive(Deserialize, Serialize)]
struct Inventory {
    schema: u32,
    project: String,
    release: String,
    files: BTreeMap<String, String>,
}

/// Packs installed before the inventory existed cannot be updated this way.
pub fn eligible(instance: &Instance) -> bool {
    modpack::is_installed(instance) && instance.extra["noxmeraModpack"]["fileInventory"] == 1
}

pub(in crate::mod_catalog::modpack) fn record(
    root: &Path,
    choice: &ChosenMod,
    control: &DownloadControl,
) -> Result<(), String> {
    let mut files = scan(root, control)?;
    files.retain(|path, _| is_jar(path) || shareable(path));
    write_inventory(
        root,
        &Inventory {
            schema: 1,
            project: choice.project.clone(),
            release: choice.version.clone(),
            files,
        },
    )
}

fn write_inventory(root: &Path, inventory: &Inventory) -> Result<(), String> {
    use std::io::Write;
    let bytes = serde_json::to_vec(inventory).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > INVENTORY_LIMIT {
        return Err("El inventario del modpack supera 8 MiB".into());
    }
    let destination = safe_relative(root, INVENTORY)?;
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(err)?;
    file.write_all(&bytes).map_err(err)?;
    file.as_file().sync_all().map_err(err)?;
    file.persist(destination)
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn inventory_path(root: &Path) -> Result<PathBuf, String> {
    let path = safe_relative(root, INVENTORY)?;
    let metadata =
        fs::symlink_metadata(&path).map_err(|_| "Falta el inventario original del modpack")?;
    if !metadata.is_file() || metadata.len() > INVENTORY_LIMIT {
        return Err("El inventario del modpack no es válido".into());
    }
    Ok(path)
}

fn read_inventory(root: &Path, instance: &Instance) -> Result<Inventory, String> {
    let path = inventory_path(root)?;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take(INVENTORY_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    let inventory: Inventory =
        serde_json::from_slice(&bytes).map_err(|_| "El inventario del modpack no se pudo leer")?;
    if bytes.len() as u64 > INVENTORY_LIMIT
        || inventory.schema != 1
        || instance.modpack_id.as_deref() != Some(inventory.project.as_str())
        || instance.modpack_version.as_deref() != Some(inventory.release.as_str())
        || inventory.files.len() > MAX_FILES
        || inventory.files.iter().any(|(path, fingerprint)| {
            (!is_jar(path) && !shareable(path))
                || fingerprint.len() != 64
                || !fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err("El inventario no corresponde a la versión instalada".into());
    }
    Ok(inventory)
}

/// The inventory is replaced along with the rest, so a change to it also cancels the plan.
pub(super) fn fingerprint_inventory(
    root: &Path,
    snapshot: &mut BTreeMap<String, String>,
    control: &DownloadControl,
) -> Result<(), String> {
    snapshot.insert(INVENTORY.to_owned(), hash(&inventory_path(root)?, control)?);
    Ok(())
}

/// A newer version. With another Minecraft or loader it is only shown (`compatible` is
/// false): that takes a new instance.
#[derive(Clone)]
pub struct Available {
    target: String,
    current_id: String,
    pub current: String,
    pub latest: String,
    pub official_url: String,
    pub compatible: bool,
    choice: ChosenMod,
    file: DownloadFile,
    optional: bool,
}

pub async fn check(store: &InstanceStore, target: String) -> Result<Option<Available>, String> {
    let lookup = store.clone();
    let target_name = target.clone();
    let instance = tokio::task::spawn_blocking(move || {
        let instance = lookup
            .load(&target_name)
            .map_err(|error| error.to_string())?
            .instance;
        if !eligible(&instance) {
            return Err("Este modpack se instaló sin inventario de actualización".to_owned());
        }
        let root = lookup
            .directory(&target_name)
            .map_err(|error| error.to_string())?;
        read_inventory(&root, &instance)?;
        Ok(instance)
    })
    .await
    .map_err(|_| "No se pudo leer el modpack instalado")??;
    let provider = match instance.modpack_provider.as_deref() {
        Some("modrinth") => Provider::Modrinth,
        Some("curseforge") => Provider::CurseForge,
        _ => return Ok(None),
    };
    let project = instance
        .modpack_id
        .as_deref()
        .ok_or("Falta el proyecto original")?;
    let id = instance
        .modpack_version
        .as_deref()
        .ok_or("Falta la versión original")?;
    crate::mod_catalog::validate_id(project)?;
    crate::mod_catalog::validate_id(id)?;
    let api = CatalogApi::new(store.paths());
    let filter = BrowseCompatibility {
        minecraft: Some(instance.version.clone()),
        loader: instance.loader.clone(),
    };
    let (current, releases) = match provider {
        Provider::Modrinth => tokio::try_join!(
            api.mr_version(id),
            api.mr_browse_versions(project, Some(&filter))
        )?,
        Provider::CurseForge => tokio::try_join!(
            api.cf_version(project, id),
            api.cf_browse_versions(project, Some(&filter))
        )?,
    };
    if current.project != project || current.id != id || current.published.is_empty() {
        return Err("No se pudo comprobar la versión instalada del modpack".into());
    }
    let compatible = newest_release(
        provider,
        &current,
        releases.into_iter().filter(|release| {
            release.game_versions.contains(&instance.version)
                && instance
                    .loader
                    .as_ref()
                    .is_none_or(|loader| release.loaders.contains(loader))
        }),
    );
    let (latest, compatible) = if let Some(latest) = compatible {
        (latest, true)
    } else {
        let all = match provider {
            Provider::Modrinth => api.mr_browse_versions(project, None).await?,
            Provider::CurseForge => api.cf_browse_versions(project, None).await?,
        };
        let Some(latest) = newest_release(provider, &current, all.into_iter()) else {
            return Ok(None);
        };
        (latest, false)
    };
    let file = latest
        .file
        .ok_or("La actualización no tiene un archivo descargable")?;
    crate::mod_catalog::check_files(&file, provider)?;
    let metadata = api.project_info(provider, project).await?;
    let official_url = match provider {
        Provider::Modrinth => format!(
            "https://modrinth.com/modpack/{project}/version/{}",
            latest.id
        ),
        Provider::CurseForge => {
            format!("{}/files/{}", metadata.url.trim_end_matches('/'), latest.id)
        }
    };
    if !crate::mod_catalog::safe_project_link(&official_url) {
        return Err("El catálogo devolvió un enlace de modpack inválido".into());
    }
    Ok(Some(Available {
        target,
        current_id: current.id,
        current: current.name,
        latest: latest.name,
        official_url,
        compatible,
        choice: ChosenMod {
            provider,
            project: project.into(),
            version: latest.id,
            title: metadata.title,
            icon: metadata.icon,
        },
        file,
        optional: instance.extra["noxmeraModpack"]["includeOptional"]
            .as_bool()
            .unwrap_or(false),
    }))
}

/// Only full releases that came out after the installed one, by date: packs number their
/// versions however they like.
fn newest_release(
    provider: Provider,
    current: &Release,
    releases: impl Iterator<Item = Release>,
) -> Option<Release> {
    let extension = if provider == Provider::Modrinth {
        ".mrpack"
    } else {
        ".zip"
    };
    releases
        .filter(|release| {
            release.project == current.project
                && release.id != current.id
                && release.published > current.published
                && release.channel == "release"
                && release.file.as_ref().is_some_and(|file| {
                    file.name.to_ascii_lowercase().ends_with(extension)
                        && crate::mod_catalog::check_files(file, provider).is_ok()
                })
        })
        .max_by(|a, b| a.published.cmp(&b.published))
}

pub enum Preparation {
    Ready(Box<Plan>),
    Manual(Box<ManualUpdate>),
}

/// Waiting for the files CurseForge does not let other launchers download.
pub struct ManualUpdate {
    request: Available,
    workspace: Workspace,
    pack: modpack::PreparedCurseForgePack,
}

impl ManualUpdate {
    pub fn missing_files(&self) -> &[modpack::ManualFile] {
        self.pack.missing_files()
    }

    pub async fn add_files(
        &mut self,
        paths: Vec<PathBuf>,
        control: DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<(), String> {
        self.pack
            .add_files(paths, control, progress)
            .await
            .map(|_| ())
    }

    pub async fn finish(
        self,
        store: InstanceStore,
        control: DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<Preparation, String> {
        let incoming = self.pack.install(control, progress).await?;
        self.request.review(store, self.workspace, incoming).await
    }
}

impl Available {
    pub async fn prepare(
        self,
        store: InstanceStore,
        control: DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<Preparation, String> {
        if !self.compatible {
            return Err("La actualización cambia Minecraft o el tipo de loader. Instálala en otra instancia".into());
        }
        let target = self.target.clone();
        let source_store = store.clone();
        let workspace = tokio::task::spawn_blocking(move || Workspace::new(&source_store, target))
            .await
            .map_err(|_| "No se pudo preparar el modpack")??;
        if self.choice.provider == Provider::CurseForge {
            let pack = modpack::prepare_curseforge(
                CatalogApi::new(store.paths()),
                workspace.store.clone(),
                self.choice.clone(),
                self.file.clone(),
                self.optional,
                control.clone(),
                progress.clone(),
            )
            .await?;
            let manual = ManualUpdate {
                request: self,
                workspace,
                pack,
            };
            return if manual.missing_files().is_empty() {
                manual.finish(store, control, progress).await
            } else {
                Ok(Preparation::Manual(Box::new(manual)))
            };
        }
        let incoming = modpack::install(
            workspace.store.clone(),
            self.choice.clone(),
            self.file.clone(),
            self.optional,
            control,
            progress,
        )
        .await?;
        self.review(store, workspace, incoming).await
    }

    async fn review(
        self,
        store: InstanceStore,
        workspace: Workspace,
        incoming: Instance,
    ) -> Result<Preparation, String> {
        let java = crate::game::runtime_requirement(store.paths(), &incoming.version)
            .await?
            .major;
        tokio::task::spawn_blocking(move || {
            build_plan(
                workspace,
                &store,
                &self.current_id,
                &incoming,
                java,
                &DownloadControl::default(),
            )
            .map(|plan| Preparation::Ready(Box::new(plan)))
        })
        .await
        .map_err(|_| "No se pudo revisar la actualización")?
    }
}

/// Compares three states: what the pack installed (`old`), what is on disk (`existing`) and
/// the new version, already installed in a workspace (`imported`). Nothing is changed here.
fn build_plan(
    workspace: Workspace,
    store: &InstanceStore,
    current_id: &str,
    incoming: &Instance,
    java: u32,
    control: &DownloadControl,
) -> Result<Plan, String> {
    let _lock = store.lock_mutations().map_err(|error| error.to_string())?;
    let base = store
        .load(&workspace.target)
        .map_err(|error| error.to_string())?;
    if !eligible(&base.instance)
        || !eligible(incoming)
        || base.instance.modpack_version.as_deref() != Some(current_id)
        || base.instance.modpack_id != incoming.modpack_id
        || base.instance.modpack_provider != incoming.modpack_provider
    {
        return Err("El modpack instalado cambió. Busca la actualización de nuevo".into());
    }
    if base.instance.version != incoming.version || base.instance.loader != incoming.loader {
        return Err(
            "La actualización cambia Minecraft o el tipo de loader. Instálala en otra instancia"
                .into(),
        );
    }
    let root = store
        .directory(&workspace.target)
        .map_err(|error| error.to_string())?;
    let source = workspace
        .store
        .directory(&incoming.name)
        .map_err(|error| error.to_string())?;
    let old = read_inventory(&root, &base.instance)?;
    let mut next = read_inventory(&source, incoming)?;
    let mut existing = scan(&root, control)?;
    fingerprint_inventory(&root, &mut existing, control)?;
    let mut imported = scan(&source, control)?;
    for (path, expected) in &next.files {
        if imported.get(path) != Some(expected) {
            return Err(format!("El archivo descargado cambió: {path}"));
        }
    }
    let mut changes = BTreeMap::new();
    let mut details = Vec::new();
    let mut errors = Vec::new();
    let aliases: BTreeSet<_> = existing.keys().map(|path| path.to_lowercase()).collect();
    for (path, previous) in &old.files {
        if !next.files.contains_key(path)
            && let Some(local) = existing.get(path)
        {
            if local == previous {
                changes.insert(path.clone(), None);
                details.push(format!("Retirar archivo del pack: {path}"));
            } else {
                details.push(format!("Conservar archivo local: {path}"));
            }
        }
    }
    // What is left in `next` becomes the new inventory: only files the pack still owns.
    next.files.retain(|path, fingerprint| {
        let owned = existing
            .get(path)
            .is_some_and(|local| old.files.get(path) == Some(local));
        if !owned && existing.contains_key(path) {
            details.push(format!("Conservar archivo local: {path}"));
            if is_jar(path) && existing.get(path) != Some(fingerprint) {
                errors.push(format!("Un mod local ocupa la ruta {path}"));
            }
            return false;
        }
        if aliases.contains(&path.to_lowercase()) && !existing.contains_key(path) {
            errors.push(format!("Una ruta local usa otras mayúsculas: {path}"));
            return false;
        }
        if is_jar(path)
            && !path.ends_with(".disabled")
            && existing.contains_key(&format!("{path}.disabled"))
        {
            details.push(format!("Conservar mod desactivado: {path}"));
            return false;
        }
        if existing.get(path) != Some(fingerprint) {
            changes.insert(path.clone(), Some(path.clone()));
            details.push(if owned {
                format!("Reemplazar archivo del pack: {path}")
            } else {
                format!("Añadir archivo del pack: {path}")
            });
        }
        true
    });
    let mut updated = base.instance.clone();
    updated.loader_version = incoming.loader_version.clone();
    updated.modpack_version = incoming.modpack_version.clone();
    updated.extra.insert(
        "noxmeraModpack".into(),
        incoming.extra["noxmeraModpack"].clone(),
    );
    if updated.loader_version != base.instance.loader_version {
        details.push(format!(
            "Versión del loader: {} → {}",
            base.instance.loader_version.as_deref().unwrap_or("—"),
            updated.loader_version.as_deref().unwrap_or("—")
        ));
    }
    if errors.is_empty()
        && let Err(error) =
            validate_final(&root, &source, &existing, &changes, &updated, java, control)
    {
        errors.push(error);
    }
    write_inventory(&source, &next)?;
    fingerprint_inventory(&source, &mut imported, control)?;
    changes.insert(INVENTORY.into(), Some(INVENTORY.into()));
    Ok(Plan {
        target: workspace.target.clone(),
        workspace,
        source,
        existing,
        imported,
        revision: base.revision().to_vec(),
        instance: updated,
        changes,
        details,
        errors,
        review: None,
    })
}

/// Solves the dependencies of the instance as it would be after the changes.
fn validate_final(
    root: &Path,
    source: &Path,
    existing: &BTreeMap<String, String>,
    changes: &BTreeMap<String, Option<String>>,
    updated: &Instance,
    java: u32,
    control: &DownloadControl,
) -> Result<(), String> {
    let overrides = match changes.get(FABRIC_OVERRIDES) {
        Some(Some(_)) => Some(source.join(FABRIC_OVERRIDES)),
        Some(None) => None,
        None if existing.contains_key(FABRIC_OVERRIDES) => Some(root.join(FABRIC_OVERRIDES)),
        None => None,
    }
    .map(|path| metadata::overrides(&path))
    .transpose()?;
    let loader = updated.loader.as_deref().unwrap_or("");
    let mut budget = metadata::Budget::default();
    let mut disabled = BTreeSet::new();
    let mut mods = Vec::new();
    for path in existing
        .keys()
        .chain(changes.keys())
        .collect::<BTreeSet<_>>()
    {
        if !is_jar(path) {
            continue;
        }
        let (file, added) = match changes.get(path) {
            Some(Some(value)) => (safe_relative(source, value)?, true),
            Some(None) => continue,
            None => (safe_relative(root, path)?, false),
        };
        if path.ends_with(".disabled") {
            if let Ok(items) = metadata::read_bounded(&file, loader, &mut budget, control) {
                disabled.extend(
                    items
                        .into_iter()
                        .filter(|item| item.root)
                        .map(|item| item.id),
                );
            }
            continue;
        }
        let mut items = metadata::read_bounded(&file, loader, &mut budget, control)
            .map_err(|error| format!("{path}: {error}"))?;
        if let Some(overrides) = &overrides {
            metadata::apply_overrides(&mut items, overrides)?;
        }
        mods.push(solver::Candidate {
            path: path.clone(),
            pack: added,
            mods: items,
        });
    }
    for candidate in &mods {
        if candidate.pack
            && candidate
                .mods
                .iter()
                .any(|item| item.root && disabled.contains(&item.id))
        {
            return Err(format!(
                "La actualización incluye un mod desactivado localmente: {}",
                candidate.label()
            ));
        }
    }
    solver::validate_fixed(&mods, updated, java, overrides.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn instance(name: &str, release: &str) -> Instance {
        let mut instance = Instance::new(name.into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        instance.loader_version = Some("0.16.10".into());
        instance.modpack_provider = Some("modrinth".into());
        instance.modpack_id = Some("project".into());
        instance.modpack_version = Some(release.into());
        instance.extra.insert(
            "noxmeraModpack".into(),
            serde_json::json!({
                "schema": 1, "fileInventory": 1, "project": "project", "release": release
            }),
        );
        instance
    }

    fn jar(root: &Path, name: &str, id: &str, version: &str, depends: serde_json::Value) {
        fs::create_dir_all(root.join("mods")).unwrap();
        let file = fs::File::create(root.join("mods").join(name)).unwrap();
        let mut archive = zip::ZipWriter::new(file);
        archive
            .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        serde_json::to_writer(
            &mut archive,
            &serde_json::json!({
                "schemaVersion": 1, "id": id, "version": version, "depends": depends
            }),
        )
        .unwrap();
        archive.flush().unwrap();
        archive.finish().unwrap();
    }

    fn put(root: &Path, path: &str, contents: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn tracked(root: &Path, release: &str) {
        record(
            root,
            &ChosenMod {
                provider: Provider::Modrinth,
                project: "project".into(),
                version: release.into(),
                title: "Pack".into(),
                icon: None,
            },
            &DownloadControl::default(),
        )
        .unwrap();
    }

    fn fixture() -> (
        tempfile::TempDir,
        InstanceStore,
        PathBuf,
        Workspace,
        Instance,
        PathBuf,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(temp.path()));
        store.create(&instance("Player", "first")).unwrap();
        let root = store.directory("Player").unwrap();
        let workspace = Workspace::new(&store, "Player".into()).unwrap();
        let incoming = instance("Pack", "new");
        workspace.store.create(&incoming).unwrap();
        let source = workspace.store.directory("Pack").unwrap();
        (temp, store, root, workspace, incoming, source)
    }

    #[test]
    fn latest_pack_replaces_its_files_and_keeps_the_players_files() {
        let (_temp, store, root, workspace, incoming, source) = fixture();
        jar(
            &root,
            "library-1.jar",
            "library",
            "1.0.0",
            serde_json::json!({}),
        );
        jar(
            &root,
            "removed.jar",
            "removed",
            "1.0.0",
            serde_json::json!({}),
        );
        put(&root, "config/pack.toml", "original");
        put(&root, "config/personal.toml", "original");
        tracked(&root, "first");
        put(&root, "config/personal.toml", "my preferences");
        put(&root, "saves/world/level.dat", "world");
        jar(
            &root,
            "custom.jar",
            "custom",
            "1.0.0",
            serde_json::json!({}),
        );
        // Byte-for-byte matches a new pack file, but still belongs to the player.
        jar(
            &source,
            "custom.jar",
            "custom",
            "1.0.0",
            serde_json::json!({}),
        );
        fs::copy(root.join("mods/custom.jar"), source.join("mods/custom.jar")).unwrap();
        let custom = fs::read(root.join("mods/custom.jar")).unwrap();
        jar(
            &source,
            "library-2.jar",
            "library",
            "2.0.0",
            serde_json::json!({}),
        );
        put(&source, "config/pack.toml", "updated");
        put(&source, "config/personal.toml", "new defaults");
        tracked(&source, "new");

        let plan = build_plan(
            workspace,
            &store,
            "first",
            &incoming,
            21,
            &DownloadControl::default(),
        )
        .unwrap();
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        assert!(!root.join("mods/library-2.jar").exists());
        let result = plan.apply(&store, &DownloadControl::default()).unwrap();
        assert_eq!(result.modpack_version.as_deref(), Some("new"));
        assert!(root.join("mods/library-2.jar").exists());
        assert!(!root.join("mods/library-1.jar").exists());
        assert!(!root.join("mods/removed.jar").exists());
        assert_eq!(fs::read(root.join("mods/custom.jar")).unwrap(), custom);
        assert_eq!(
            fs::read_to_string(root.join("config/pack.toml")).unwrap(),
            "updated"
        );
        assert_eq!(
            fs::read_to_string(root.join("config/personal.toml")).unwrap(),
            "my preferences"
        );
        assert_eq!(
            fs::read_to_string(root.join("saves/world/level.dat")).unwrap(),
            "world"
        );
        let inventory = read_inventory(&root, &result).unwrap();
        assert!(!inventory.files.contains_key("mods/custom.jar"));
        assert!(!inventory.files.contains_key("config/personal.toml"));
        assert!(inventory.files.contains_key("mods/library-2.jar"));
    }

    #[test]
    fn personal_dependency_conflict_blocks_the_update_before_writes() {
        let (_temp, store, root, workspace, incoming, source) = fixture();
        jar(
            &root,
            "library-1.jar",
            "library",
            "1.0.0",
            serde_json::json!({}),
        );
        tracked(&root, "first");
        jar(
            &root,
            "custom.jar",
            "custom",
            "1.0.0",
            serde_json::json!({"library":"<2"}),
        );
        jar(
            &source,
            "library-2.jar",
            "library",
            "2.0.0",
            serde_json::json!({}),
        );
        tracked(&source, "new");
        let plan = build_plan(
            workspace,
            &store,
            "first",
            &incoming,
            21,
            &DownloadControl::default(),
        )
        .unwrap();
        assert!(!plan.errors.is_empty());
        assert!(plan.apply(&store, &DownloadControl::default()).is_err());
        assert!(root.join("mods/custom.jar").exists());
        assert!(root.join("mods/library-1.jar").exists());
        assert!(!root.join("mods/library-2.jar").exists());
    }

    #[test]
    fn legacy_installs_stay_ineligible_and_stale_inventory_cannot_commit() {
        let mut legacy = instance("Legacy", "first");
        legacy
            .extra
            .get_mut("noxmeraModpack")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("fileInventory");
        assert!(modpack::is_installed(&legacy));
        assert!(!eligible(&legacy));
        let (_temp, store, root, workspace, incoming, source) = fixture();
        tracked(&root, "first");
        jar(
            &source,
            "new.jar",
            "new_mod",
            "1.0.0",
            serde_json::json!({}),
        );
        tracked(&source, "new");
        let plan = build_plan(
            workspace,
            &store,
            "first",
            &incoming,
            21,
            &DownloadControl::default(),
        )
        .unwrap();
        assert!(plan.errors.is_empty());
        put(&root, INVENTORY, "{}");
        assert!(plan.apply(&store, &DownloadControl::default()).is_err());
        assert!(!root.join("mods/new.jar").exists());
        assert_eq!(
            store
                .load("Player")
                .unwrap()
                .instance
                .modpack_version
                .as_deref(),
            Some("first")
        );
    }

    #[test]
    fn validation_keeps_a_top_level_mod_when_a_bundle_also_contains_it() {
        let module = |id: &str, root| metadata::Mod {
            id: id.into(),
            version: "1.0.0".into(),
            root,
            provides: vec![],
            dependencies: vec![],
        };
        let files = [
            solver::Candidate {
                path: "mods/bundle.jar".into(),
                pack: true,
                mods: vec![module("bundle", true), module("component", false)],
            },
            solver::Candidate {
                path: "mods/component.jar".into(),
                pack: false,
                mods: vec![module("component", true)],
            },
        ];
        let instance = instance("Fixture", "new");
        let combination = solver::solve(&files, &instance, &instance, 21).unwrap();
        assert_eq!(combination.selected.len(), 1);
        solver::validate_fixed(&files, &instance, 21, None).unwrap();
    }
}
