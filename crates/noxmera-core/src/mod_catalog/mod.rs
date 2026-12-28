//! Native mod browsing and installation through the providers' official APIs.
mod batch;
pub mod checker_files;
mod curseforge;
mod identify;
mod install;
mod installed;
mod local_icons;
pub(crate) use identify::{CurseForgeFile, ModrinthFile};
pub use installed::RequiredProject;
pub mod modpack;
mod version_cache;
pub use install::{install, install_controlled, save_download, save_download_controlled};
mod progress;
mod repair;
mod reuse;
mod transfer_hash;
mod update;
pub use progress::{
    DOWNLOAD_ABORTED, DownloadControl, DownloadPhase, DownloadProgress, DownloadProgressCallback,
};
pub use repair::{Repair, install_missing, plan_repair};
pub use update::{Change, Decision, Outcome, Replaced, install_reviewed};
mod modrinth;
mod pack_mods;
mod pack_version;
pub use pack_mods::{MAX_PACK_MODS, ModSide, PackMod, PackMods};
pub use pack_version::{PackVersion, replace_pack};
#[cfg(test)]
mod tests;
#[cfg(test)]
mod update_tests;
use crate::{LauncherPaths, content::ContentKind, network};
use reqwest::{Client, RequestBuilder, header::HeaderValue};
use std::{
    fs::File,
    io::Read,
    sync::{Arc, Mutex, OnceLock},
};
use version_cache::{VersionCache, VersionKey, VersionList};

