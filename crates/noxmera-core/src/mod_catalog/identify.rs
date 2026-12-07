//! Shared instances: which local files Modrinth or CurseForge publish, by exact
//! hash, so a shared link references them instead of uploading them.
use super::*;
use serde::Deserialize;
use std::collections::HashMap;

/// A Modrinth file: where to download it and the SHA-512 a `.mrpack` index needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModrinthFile {
    pub url: String,
    pub sha512: String,
}
/// A CurseForge file, with the page the "Missing CurseForge files" window opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurseForgeFile {
    pub file_id: u32,
    pub file_name: String,
    pub page: String,
}

fn modrinth_download(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("cdn.modrinth.com")
            && url.username().is_empty()
            && url.password().is_none()
    })
}
fn curseforge_page(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && matches!(
                url.host_str(),
                Some("www.curseforge.com" | "curseforge.com")
            )
    })
}

impl CatalogApi {
    /// The Modrinth project that published the file with this lowercase SHA-1, if any.
    pub(crate) async fn modrinth_project_by_sha1(
        &self,
        sha1: &str,
    ) -> Result<Option<String>, String> {
        #[derive(Deserialize)]
        struct Version {
            project_id: String,
        }
        if sha1.len() != 40 || !sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let versions: HashMap<String, Version> = network::json(
            network::client()
                .post(format!("{}/version_files", self.modrinth))
                .timeout(std::time::Duration::from_secs(30))
                .json(&serde_json::json!({"hashes": [sha1], "algorithm": "sha1"})),
        )
        .await?;
        Ok(versions
            .into_iter()
            .find(|(hash, _)| hash.eq_ignore_ascii_case(sha1))
            .map(|(_, version)| version.project_id)
            .filter(|project| super::validate_id(project).is_ok()))
    }
    /// Modrinth files by lowercase SHA-1.
    pub(crate) async fn modrinth_files(
        &self,
        sha1: &[String],
    ) -> Result<HashMap<String, ModrinthFile>, String> {
        #[derive(Deserialize)]
        struct Hashes {
            sha1: String,
            sha512: String,
        }
        #[derive(Deserialize)]
        struct File {
            hashes: Hashes,
            url: String,
        }
        #[derive(Deserialize)]
        struct Version {
            files: Vec<File>,
        }
        let mut result = HashMap::new();
        for batch in sha1.chunks(100) {
            let versions: HashMap<String, Version> = network::json(
                network::client()
                    .post(format!("{}/version_files", self.modrinth))
                    .timeout(std::time::Duration::from_secs(30))
                    .json(&serde_json::json!({"hashes": batch, "algorithm": "sha1"})),
            )
            .await?;
            for (hash, version) in versions {
                let hash = hash.to_ascii_lowercase();
                if !batch.contains(&hash) {
                    continue;
                }
                if let Some(file) = version.files.into_iter().find(|file| {
                    file.hashes.sha1.eq_ignore_ascii_case(&hash)
                        && file.hashes.sha512.len() == 128
                        && file.hashes.sha512.bytes().all(|b| b.is_ascii_hexdigit())
                        && modrinth_download(&file.url)
                }) {
                    result.insert(
                        hash,
                        ModrinthFile {
                            url: file.url,
                            sha512: file.hashes.sha512.to_ascii_lowercase(),
                        },
                    );
                }
            }
        }
        Ok(result)
    }

    /// CurseForge files by fingerprint, confirmed by SHA-1 and size; keyed by
    /// lowercase SHA-1. `files`: (fingerprint, sha1, size).
    pub(crate) async fn curseforge_files(
        &self,
        files: &[(u32, String, u64)],
    ) -> Result<HashMap<String, CurseForgeFile>, String> {
        #[derive(Deserialize)]
        struct Envelope<T> {
            data: T,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Matches {
            exact_matches: Vec<Match>,
        }
        #[derive(Deserialize)]
        struct Match {
            file: Matched,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Matched {
            id: u32,
            mod_id: u32,
            file_name: String,
            file_length: u64,
            hashes: Vec<Hash>,
        }
        #[derive(Deserialize)]
        struct Hash {
            algo: u32,
            value: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Project {
            id: u32,
            links: Links,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Links {
            website_url: Option<String>,
        }
        let mut found: HashMap<String, Matched> = HashMap::new();
        for batch in files.chunks(100) {
            let fingerprints: Vec<_> = batch.iter().map(|(fingerprint, ..)| *fingerprint).collect();
            let response: Envelope<Matches> = network::json(
                self.cf_request_method(reqwest::Method::POST, "/fingerprints/432")
                    .await?
                    .json(&serde_json::json!({ "fingerprints": fingerprints })),
            )
            .await?;
            for entry in response.data.exact_matches {
                // The 32-bit fingerprint alone can collide; confirm SHA-1 and size.
                if let Some((_, sha1, _)) = batch.iter().find(|(_, sha1, size)| {
                    *size == entry.file.file_length
                        && entry
                            .file
                            .hashes
                            .iter()
                            .any(|h| h.algo == 1 && h.value.eq_ignore_ascii_case(sha1))
                }) && entry.file.id != 0
                    && entry.file.mod_id != 0
                {
                    found.insert(sha1.to_ascii_lowercase(), entry.file);
                }
            }
        }
        let mut pages = HashMap::new();
        let ids: Vec<u32> = found.values().map(|file| file.mod_id).collect();
        for batch in ids.chunks(100) {
            let projects: Envelope<Vec<Project>> = network::json(
                self.cf_request_method(reqwest::Method::POST, "/mods")
                    .await?
                    .json(&serde_json::json!({ "modIds": batch })),
            )
            .await?;
            for project in projects.data {
                if let Some(url) = project.links.website_url.filter(|url| curseforge_page(url)) {
                    pages.insert(project.id, url.trim_end_matches('/').to_owned());
                }
            }
        }
        Ok(found
            .into_iter()
            .filter_map(|(sha1, file)| {
                let page = format!("{}/download/{}", pages.get(&file.mod_id)?, file.id);
                crate::storage::validate_portable_name(&file.file_name).ok()?;
                Some((
                    sha1,
                    CurseForgeFile {
                        file_id: file.id,
                        file_name: file.file_name,
                        page,
                    },
                ))
            })
            .collect())
    }
}
