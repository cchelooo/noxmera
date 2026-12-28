//! Batch identity lookup for local files; no titles or filename guesses.
use super::*;
use crate::mods::fingerprints::FileFingerprint;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};
struct CancelScan(Arc<AtomicBool>);
impl Drop for CancelScan {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
/// Who publishes a file, by its exact hash.
#[derive(Clone, Debug)]
pub(crate) struct Identity {
    pub project: String,
    pub version: String,
    /// As the provider shows it; empty when it does not say.
    pub name: String,
    /// RFC 3339; empty when unknown.
    pub published: String,
}
/// A file of the instance that a provider publishes.
#[derive(Clone, Debug)]
pub(crate) struct InstalledRelease {
    pub file: crate::mods::ExistingFile,
    pub identity: Identity,
}
impl InstalledRelease {
    pub fn enabled(&self) -> bool {
        crate::mods::is_enabled(&self.file.file_name)
    }
}
#[derive(Default)]
pub(crate) struct InstalledIdentities {
    pub projects: HashSet<String>,
    pub versions: HashSet<String>,
    pub releases: Vec<InstalledRelease>,
}
/// Answers kept per session; identifying a file never changes.
const IDENTIFIED_LIMIT: usize = 20_000;

impl CatalogApi {
    pub async fn installed_projects(
        &self,
        provider: Provider,
        store: crate::mods::ModStore,
    ) -> Result<HashSet<String>, String> {
        Ok(self
            .installed_identities(provider, store, false, vec![])
            .await?
            .projects)
    }
    /// Provider project and release IDs of local files, by exact hash. `active_only`
    /// skips `.disabled` files (they cannot conflict at launch).
    pub(crate) async fn installed_identities(
        &self,
        provider: Provider,
        store: crate::mods::ModStore,
        active_only: bool,
        skip: Vec<String>,
    ) -> Result<InstalledIdentities, String> {
        if provider == Provider::CurseForge && self.service_store.is_none() {
            let _ = self.key.clone()?;
        }
        let cancel = CancelScan(Arc::new(AtomicBool::new(false)));
        let flag = cancel.0.clone();
        let files = tokio::task::spawn_blocking(move || {
            store.catalog_fingerprints(provider == Provider::CurseForge, active_only, &skip, &flag)
        })
        .await
        .map_err(|_| "No se pudieron identificar los archivos instalados")??;
        let known = |sha1: &str| {
            let cache = self.cache.lock().ok()?;
            cache.identified.get(&(provider, sha1.to_owned())).cloned()
        };
        let unknown: Vec<_> = files.iter().filter(|f| known(&f.sha1).is_none()).collect();
        for batch in unknown.chunks(100) {
            let mut found = match provider {
                Provider::Modrinth => self.identify_modrinth(batch).await?,
                Provider::CurseForge => self.identify_curseforge(batch).await?,
            };
            if let Ok(mut cache) = self.cache.lock() {
                if cache.identified.len() >= IDENTIFIED_LIMIT {
                    cache.identified.clear();
                }
                for file in batch {
                    let identity = found.remove(&file.sha1);
                    cache
                        .identified
                        .insert((provider, file.sha1.clone()), identity);
                }
            }
        }
        let mut result = InstalledIdentities::default();
        for file in files {
            let Some(Some(identity)) = known(&file.sha1) else {
                continue;
            };
            if !identity.version.is_empty() {
                result.versions.insert(identity.version.clone());
            }
            result.projects.insert(identity.project.clone());
            result.releases.push(InstalledRelease {
                file: crate::mods::ExistingFile {
                    file_name: file.name,
                    sha1: file.sha1,
                    size: file.size,
                },
                identity,
            });
        }
        Ok(result)
    }

    async fn identify_modrinth(
        &self,
        batch: &[&FileFingerprint],
    ) -> Result<HashMap<String, Identity>, String> {
        #[derive(Deserialize)]
        struct Version {
            #[serde(default)]
            id: String,
            project_id: String,
            #[serde(default)]
            version_number: String,
            #[serde(default)]
            date_published: String,
        }
        let hashes: Vec<_> = batch.iter().map(|f| &f.sha1).collect();
        let versions: HashMap<String, Version> = network::json(
            network::client()
                .post(format!("{}/version_files", self.modrinth))
                .timeout(std::time::Duration::from_secs(30))
                .json(&serde_json::json!({"hashes":hashes,"algorithm":"sha1"})),
        )
        .await?;
        let mut found = HashMap::new();
        for (hash, version) in versions {
            if let Some(file) = batch.iter().find(|f| f.sha1.eq_ignore_ascii_case(&hash))
                && validate_id(&version.project_id).is_ok()
            {
                found.insert(
                    file.sha1.clone(),
                    Identity {
                        project: version.project_id,
                        version: Some(version.id)
                            .filter(|id| validate_id(id).is_ok())
                            .unwrap_or_default(),
                        name: short(&version.version_number, 128),
                        published: version.date_published,
                    },
                );
            }
        }
        Ok(found)
    }