pub const PAGE_SIZE: usize = 20;
pub const MAX_VERSIONS: usize = 500;
pub const MAX_MODS: usize = 32;
pub const MAX_BODY: usize = 64 * 1024;
/// Catalog types are separate from instance folders: a modpack is never a mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BrowseType {
    Mod,
    Modpack,
    ResourcePack,
    DataPack,
}
impl BrowseType {
    pub const ALL: [Self; 4] = [Self::Mod, Self::Modpack, Self::ResourcePack, Self::DataPack];
    pub fn id(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Modpack => "modpack",
            Self::ResourcePack => "resourcepack",
            Self::DataPack => "datapack",
        }
    }
    pub fn content(self) -> Option<ContentKind> {
        match self {
            Self::Mod => Some(ContentKind::Mod),
            Self::ResourcePack => Some(ContentKind::ResourcePack),
            Self::DataPack => Some(ContentKind::DataPack),
            Self::Modpack => None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Provider {
    Modrinth,
    CurseForge,
}
impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Modrinth => "Modrinth",
            Self::CurseForge => "CurseForge",
        }
    }
    /// CurseForge search can require categories but not exclude them.
    pub fn excludes_categories(self) -> bool {
        self == Self::Modrinth
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Relevance,
    Downloads,
    Updated,
    Newest,
}
impl SortOrder {
    pub fn id(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Downloads => "downloads",
            Self::Updated => "updated",
            Self::Newest => "newest",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Relevance => "Relevancia / popularidad",
            Self::Downloads => "Más descargados",
            Self::Updated => "Actualizados recientemente",
            Self::Newest => "Más recientes",
        }
    }
    pub fn from_id(id: &str) -> Self {
        match id {
            "downloads" => Self::Downloads,
            "updated" => Self::Updated,
            "newest" => Self::Newest,
            _ => Self::Relevance,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Compatibility {
    pub kind: ContentKind,
    pub minecraft: String,
    pub loader: String,
}
impl Compatibility {
    pub fn from_instance(instance: &crate::Instance) -> Self {
        Self {
            kind: ContentKind::Mod,
            minecraft: instance.version.clone(),
            loader: instance
                .loader
                .as_deref()
                .unwrap_or("vanilla")
                .to_lowercase(),
        }
    }
    pub fn for_content(instance: &crate::Instance, kind: ContentKind) -> Self {
        Self {
            kind,
            ..Self::from_instance(instance)
        }
    }
    pub fn filters_loader(&self) -> bool {
        self.kind == ContentKind::Mod && self.can_install()
    }
    pub fn can_install(&self) -> bool {
        self.kind != ContentKind::Mod
            || matches!(
                self.loader.as_str(),
                "fabric" | "quilt" | "forge" | "neoforge"
            )
    }
    fn validate(&self) -> Result<(), String> {
        if self.minecraft.is_empty()
            || self.minecraft.len() > 96
            || !matches!(
                self.loader.as_str(),
                "vanilla" | "fabric" | "quilt" | "forge" | "neoforge"
            )
        {
            Err("Versión o modloader de la instancia no válido".into())
        } else {
            Ok(())
        }
    }
}
/// Optional catalog filters. These never identify an installation destination.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowseCompatibility {
    pub minecraft: Option<String>,
    pub loader: Option<String>,
}
impl BrowseCompatibility {
    pub fn from_instance_filter(compatibility: &Compatibility) -> Self {
        Self {
            minecraft: Some(compatibility.minecraft.clone()),
            loader: compatibility
                .filters_loader()
                .then(|| compatibility.loader.clone()),
        }
    }
    fn for_kind(&self, kind: BrowseType) -> Self {
        Self {
            minecraft: self.minecraft.clone(),
            loader: if matches!(kind, BrowseType::Mod | BrowseType::Modpack) {
                self.loader.clone()
            } else {
                None
            },
        }
    }
    fn validate(&self) -> Result<(), String> {
        if self
            .minecraft
            .as_ref()
            .is_some_and(|v| v.is_empty() || v.len() > 96)
            || self
                .loader
                .as_deref()
                .is_some_and(|l| !matches!(l, "fabric" | "quilt" | "forge" | "neoforge"))
        {
            return Err("Versión o modloader del filtro no válido".into());
        }
        Ok(())
    }
    fn matches(&self, release: &Release) -> bool {
        self.minecraft
            .as_ref()
            .is_none_or(|v| release.game_versions.contains(v))
            && self
                .loader
                .as_ref()
                .is_none_or(|l| release.loaders.contains(l))
    }
}
/// Provider-specific category IDs are scoped to a content type.
#[derive(Clone, Debug)]
pub struct Category {
    pub id: String,
    pub label: String,
    /// Modrinth groups tags under a header (categories, features, resolutions,
    /// performance impact); CurseForge categories have none.
    pub group: Option<String>,
}
/// One category condition of a search: required, or excluded when `exclude`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryTerm {
    pub id: String,
    pub exclude: bool,
}
/// Most category conditions a single search accepts (CurseForge allows 10 IDs).
pub const MAX_CATEGORY_TERMS: usize = 10;
/// Modrinth's own order of tag headers; unknown headers go last, then none.
fn group_order(group: Option<&str>) -> u8 {
    match group {
        Some("categories") => 0,
        Some("features") => 1,
        Some("resolutions") => 2,
        Some("performance impact") => 3,
        Some(_) => 4,
        None => 5,
    }
}
pub struct BrowseFilter<'a> {
    pub kind: BrowseType,
    pub compatibility: Option<&'a BrowseCompatibility>,
    /// Every included category must match (Modrinth) or any of them (CurseForge).
    pub categories: &'a [CategoryTerm],
    /// Only projects for this side (Modrinth; CurseForge does not publish it).
    pub environment: Option<Environment>,
}
/// Where a mod runs, as a browse filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Environment {
    /// Works on the client and the server does not need it (Sodium, minimaps).
    Client,
    /// Works on a server.
    Server,
}
/// Screenshots kept per search result (thumbnails).
pub const MAX_GALLERY: usize = 12;
/// Loader IDs a search result can carry, in display order.
pub const LOADERS: [&str; 4] = ["fabric", "quilt", "forge", "neoforge"];
#[derive(Clone, Debug, Default)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub author: String,
    pub icon: Option<String>,
    pub url: String,
    /// Total downloads as the provider reports them (0 when unknown).
    pub downloads: u64,
    /// Last update (RFC 3339), empty when unknown.
    pub updated: String,
    /// Supported loaders among [`LOADERS`], when the search tells.
    pub loaders: Vec<String>,
    /// Screenshot thumbnail URLs (at most [`MAX_GALLERY`]).
    pub gallery: Vec<String>,
}
pub struct SearchPage {
    pub projects: Vec<Project>,
    pub total: usize,
}
#[derive(Clone, Debug)]
pub struct Dependency {
    pub project: Option<String>,
    pub version: Option<String>,
}
#[derive(Clone, Debug)]
pub struct DownloadFile {
    pub name: String,
    pub url: String,
    pub sha1: String,
    pub size: u64,
}
#[derive(Clone, Debug)]
pub struct Release {
    pub id: String,
    pub project: String,
    pub name: String,
    pub channel: String,
    pub published: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub file: Option<DownloadFile>,
    pub required: Vec<Dependency>,
    pub incompatible: Vec<Dependency>,
}
impl Release {
    fn compatible(&self, compatibility: &Compatibility) -> bool {
        self.game_versions.contains(&compatibility.minecraft)
            && (!compatibility.filters_loader() || self.loaders.contains(&compatibility.loader))
    }
}
pub struct Details {
    pub body: String,
    pub html: bool,
    pub versions: Arc<[Release]>,
    pub truncated: bool,
}
#[derive(Clone, Debug)]
pub struct ChosenMod {
    pub provider: Provider,
    pub project: String,
    pub version: String,
    pub title: String,
    pub icon: Option<String>,
}
#[derive(Clone)]
pub struct PlannedMod {
    pub choice: ChosenMod,
    pub version_name: String,
    pub dependency: bool,
    pub file: DownloadFile,
    pub required: Vec<ModKey>,
    pub installed: Option<crate::mods::ExistingFile>,
    /// Other versions of the same mod that this file takes the place of.
    pub replaces: Vec<Replaced>,
}
#[derive(Clone)]
pub struct InstallPlan {
    pub files: Vec<PlannedMod>,
    /// Mods of the instance that it turns on: nothing to download.
    pub enables: Vec<crate::mods::review::TurnedOff>,
    pub compatibility: Compatibility,
    pub(crate) name: String,
    pub(crate) revision: Vec<u8>,
    mod_snapshot: Option<crate::mods::InstalledModIds>,
    /// Set by `CatalogApi::plan_optimization`: what it replaces or disables.
    pub optimization: Option<crate::mods::Leaving>,
    /// Whether what the new mods require is resolved and checked.
    dependencies: bool,
    /// What the player left out of the plan.
    omitted: std::collections::HashSet<ModKey>,
    /// The instance came from a modpack, whose author chose its versions.
    pub from_modpack: bool,
    /// The instance is linked to Global.
    pub linked: bool,
}

