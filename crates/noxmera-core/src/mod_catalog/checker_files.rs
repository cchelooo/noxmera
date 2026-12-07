//! Modpacks published on Modrinth cannot ship files that only exist on
//! CurseForge. Some (Better MC, …) include the "Missing Mods Checker" mod, whose
//! `config/missing_mods_checker.json` lists those files with their CurseForge
//! download page; the mod then stops the game with its own window. Noxmera reads
//! the same list before launching, downloads what CurseForge allows through its
//! API and, for files whose authors only allow browser downloads, picks them up
//! from a folder (Downloads) by exact SHA-1 and size, even if renamed.
use super::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

const CONFIG: &str = "config/missing_mods_checker.json";
const MAX_FILES: usize = 500;
/// Folders the checker may name; anything else is ignored.
const DESTINATIONS: [&str; 4] = ["mods", "resourcepacks", "shaderpacks", "datapacks"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckerFile {
    pub display_name: String,
    /// File name, or a Java regex the checker matches against names.
    pub pattern: String,
    pub file_id: u32,
    /// The CurseForge page the pack author linked.
    pub page: String,
    pub destination: String,
}

#[derive(Clone, Debug)]
pub struct CheckerDownload {
    pub file: CheckerFile,
    /// Name to save it as inside its destination.
    pub target: String,
    pub descriptor: DownloadFile,
    /// CurseForge allows downloading it here; otherwise only from the browser.
    pub automatic: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    display_name: String,
    pattern: String,
    url: String,
    #[serde(default = "default_destination")]
    destination: String,
}
fn default_destination() -> String {
    "mods".into()
}

/// The CurseForge file ID of a `…/download/<id>` or `…/files/<id>` page.
fn file_id(url: &str) -> Option<u32> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    if host != "www.curseforge.com" && host != "curseforge.com" {
        return None;
    }
    let mut parts = parsed
        .path_segments()?
        .collect::<Vec<_>>()
        .into_iter()
        .rev();
    let id = parts.next()?.parse().ok()?;
    matches!(parts.next(), Some("download" | "files")).then_some(id)
}

/// Names a checker pattern accepts: the literal name, or a full regex match.
fn present(pattern: &str, names: &[String]) -> bool {
    if names.iter().any(|name| name == pattern) {
        return true;
    }
    regex::Regex::new(&format!("^(?:{pattern})$"))
        .is_ok_and(|regex| names.iter().any(|name| regex.is_match(name)))
}

/// A pattern that is just a file name (the usual case) is kept as the saved
/// name, so the in-game checker finds it too.
fn plain_name(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern.contains(['*', '\\', '^', '$', '|', '?', '/'])
        && !pattern.starts_with('.')
}