    async fn identify_curseforge(
        &self,
        batch: &[&FileFingerprint],
    ) -> Result<HashMap<String, Identity>, String> {
        #[derive(Deserialize)]
        struct Envelope {
            data: Matches,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Matches {
            exact_matches: Vec<Match>,
        }
        #[derive(Deserialize)]
        struct Match {
            file: MatchedFile,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct MatchedFile {
            #[serde(default)]
            id: u32,
            mod_id: u32,
            file_length: u64,
            hashes: Vec<Hash>,
            #[serde(default)]
            display_name: String,
            #[serde(default)]
            file_date: String,
        }
        #[derive(Deserialize)]
        struct Hash {
            algo: u32,
            value: String,
        }
        let fingerprints: Vec<_> = batch.iter().map(|f| f.curseforge).collect();
        let response: Envelope = network::json(
            self.cf_request_method(reqwest::Method::POST, "/fingerprints/432")
                .await?
                .json(&serde_json::json!({"fingerprints":fingerprints})),
        )
        .await?;
        let mut found = HashMap::new();
        for entry in response.data.exact_matches {
            // The 32-bit fingerprint alone can collide; confirm full SHA-1 and size.
            let own = |file: &&&FileFingerprint| {
                file.size == entry.file.file_length
                    && entry
                        .file
                        .hashes
                        .iter()
                        .any(|h| h.algo == 1 && h.value.eq_ignore_ascii_case(&file.sha1))
            };
            if entry.file.mod_id != 0
                && let Some(file) = batch.iter().find(own)
            {
                found.insert(
                    file.sha1.clone(),
                    Identity {
                        project: entry.file.mod_id.to_string(),
                        version: match entry.file.id {
                            0 => String::new(),
                            id => id.to_string(),
                        },
                        name: short(&entry.file.display_name, 128),
                        published: entry.file.file_date,
                    },
                );
            }
        }
        Ok(found)
    }
}

/// A project another release requires, as Modrinth names it.
#[derive(Clone, Debug)]
pub struct RequiredProject {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub icon: Option<String>,
}

impl CatalogApi {
    /// The projects the Modrinth release with this exact SHA-1 declares as
    /// required. Empty when the file is not a Modrinth release.
    pub async fn modrinth_required_by_hash(
        &self,
        sha1: &str,
    ) -> Result<Vec<RequiredProject>, String> {
        #[derive(Deserialize)]
        struct Dependency {
            project_id: Option<String>,
            dependency_type: String,
        }
        #[derive(Deserialize)]
        struct Version {
            #[serde(default)]
            dependencies: Vec<Dependency>,
        }
        #[derive(Deserialize)]
        struct Project {
            id: String,
            slug: String,
            title: String,
            icon_url: Option<String>,
        }
        if sha1.len() != 40 || !sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("SHA-1 inválido".into());
        }
        let versions: HashMap<String, Version> = network::json(
            network::client()
                .post(format!("{}/version_files", self.modrinth))
                .timeout(std::time::Duration::from_secs(30))
                .json(&serde_json::json!({"hashes":[sha1],"algorithm":"sha1"})),
        )
        .await?;
        let ids: Vec<String> = versions
            .into_iter()
            .filter(|(hash, _)| hash.eq_ignore_ascii_case(sha1))
            .flat_map(|(_, version)| version.dependencies)
            .filter(|d| d.dependency_type == "required")
            .filter_map(|d| d.project_id)
            .filter(|id| validate_id(id).is_ok())
            .take(32)
            .collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let projects: Vec<Project> = network::json(
            network::client()
                .get(format!("{}/projects", self.modrinth))
                .query(&[(
                    "ids",
                    serde_json::to_string(&ids).map_err(|e| e.to_string())?,
                )])
                .timeout(std::time::Duration::from_secs(30)),
        )
        .await?;
        Ok(projects
            .into_iter()
            .filter(|p| validate_id(&p.id).is_ok())
            .map(|p| RequiredProject {
                id: p.id,
                slug: p.slug,
                title: p.title,
                icon: p.icon_url,
            })
            .collect())
    }
}
