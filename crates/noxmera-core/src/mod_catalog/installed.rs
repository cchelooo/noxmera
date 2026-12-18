//! Batch identity lookup for local files; no titles or filename guesses.
use super::*;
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
#[derive(Default)]
pub(crate) struct InstalledIdentities {
    pub projects: HashSet<String>,
    pub versions: HashSet<String>,
}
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
        let mut result = InstalledIdentities::default();
        for batch in files.chunks(100) {
            match provider {
                Provider::Modrinth => {
                    #[derive(Deserialize)]
                    struct Version {
                        #[serde(default)]
                        id: String,
                        project_id: String,
                    }
                    let hashes: Vec<_> = batch.iter().map(|f| &f.sha1).collect();
                    let versions: HashMap<String, Version> = network::json(
                        network::client()
                            .post(format!("{}/version_files", self.modrinth))
                            .timeout(std::time::Duration::from_secs(30))
                            .json(&serde_json::json!({"hashes":hashes,"algorithm":"sha1"})),
                    )
                    .await?;
                    for (hash, version) in versions {
                        if hashes.iter().any(|h| h.eq_ignore_ascii_case(&hash))
                            && validate_id(&version.project_id).is_ok()
                        {
                            if validate_id(&version.id).is_ok() {
                                result.versions.insert(version.id);
                            }
                            result.projects.insert(version.project_id);
                        }
                    }
                }
                Provider::CurseForge => {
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
                    for entry in response.data.exact_matches {
                        // The 32-bit fingerprint alone can collide; confirm full SHA-1 and size.
                        if entry.file.mod_id != 0
                            && batch.iter().any(|file| {
                                file.size == entry.file.file_length
                                    && entry.file.hashes.iter().any(|h| {
                                        h.algo == 1 && h.value.eq_ignore_ascii_case(&file.sha1)
                                    })
                            })
                        {
                            if entry.file.id != 0 {
                                result.versions.insert(entry.file.id.to_string());
                            }
                            result.projects.insert(entry.file.mod_id.to_string());
                        }
                    }
                }
            }
        }
        Ok(result)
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