fn folder_names(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .map(|name| {
                    name.strip_suffix(".disabled")
                        .map(str::to_owned)
                        .unwrap_or(name)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Files the pack's checker requires that are not in the instance yet. A pack
/// without the checker's list gives an empty result.
pub fn pending_checker_files(instance: &Path) -> Result<Vec<CheckerFile>, String> {
    let path = instance.join(CONFIG);
    let Ok(metadata) = std::fs::metadata(&path) else {
        return Ok(vec![]);
    };
    if metadata.len() > 2 * 1024 * 1024 {
        return Err("La lista de mods de CurseForge del modpack es demasiado grande".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let entries: Vec<Entry> =
        serde_json::from_slice(&bytes).map_err(|_| "La lista de mods de CurseForge es inválida")?;
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    let mut pending = Vec::new();
    for entry in entries.into_iter().take(MAX_FILES) {
        let destination = entry
            .destination
            .trim()
            .trim_matches('/')
            .to_ascii_lowercase();
        if !DESTINATIONS.contains(&destination.as_str()) {
            continue;
        }
        let Some(id) = file_id(&entry.url) else {
            continue;
        };
        let existing = names
            .entry(destination.clone())
            .or_insert_with(|| folder_names(&instance.join(&destination)));
        if present(&entry.pattern, existing) {
            continue;
        }
        pending.push(CheckerFile {
            display_name: entry.display_name.trim().chars().take(200).collect(),
            pattern: entry.pattern,
            file_id: id,
            page: entry.url,
            destination,
        });
    }
    Ok(pending)
}

impl CatalogApi {
    /// Exact CurseForge files for the checker's list, in batches.
    pub async fn resolve_checker_files(
        &self,
        files: Vec<CheckerFile>,
    ) -> Result<Vec<CheckerDownload>, String> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Hash {
            value: String,
            algo: u32,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct File {
            id: u32,
            file_name: String,
            file_length: u64,
            download_url: Option<String>,
            #[serde(default)]
            hashes: Vec<Hash>,
            #[serde(default = "available")]
            is_available: bool,
        }
        fn available() -> bool {
            true
        }
        #[derive(serde::Deserialize)]
        struct Data {
            data: Vec<File>,
        }
        let mut found = HashMap::new();
        for batch in files.chunks(50) {
            let ids: Vec<_> = batch.iter().map(|file| file.file_id).collect();
            let page: Data = network::json(
                self.cf_request_method(reqwest::Method::POST, "/mods/files")
                    .await?
                    .json(&serde_json::json!({ "fileIds": ids })),
            )
            .await?;
            for file in page.data {
                if ids.contains(&file.id) {
                    found.insert(file.id, file);
                }
            }
        }
        let mut downloads = Vec::new();
        for file in files {
            let Some(remote) = found.remove(&file.file_id) else {
                continue;
            };
            let url = remote
                .download_url
                .filter(|url| !url.is_empty())
                .unwrap_or_default();
            let descriptor = DownloadFile {
                name: remote.file_name.clone(),
                url: url.clone(),
                size: remote.file_length,
                sha1: remote
                    .hashes
                    .into_iter()
                    .find(|hash| hash.algo == 1)
                    .map_or(String::new(), |hash| hash.value.to_ascii_lowercase()),
            };
            if check_file_metadata(&descriptor, Provider::CurseForge).is_err()
                || descriptor.sha1.len() != 40
            {
                continue;
            }
            let automatic = remote.is_available
                && !url.is_empty()
                && check_files(&descriptor, Provider::CurseForge).is_ok();
            let target = if plain_name(&file.pattern) {
                file.pattern.clone()
            } else {
                remote.file_name
            };
            if crate::storage::validate_portable_name(&target).is_err() {
                continue;
            }
            downloads.push(CheckerDownload {
                file,
                target,
                descriptor,
                automatic,
            });
        }
        Ok(downloads)
    }
}

fn destination(instance: &Path, item: &CheckerDownload) -> Result<PathBuf, String> {
    crate::storage::safe_relative(
        instance,
        &format!("{}/{}", item.file.destination, item.target),
    )
}

/// Download the files CurseForge allows, verifying size and SHA-1. Returns how
/// many were saved; one failure stops and reports it.
pub async fn download_checker_files(
    instance: &Path,
    items: &[CheckerDownload],
    progress: impl Fn(usize, usize, &str),
) -> Result<usize, String> {
    // Already placed files (an earlier attempt) are not downloaded again.
    let automatic: Vec<_> = items
        .iter()
        .filter(|item| {
            item.automatic && !destination(instance, item).is_ok_and(|path| path.is_file())
        })
        .collect();
    for (index, item) in automatic.iter().enumerate() {
        progress(index, automatic.len(), &item.file.display_name);
        let target = destination(instance, item)?;
        network::download_verified(
            network::client(),
            &item.descriptor.url,
            &target,
            Some(&item.descriptor.sha1),
            Some(item.descriptor.size),
        )
        .await
        .map_err(|error| format!("{}: {error}", item.file.display_name))?;
    }
    Ok(automatic.len())
}

/// Move browser downloads found in `folder` (by exact size and SHA-1) into the
/// instance. Returns the display names placed. Unrelated files are untouched.
pub fn adopt_checker_files(
    folder: &Path,
    instance: &Path,
    items: &[CheckerDownload],
) -> Result<Vec<String>, String> {
    use sha1::{Digest, Sha1};
    let wanted: Vec<_> = items
        .iter()
        .filter(|item| !destination(instance, item).is_ok_and(|path| path.is_file()))
        .collect();
    if wanted.is_empty() {
        return Ok(vec![]);
    }
    let mut placed = Vec::new();
    for entry in std::fs::read_dir(folder)
        .map_err(|e| e.to_string())?
        .flatten()
        .take(5_000)
    {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        // Browsers keep partial files as .crdownload/.part; their size differs.
        if !metadata.is_file()
            || !wanted
                .iter()
                .any(|item| item.descriptor.size == metadata.len())
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let hash = hex::encode(Sha1::digest(&bytes));
        let Some(item) = wanted
            .iter()
            .find(|item| item.descriptor.size == metadata.len() && item.descriptor.sha1 == hash)
        else {
            continue;
        };
        let target = destination(instance, item)?;
        if target.is_file() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if std::fs::rename(&path, &target).is_err() {
            std::fs::write(&target, &bytes).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&path);
        }
        placed.push(item.file.display_name.clone());
    }
    Ok(placed)
}

/// Checker files still absent from the instance.
pub fn remaining_checker_files<'a>(
    instance: &Path,
    items: &'a [CheckerDownload],
) -> Vec<&'a CheckerDownload> {
    items
        .iter()
        .filter(|item| !destination(instance, item).is_ok_and(|path| path.is_file()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checker_list_reports_only_absent_files_and_safe_destinations() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        std::fs::create_dir_all(root.path().join("mods")).unwrap();
        std::fs::write(root.path().join("mods/balm-fabric-1.20.1-7.3.38.jar"), b"x").unwrap();
        std::fs::write(
            root.path().join("mods/fabrication-3.6.5+1.20.jar.disabled"),
            b"x",
        )
        .unwrap();
        std::fs::write(
            root.path().join(CONFIG),
            r#"[
              {"displayName":"Balm","pattern":"balm-fabric-1.20.1-7.3.38.jar","url":"https://www.curseforge.com/minecraft/mc-mods/balm-fabric/download/7420614","destination":"mods"},
              {"displayName":"Fabrication","pattern":"fabrication-3.6.5+1.20.jar","url":"https://www.curseforge.com/minecraft/mc-mods/fabrication/download/7051719","destination":"mods"},
              {"displayName":"FTB Teams","pattern":"ftb-teams-fabric-.*\\.jar","url":"https://www.curseforge.com/minecraft/mc-mods/ftb-teams-fabric/download/7499808","destination":"mods"},
              {"displayName":"Stay Clear","pattern":"Stay Clear V1.1 [1.20.1].zip","url":"https://www.curseforge.com/minecraft/texture-packs/stay-clear/download/6612027","destination":"resourcepacks"},
              {"displayName":"Evil","pattern":"x.jar","url":"https://www.curseforge.com/minecraft/mc-mods/x/download/1","destination":"../../"},
              {"displayName":"Elsewhere","pattern":"y.jar","url":"https://example.com/download/2","destination":"mods"}
            ]"#,
        )
        .unwrap();
        let pending = pending_checker_files(root.path()).unwrap();
        let names: Vec<_> = pending.iter().map(|f| f.display_name.as_str()).collect();
        assert_eq!(names, ["FTB Teams", "Stay Clear"]);
        assert_eq!(pending[0].file_id, 7499808);
        assert_eq!(pending[1].destination, "resourcepacks");
        std::fs::write(root.path().join("mods/ftb-teams-fabric-2001.3.2.jar"), b"x").unwrap();
        assert_eq!(
            pending_checker_files(root.path()).unwrap().len(),
            1,
            "regex patterns match"
        );
        assert!(
            pending_checker_files(tempfile::tempdir().unwrap().path())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn browser_downloads_are_adopted_by_hash_even_when_renamed() {
        use sha1::{Digest, Sha1};
        let instance = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let body = b"curseforge-only mod";
        std::fs::write(downloads.path().join("goblintraders (1).jar"), body).unwrap();
        std::fs::write(
            downloads.path().join("unrelated.jar"),
            b"other bytes!!!!!!!!",
        )
        .unwrap();
        let item = CheckerDownload {
            file: CheckerFile {
                display_name: "Goblin Traders".into(),
                pattern: "goblintraders-fabric-1.20.1-1.9.3.jar".into(),
                file_id: 4802504,
                page: String::new(),
                destination: "mods".into(),
            },
            target: "goblintraders-fabric-1.20.1-1.9.3.jar".into(),
            descriptor: DownloadFile {
                name: "goblintraders-fabric-1.20.1-1.9.3.jar".into(),
                url: String::new(),
                size: body.len() as u64,
                sha1: hex::encode(Sha1::digest(body)),
            },
            automatic: false,
        };
        let items = vec![item];
        assert_eq!(remaining_checker_files(instance.path(), &items).len(), 1);
        let placed = adopt_checker_files(downloads.path(), instance.path(), &items).unwrap();
        assert_eq!(placed, ["Goblin Traders"]);
        assert_eq!(
            std::fs::read(
                instance
                    .path()
                    .join("mods/goblintraders-fabric-1.20.1-1.9.3.jar")
            )
            .unwrap(),
            body
        );
        assert!(!downloads.path().join("goblintraders (1).jar").exists());
        assert!(downloads.path().join("unrelated.jar").exists());
        assert!(remaining_checker_files(instance.path(), &items).is_empty());
    }

    /// Live: resolve Better MC's real list on CurseForge (no download).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "Needs NOXMERA_CHECKER_PROBE=<instance with the checker list> and CurseForge access"]
    async fn live_checker_files_resolve_on_curseforge() {
        let directory = PathBuf::from(std::env::var_os("NOXMERA_CHECKER_PROBE").unwrap());
        let root = PathBuf::from(std::env::var_os("NOXMERA_LAUNCH_MATRIX_DIR").unwrap());
        let pending = pending_checker_files(&directory).unwrap();
        let api = CatalogApi::new(&crate::LauncherPaths::new(&root));
        let resolved = api.resolve_checker_files(pending.clone()).await.unwrap();
        let automatic = resolved.iter().filter(|r| r.automatic).count();
        for item in &resolved {
            println!(
                "{:<45} auto={} {} ({} B)",
                item.file.display_name, item.automatic, item.target, item.descriptor.size
            );
        }
        println!(
            "pending {} resolved {} automatic {automatic}",
            pending.len(),
            resolved.len()
        );
        assert_eq!(resolved.len(), pending.len());
    }
}
