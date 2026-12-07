//! Icons for local files that carry none of their own (shader packs never do),
//! taken from the Modrinth project that publishes the exact file (by SHA-1).
//! Cached in `cache/content/icons/`, so each icon is downloaded once; a file
//! Modrinth does not know is remembered for a week.
use super::*;
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Below the content cache, which the cache limit already prunes. File copies
/// there live in two-hex-digit folders, so `icons` cannot collide with them.
const FOLDER: &str = "cache/content/icons";
const MAX_ICON: usize = 256 * 1024;
const RETRY_MISSING: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn valid_sha1(hash: &str) -> bool {
    hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}
fn icon_host(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("cdn.modrinth.com")
            && url.username().is_empty()
            && url.password().is_none()
    })
}
/// Where the icon of the file with this SHA-1 is cached.
fn cached(root: &Path, sha1: &str) -> (PathBuf, PathBuf) {
    let folder = root.join(FOLDER);
    (
        folder.join(format!("{sha1}.png")),
        folder.join(format!("{sha1}.none")),
    )
}
fn recently_missing(marker: &Path) -> bool {
    std::fs::metadata(marker)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|time| {
            SystemTime::now()
                .duration_since(time)
                .is_ok_and(|age| age < RETRY_MISSING)
        })
}
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = path.parent().ok_or("Ruta de caché inválida")?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, bytes).map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

impl CatalogApi {
    /// Cached icon files by lowercase SHA-1, downloading the ones not cached
    /// yet. A file without a Modrinth project is simply absent.
    pub async fn local_file_icons(
        &self,
        paths: &LauncherPaths,
        sha1: Vec<String>,
    ) -> Result<HashMap<String, PathBuf>, String> {
        let root = paths.root().to_owned();
        let mut found = HashMap::new();
        let mut unknown = Vec::new();
        for hash in sha1.into_iter().take(1_000) {
            let hash = hash.to_ascii_lowercase();
            if !valid_sha1(&hash) || found.contains_key(&hash) || unknown.contains(&hash) {
                continue;
            }
            let (icon, missing) = cached(&root, &hash);
            if icon.is_file() {
                found.insert(hash, icon);
            } else if !recently_missing(&missing) {
                unknown.push(hash);
            }
        }
        if unknown.is_empty() {
            return Ok(found);
        }
        #[derive(Deserialize)]
        struct Version {
            project_id: String,
        }
        #[derive(Deserialize)]
        struct Project {
            id: String,
            icon_url: Option<String>,
        }
        let mut projects: HashMap<String, Vec<String>> = HashMap::new();
        for batch in unknown.chunks(100) {
            let versions: HashMap<String, Version> = network::json(
                network::client()
                    .post(format!("{}/version_files", self.modrinth))
                    .timeout(Duration::from_secs(30))
                    .json(&serde_json::json!({"hashes": batch, "algorithm": "sha1"})),
            )
            .await?;
            for (hash, version) in versions {
                let hash = hash.to_ascii_lowercase();
                if batch.contains(&hash) && validate_id(&version.project_id).is_ok() {
                    projects.entry(version.project_id).or_default().push(hash);
                }
            }
        }
        let ids: Vec<_> = projects.keys().cloned().collect();
        let mut icons: HashMap<String, String> = HashMap::new();
        for batch in ids.chunks(100) {
            let listed: Vec<Project> = network::json(
                network::client()
                    .get(format!("{}/projects", self.modrinth))
                    .query(&[(
                        "ids",
                        serde_json::to_string(batch).map_err(|e| e.to_string())?,
                    )])
                    .timeout(Duration::from_secs(30)),
            )
            .await?;
            for project in listed {
                if let Some(url) = project.icon_url.filter(|url| icon_host(url)) {
                    icons.insert(project.id, url);
                }
            }
        }
        for (project, hashes) in projects {
            let Some(url) = icons.get(&project) else {
                continue;
            };
            let Ok(bytes) = network::response_bytes(
                network::client().get(url).timeout(Duration::from_secs(10)),
                MAX_ICON,
            )
            .await
            else {
                continue;
            };
            for hash in hashes {
                let (icon, _) = cached(&root, &hash);
                if write_atomic(&icon, &bytes).is_ok() {
                    found.insert(hash, icon);
                }
            }
        }
        // Only a confirmed answer is remembered: network errors returned above.
        for hash in unknown {
            if !found.contains_key(&hash) {
                let (_, missing) = cached(&root, &hash);
                let _ = write_atomic(&missing, b"");
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn icons_come_from_the_project_of_the_exact_file_and_are_cached() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let known = "a".repeat(40);
        let unknown = "b".repeat(40);
        let cached_hash = "c".repeat(40);
        let (cached_icon, _) = cached(root.path(), &cached_hash);
        write_atomic(&cached_icon, b"png").unwrap();
        let server = super::super::tests::Server::new(HashMap::from([
            (
                "/version_files".into(),
                serde_json::json!({ known.clone(): {"project_id": "shader"} }),
            ),
            (
                "/projects".into(),
                serde_json::json!([{"id": "shader", "icon_url": "http://example.com/icon.png"}]),
            ),
        ]));
        let api = server.api();
        let found = api
            .local_file_icons(
                &paths,
                vec![
                    known.clone(),
                    unknown.clone(),
                    cached_hash.clone(),
                    "bad".into(),
                ],
            )
            .await
            .unwrap();
        // The cached icon needs no request; an icon outside Modrinth's CDN is ignored.
        assert_eq!(found.get(&cached_hash), Some(&cached_icon));
        assert!(!found.contains_key(&known));
        assert!(!found.contains_key("bad"));
        // Both unresolved files are remembered as missing for a week.
        assert!(cached(root.path(), &unknown).1.is_file());
        assert!(cached(root.path(), &known).1.is_file());
        assert!(recently_missing(&cached(root.path(), &unknown).1));
    }
}