pub type ModKey = (Provider, String);
#[derive(Default)]
struct MetadataCache {
    categories: std::collections::HashMap<(Provider, BrowseType), Arc<[Category]>>,
    classes: std::collections::HashMap<String, u32>,
    releases: std::collections::HashMap<(Provider, String), Release>,
    versions: VersionCache,
    projects: std::collections::HashMap<ModKey, Project>,
    /// Who publishes each local file, by SHA-1; `None` when the provider does not know it.
    identified: std::collections::HashMap<(Provider, String), Option<installed::Identity>>,
}
#[derive(Clone)]
pub struct CatalogApi {
    modrinth: String,
    curseforge: String,
    key: Result<HeaderValue, String>,
    service_store: Option<crate::InstanceStore>,
    cache: Arc<Mutex<MetadataCache>>,
}
impl CatalogApi {
    #[cfg(test)]
    pub(crate) fn fixture_service(paths: &LauncherPaths) -> Self {
        Self {
            modrinth: "https://api.modrinth.com/v2".into(),
            curseforge: "https://api.curseforge.com/v1".into(),
            key: Err("No local CurseForge key in this fixture".into()),
            service_store: Some(crate::InstanceStore::new(paths.clone())),
            cache: Default::default(),
        }
    }
    /// Unfiltered browsing is explicit and does not relax installation validation.
    pub async fn browse_search(
        &self,
        provider: Provider,
        kind: BrowseType,
        compatibility: Option<&Compatibility>,
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        if let Some(compatibility) = compatibility {
            compatibility.validate()?;
        }
        let compatibility = compatibility.map(BrowseCompatibility::from_instance_filter);
        self.browse_filtered_search(
            provider,
            BrowseFilter {
                kind,
                compatibility: compatibility.as_ref(),
                categories: &[],
                environment: None,
            },
            query,
            offset,
            sort,
        )
        .await
    }
    pub async fn categories(
        &self,
        provider: Provider,
        kind: BrowseType,
    ) -> Result<Arc<[Category]>, String> {
        let key = (provider, kind);
        if let Some(items) = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.categories.get(&key).cloned())
        {
            return Ok(items);
        }
        let mut items = match provider {
            Provider::Modrinth => self.mr_categories(kind).await?,
            Provider::CurseForge => self.cf_categories(kind).await?,
        };
        if items.len() > 1024 {
            return Err("El catálogo excedió el límite de categorías".into());
        }
        items.sort_by_cached_key(|c| {
            (
                group_order(c.group.as_deref()),
                c.label.to_lowercase(),
                c.id.clone(),
            )
        });
        items.dedup_by(|a, b| a.id == b.id);
        let items: Arc<[Category]> = items.into();
        if let Ok(mut cache) = self.cache.lock() {
            cache.categories.insert(key, items.clone());
        }
        Ok(items)
    }
    pub async fn browse_filtered_search(
        &self,
        provider: Provider,
        filter: BrowseFilter<'_>,
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        let BrowseFilter {
            kind,
            compatibility,
            categories: terms,
            environment,
        } = filter;
        let compatibility = compatibility.map(|c| c.for_kind(kind));
        if let Some(c) = &compatibility {
            c.validate()?;
        }
        let compatibility = compatibility.as_ref();
        if terms.len() > MAX_CATEGORY_TERMS {
            return Err("Selecciona hasta 10 categorías".into());
        }
        if terms.iter().any(|t| t.exclude) && !provider.excludes_categories() {
            return Err("CurseForge no permite excluir categorías".into());
        }
        if !terms.is_empty() {
            let known = self.categories(provider, kind).await?;
            if terms.iter().any(|t| !known.iter().any(|c| c.id == t.id)) {
                return Err("La categoría no corresponde al proveedor y tipo seleccionados".into());
            }
        }
        if query.len() > 1024 {
            return Err("La búsqueda supera 1024 bytes".into());
        }
        match provider {
            Provider::Modrinth => {
                let environment = environment.filter(|_| kind == BrowseType::Mod);
                self.mr_browse_search(
                    kind.id(),
                    compatibility,
                    terms,
                    environment,
                    query,
                    offset,
                    sort,
                )
                .await
            }
            Provider::CurseForge => {
                self.cf_browse_search(kind, compatibility, terms, query, offset, sort)
                    .await
            }
        }
    }

    pub async fn browse_details(
        &self,
        provider: Provider,
        kind: BrowseType,
        project: &str,
        compatibility: Option<&Compatibility>,
    ) -> Result<Details, String> {
        if let Some(compatibility) = compatibility {
            compatibility.validate()?;
        }
        let compatibility = compatibility.map(BrowseCompatibility::from_instance_filter);
        self.browse_filtered_details(provider, kind, project, compatibility.as_ref())
            .await
    }
    pub async fn browse_filtered_details(
        &self,
        provider: Provider,
        kind: BrowseType,
        project: &str,
        compatibility: Option<&BrowseCompatibility>,
    ) -> Result<Details, String> {
        validate_id(project)?;
        let compatibility = compatibility.map(|c| c.for_kind(kind));
        if let Some(c) = &compatibility {
            c.validate()?;
        }
        let compatibility = compatibility.as_ref();
        let key: VersionKey = (
            provider,
            project.to_owned(),
            compatibility
                .and_then(|c| c.minecraft.clone())
                .unwrap_or_default(),
            format!(
                "browse:{}:{}",
                kind.id(),
                compatibility
                    .and_then(|c| c.loader.as_deref())
                    .unwrap_or("*")
            ),
        );
        let cached = self
            .cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.versions.get(&key));
        let versions = async {
            if let Some(cached) = cached {
                return Ok::<_, String>(cached);
            }
            let mut releases = match provider {
                Provider::Modrinth => self.mr_browse_versions(project, compatibility).await?,
                Provider::CurseForge => self.cf_browse_versions(project, compatibility).await?,
            };
            releases.retain(|release| {
                compatibility.is_none_or(|c| c.matches(release))
                    // V2 also returns mod wrappers for data packs. Keep actual data-pack releases.
                    && (provider != Provider::Modrinth || kind != BrowseType::DataPack || release.loaders.iter().any(|l| l == "datapack"))
            });
            releases.sort_by(|a, b| b.published.cmp(&a.published));
            let truncated = releases.len() > MAX_VERSIONS;
            releases.truncate(MAX_VERSIONS);
            let list = VersionList {
                items: releases.into(),
                truncated,
            };
            if let Ok(mut cache) = self.cache.lock() {
                cache.versions.insert(key, list.clone());
            }
            Ok(list)
        };
        let (body, versions) = tokio::try_join!(self.body(provider, project), versions)?;
        Ok(Details {
            body: body[..body.floor_char_boundary(body.len().min(MAX_BODY))].to_owned(),
            html: provider == Provider::CurseForge,
            versions: versions.items,
            truncated: versions.truncated,
        })
    }
    pub fn new(paths: &LauncherPaths) -> Self {
        Self {
            modrinth: "https://api.modrinth.com/v2".into(),
            curseforge: "https://api.curseforge.com/v1".into(),
            key: load_key(paths),
            service_store: Some(crate::InstanceStore::new(paths.clone())),
            cache: Default::default(),
        }
    }
    pub fn remember_release(&self, provider: Provider, release: Release) {
        if let Ok(mut cache) = self.cache.lock() {
            if cache.releases.len() >= 128 {
                cache.releases.clear();
            }
            cache
                .releases
                .insert((provider, release.id.clone()), release);
        }
    }
    /// A project's title and icon by ID (cached), e.g. to name dependencies.
    pub async fn project_info(&self, provider: Provider, id: &str) -> Result<Project, String> {
        validate_id(id)?;
        self.project(provider, id).await
    }
    /// What changed in one release, as the provider wrote it (Markdown on
    /// Modrinth, HTML on CurseForge), bounded to [`MAX_BODY`].
    pub async fn changelog(
        &self,
        provider: Provider,
        project: &str,
        version: &str,
    ) -> Result<String, String> {
        validate_id(project)?;
        validate_id(version)?;
        let text = match provider {
            Provider::Modrinth => self.mr_changelog(version).await?,
            Provider::CurseForge => self.cf_changelog(project, version).await?,
        };
        Ok(text[..text.floor_char_boundary(text.len().min(MAX_BODY))].to_owned())
    }
    async fn project(&self, provider: Provider, id: &str) -> Result<Project, String> {
        if let Some(project) = self
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.projects.get(&(provider, id.into())).cloned())
        {
            return Ok(project);
        }
        let project = match provider {
            Provider::Modrinth => self.mr_project(id).await?,
            Provider::CurseForge => self.cf_project(id).await?,
        };
        if let Ok(mut cache) = self.cache.lock() {
            if cache.projects.len() >= 64 {
                cache.projects.clear();
            }
            cache
                .projects
                .insert((provider, id.into()), project.clone());
        }
        Ok(project)
    }
    async fn cf_request(&self, path: &str) -> Result<RequestBuilder, String> {
        self.cf_request_method(reqwest::Method::GET, path).await
    }
    async fn cf_request_method(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<RequestBuilder, String> {
        static CLIENT: OnceLock<Client> = OnceLock::new();
        // Never forward the API key to a redirect destination.
        let client = CLIENT.get_or_init(|| {
            Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("NoxmeraLauncher/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(std::time::Duration::from_secs(15))
                .pool_idle_timeout(std::time::Duration::from_secs(30))
                .pool_max_idle_per_host(2)
                .build()
                .expect("Cliente CurseForge")
        });
        let key = match self.key.clone() {
            Ok(key) => key,
            Err(error) => {
                let store = self.service_store.as_ref().ok_or(error)?;
                let service = crate::global::Client::connect(store)
                    .await
                    .map_err(|error| {
                        if error == "Sign in with Minecraft to use Global" {
                            "Inicia sesión con Minecraft para usar CurseForge a través de Noxmera"
                                .into()
                        } else {
                            error
                        }
                    })?;
                return service.curseforge_request(method, path);
            }
        };
        Ok(client
            .request(method, format!("{}{path}", self.curseforge))
            .header("x-api-key", key)
            .timeout(std::time::Duration::from_secs(30)))
    }
    pub async fn search(
        &self,
        provider: Provider,
        compatibility: &Compatibility,
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        compatibility.validate()?;
        if query.len() > 1024 {
            return Err("La búsqueda supera 1024 bytes".into());
        }
        match provider {
            Provider::Modrinth => self.mr_search(compatibility, query, offset, sort).await,
            Provider::CurseForge => self.cf_search(compatibility, query, offset, sort).await,
        }
    }
    pub async fn details(
        &self,
        provider: Provider,
        project: &str,
        compatibility: &Compatibility,
    ) -> Result<Details, String> {
        validate_id(project)?;
        compatibility.validate()?;
        let (body, versions) = tokio::try_join!(
            self.body(provider, project),
            self.versions(provider, project, compatibility)
        )?;
        Ok(Details {
            body: body[..body.floor_char_boundary(body.len().min(MAX_BODY))].to_owned(),
            html: provider == Provider::CurseForge,
            versions: versions.items,
            truncated: versions.truncated,
        })
    }
    async fn body(&self, provider: Provider, project: &str) -> Result<String, String> {
        match provider {
            Provider::Modrinth => self.mr_body(project).await,
            Provider::CurseForge => self.cf_body(project).await,
        }
    }
    /// The newest downloadable stable release for this exact game and loader.
    pub async fn stable_mod_release(
        &self,
        project: &str,
        compatibility: &Compatibility,
    ) -> Result<Option<Release>, String> {
        compatibility.validate()?;
        Ok(self
            .versions(Provider::Modrinth, project, compatibility)
            .await?
            .items
            .iter()
            .find(|release| release.channel == "release" && release.file.is_some())
            .cloned())
    }
    /// The newest stable release, if the installed file is an older one of the same
    /// project for this Minecraft and loader. Unknown files are never called old.
    pub async fn newer_stable_release(
        &self,
        project: &str,
        compatibility: &Compatibility,
        installed_sha1: &str,
    ) -> Result<Option<Release>, String> {
        compatibility.validate()?;
        let list = self
            .versions(Provider::Modrinth, project, compatibility)
            .await?;
        let own = |release: &&Release| {
            release
                .file
                .as_ref()
                .is_some_and(|file| file.sha1.eq_ignore_ascii_case(installed_sha1))
        };
        let Some(installed) = list.items.iter().find(own) else {
            return Ok(None);
        };
        Ok(list
            .items
            .iter()
            .find(|release| release.channel == "release" && release.file.is_some())
            .filter(|stable| stable.id != installed.id && stable.published > installed.published)
            .cloned())
    }
    /// Every Modrinth release of a project for this exact game and loader, any
    /// channel, newest first.
    pub async fn mod_releases(
        &self,
        project: &str,
        compatibility: &Compatibility,
    ) -> Result<Arc<[Release]>, String> {
        compatibility.validate()?;
        Ok(self
            .versions(Provider::Modrinth, project, compatibility)
            .await?
            .items)
    }
    /// Look up an audited Modrinth file without substituting a newer release.
    pub async fn exact_mod_release(
        &self,
        project: &str,
        version: &str,
        compatibility: &Compatibility,
    ) -> Result<Option<Release>, String> {
        compatibility.validate()?;
        Ok(self
            .versions(Provider::Modrinth, project, compatibility)
            .await?
            .items
            .iter()
            .find(|release| release.id == version && release.file.is_some())
            .cloned())
    }
    async fn versions(
        &self,
        provider: Provider,
        project: &str,
        compatibility: &Compatibility,
    ) -> Result<VersionList, String> {
        validate_id(project)?;
        let key: VersionKey = (
            provider,
            project.to_owned(),
            compatibility.minecraft.clone(),
            format!("{:?}:{}", compatibility.kind, compatibility.loader),
        );
        if let Some(versions) = self
            .cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.versions.get(&key))
        {
            return Ok(versions);
        }
        let mut versions = match provider {
            Provider::Modrinth => self.mr_versions(project, compatibility).await?,
            Provider::CurseForge => self.cf_versions(project, compatibility).await?,
        };
        versions.retain(|release| release.compatible(compatibility));
        versions.sort_by(|a, b| b.published.cmp(&a.published));
        let truncated = versions.len() > MAX_VERSIONS;
        versions.truncate(MAX_VERSIONS);
        let versions = VersionList {
            items: versions.into(),
            truncated,
        };
        if let Ok(mut cache) = self.cache.lock() {
            cache.versions.insert(key, versions.clone());
        }
        Ok(versions)
    }
    async fn version(
        &self,
        choice: &ChosenMod,
        compatibility: &Compatibility,
    ) -> Result<Release, String> {
        validate_id(&choice.project)?;
        validate_id(&choice.version)?;
        let cached = self.cache.lock().ok().and_then(|cache| {
            cache
                .releases
                .get(&(choice.provider, choice.version.clone()))
                .cloned()
        });
        let release = if let Some(release) = cached {
            release
        } else {
            match choice.provider {
                Provider::Modrinth => self.mr_version(&choice.version).await?,
                Provider::CurseForge => self.cf_version(&choice.project, &choice.version).await?,
            }
        };
        self.remember_release(choice.provider, release.clone());
        if release.project != choice.project
            || release.id != choice.version
            || !release.compatible(compatibility)
        {
            return Err("La versión seleccionada no es compatible con la instancia".into());
        }
        Ok(release)
    }
}
fn load_key(paths: &LauncherPaths) -> Result<HeaderValue, String> {
    let value = if let Ok(value) = std::env::var("CURSEFORGE_API_KEY") {
        value
    } else {
        let path = crate::storage::safe_relative(paths.root(), "curseforge-api-key")?;
        let file=File::open(path).map_err(|_|"Configura CURSEFORGE_API_KEY o el archivo curseforge-api-key de Noxmera para usar CurseForge")?;
        let mut value = String::new();
        file.take(4097)
            .read_to_string(&mut value)
            .map_err(|_| "No se pudo leer la clave de CurseForge")?;
        value
    };
    if value.len() > 4096 || value.trim().is_empty() {
        return Err("La clave de CurseForge no es válida".into());
    }
    let mut value =
        HeaderValue::from_str(value.trim()).map_err(|_| "La clave de CurseForge no es válida")?;
    value.set_sensitive(true);
    Ok(value)
}
fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        Err("Identificador de catálogo inválido".into())
    } else {
        Ok(())
    }
}
fn numeric_id(id: &str) -> Result<u32, String> {
    id.parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or("Identificador CurseForge inválido".into())
}
fn short(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}
fn check_files(file: &DownloadFile, provider: Provider) -> Result<(), String> {
    check_file_metadata(file, provider)?;
    let url = reqwest::Url::parse(&file.url).map_err(|_| "URL de descarga inválida")?;
    let host = url.host_str().unwrap_or_default();
    let allowed = match provider {
        Provider::Modrinth => host == "cdn.modrinth.com",
        Provider::CurseForge => host.ends_with(".forgecdn.net") || host == "forgecdn.net",
    };
    if url.scheme() != "https"
        || !allowed
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("El archivo no procede del CDN oficial del proveedor".into());
    }
    Ok(())
}
fn check_file_metadata(file: &DownloadFile, provider: Provider) -> Result<(), String> {
    crate::storage::validate_portable_name(&file.name)?;
    if !(file.name.to_ascii_lowercase().ends_with(".jar")
        || file.name.to_ascii_lowercase().ends_with(".zip")
        || (provider == Provider::Modrinth && file.name.to_ascii_lowercase().ends_with(".mrpack")))
        || file.size == 0
        || file.size > 512 * 1024 * 1024
        || file.sha1.len() != 40
        || !file.sha1.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("El proveedor devolvió un archivo sin integridad/tamaño válidos".into());
    }
    Ok(())
}

pub fn safe_project_link(value: &str) -> bool {
    reqwest::Url::parse(value).ok().is_some_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && matches!(
                url.host_str(),
                Some("modrinth.com" | "curseforge.com" | "www.curseforge.com")
            )
    })
}
