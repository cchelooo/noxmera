//! The mods a catalog modpack version brings, for its page: read from the pack's
//! own index (`modrinth.index.json` or CurseForge's `manifest.json`) with byte
//! ranges, then named with one batched request per page of projects.
use super::*;
use futures::{StreamExt, stream};
use serde::Deserialize;
use std::collections::HashMap;
mod remote_zip;

/// Rows listed at most; a larger pack says how many were left out.
pub const MAX_PACK_MODS: usize = 2_000;
/// Projects named per request (Modrinth bodies are large; CurseForge allows 50).
const MR_BATCH: usize = 40;
const CF_BATCH: usize = 50;
const BATCH_BYTES: usize = 8 * 1024 * 1024;
/// Batches requested at once (a 300-mod CurseForge pack: ~8 s one by one, ~2 s so).
const PARALLEL_BATCHES: usize = 4;

/// Where a mod runs, as the pack (or else the project) declares it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModSide {
    #[default]
    Unknown,
    Both,
    Client,
    Server,
}
impl ModSide {
    fn from_support(client: &str, server: &str) -> Self {
        let runs = |value: &str| matches!(value, "required" | "optional");
        match (runs(client), runs(server)) {
            (true, true) => Self::Both,
            (true, false) if server == "unsupported" => Self::Client,
            (false, true) if client == "unsupported" => Self::Server,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackMod {
    /// The provider's project ID, when the file comes from its catalog.
    pub project: Option<String>,
    pub title: String,
    /// Empty when the provider does not name one (Modrinth's batch does not).
    pub author: String,
    /// Icon URL on the provider's CDN.
    pub icon: Option<String>,
    pub side: ModSide,
    /// Installed only when optional files are included.
    pub optional: bool,
    /// A JAR inside the pack itself (overrides), not a catalog download.
    pub bundled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PackMods {
    pub mods: Vec<PackMod>,
    /// Mods beyond [`MAX_PACK_MODS`], not listed.
    pub omitted: usize,
}

#[derive(Deserialize)]
struct MrIndex {
    files: Vec<MrFile>,
}
#[derive(Deserialize)]
struct MrFile {
    path: String,
    #[serde(default)]
    downloads: Vec<String>,
    env: Option<MrEnv>,
}
#[derive(Deserialize)]
struct MrEnv {
    #[serde(default)]
    client: String,
    #[serde(default)]
    server: String,
}
/// What the pack page uses of a Modrinth project.
#[derive(Deserialize)]
struct MrListed {
    id: String,
    title: String,
    icon_url: Option<String>,
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    server_side: String,
}
#[derive(Deserialize)]
struct CfManifest {
    #[serde(default)]
    files: Vec<CfFile>,
    #[serde(default = "overrides")]
    overrides: String,
}
fn overrides() -> String {
    "overrides".into()
}
#[derive(Deserialize)]
struct CfFile {
    #[serde(rename = "projectID")]
    project: u32,
    #[serde(default = "yes")]
    required: bool,
}
fn yes() -> bool {
    true
}

/// "mods/sodium.jar" → "sodium"; a readable name for a file with no project.
fn file_title(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name
        .strip_suffix(".jar")
        .or_else(|| name.strip_suffix(".JAR"))
        .unwrap_or(name);
    short(name, 160)
}

/// The Modrinth project of a CDN download (`/data/<project>/versions/…`).
fn modrinth_project(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    if url.host_str() != Some("cdn.modrinth.com") {
        return None;
    }
    let mut segments = url.path_segments()?;
    (segments.next()? == "data")
        .then(|| segments.next())
        .flatten()
        .filter(|id| validate_id(id).is_ok())
        .map(str::to_owned)
}

/// A JAR directly inside `mods/` (subfolders are not loaded by the game).
fn mods_jar(path: &str) -> bool {
    path.strip_prefix("mods/").is_some_and(|file| {
        !file.is_empty() && !file.contains('/') && file.to_ascii_lowercase().ends_with(".jar")
    })
}

/// A mods JAR inside one of `roots` (the pack's overrides folders).
fn bundled_jar(name: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        name.strip_prefix(root.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(mods_jar)
    })
}

fn sort_and_bound(mut mods: Vec<PackMod>) -> PackMods {
    mods.sort_by_cached_key(|row| (row.title.to_lowercase(), row.bundled));
    let omitted = mods.len().saturating_sub(MAX_PACK_MODS);
    mods.truncate(MAX_PACK_MODS);
    PackMods { mods, omitted }
}

impl CatalogApi {
    /// The mods of a modpack release, sorted by name.
    pub async fn pack_mods(
        &self,
        provider: Provider,
        release: &Release,
    ) -> Result<PackMods, String> {
        let file = release
            .file
            .as_ref()
            .ok_or("El autor no permite descargar este modpack desde el launcher")?;
        check_files(file, provider)?;
        let source = remote_zip::Source::Http {
            url: file.url.clone(),
            size: file.size,
            whole: None,
            resolved: false,
        };
        self.pack_mods_from(provider, source).await
    }

    async fn pack_mods_from(
        &self,
        provider: Provider,
        mut source: remote_zip::Source,
    ) -> Result<PackMods, String> {
        match provider {
            Provider::Modrinth => {
                let (index, names) = remote_zip::read(&mut source, "modrinth.index.json").await?;
                drop(source);
                let index: MrIndex = serde_json::from_slice(&index)
                    .map_err(|_| "modrinth.index.json no es válido".to_owned())?;
                self.mr_pack_mods(index, &names).await
            }
            Provider::CurseForge => {
                let (manifest, names) = remote_zip::read(&mut source, "manifest.json").await?;
                drop(source);
                let manifest: CfManifest = serde_json::from_slice(&manifest)
                    .map_err(|_| "manifest.json no es válido".to_owned())?;
                self.cf_pack_mods(manifest, &names).await
            }
        }
    }

    /// Up to [`MR_BATCH`] projects by ID, in one request.
    async fn mr_pack_projects(&self, batch: &[String]) -> Result<Vec<MrListed>, String> {
        let bytes = network::response_bytes(
            network::client()
                .get(format!("{}/projects", self.modrinth))
                .query(&[(
                    "ids",
                    serde_json::to_string(batch).map_err(|e| e.to_string())?,
                )])
                .timeout(std::time::Duration::from_secs(30)),
            BATCH_BYTES,
        )
        .await?;
        let listed: Vec<MrListed> =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        Ok(listed
            .into_iter()
            .filter(|project| batch.contains(&project.id))
            .collect())
    }

    async fn mr_pack_mods(&self, index: MrIndex, names: &[String]) -> Result<PackMods, String> {
        let mut mods = Vec::new();
        for file in index.files {
            if !mods_jar(&file.path) {
                continue; // Resource packs, shaders and configs are not mods.
            }
            let (side, optional) = file.env.as_ref().map_or((ModSide::Unknown, false), |env| {
                (
                    ModSide::from_support(&env.client, &env.server),
                    env.client == "optional",
                )
            });
            mods.push(PackMod {
                project: file.downloads.iter().find_map(|url| modrinth_project(url)),
                title: file_title(&file.path),
                side,
                optional,
                ..Default::default()
            });
        }
        let roots = ["overrides".to_owned(), "client-overrides".to_owned()];
        mods.extend(
            names
                .iter()
                .filter(|name| bundled_jar(name, &roots))
                .map(|name| PackMod {
                    title: file_title(name),
                    bundled: true,
                    ..Default::default()
                }),
        );
        let bounded = sort_and_bound(mods);
        let mut ids: Vec<String> = bounded
            .mods
            .iter()
            .filter_map(|row| row.project.clone())
            .collect();
        ids.sort();
        ids.dedup();
        let mut found: HashMap<String, MrListed> = HashMap::new();
        // Owned batches and a shared-cache clone keep the future sendable.
        let mut batches = stream::iter(ids.chunks(MR_BATCH).map(<[String]>::to_vec))
            .map(|batch| {
                let api = self.clone();
                async move { api.mr_pack_projects(&batch).await }
            })
            .buffered(PARALLEL_BATCHES);
        while let Some(listed) = batches.next().await {
            found.extend(
                listed?
                    .into_iter()
                    .map(|project| (project.id.clone(), project)),
            );
        }
        drop(batches);
        let mut bounded = bounded;
        for row in &mut bounded.mods {
            let Some(project) = row.project.as_ref().and_then(|id| found.get(id)) else {
                continue;
            };
            row.title = short(&project.title, 160);
            row.icon = project.icon_url.clone();
            if row.side == ModSide::Unknown {
                row.side = ModSide::from_support(&project.client_side, &project.server_side);
            }
        }
        Ok(sort_and_bound(bounded.mods).with_omitted(bounded.omitted))
    }

    async fn cf_pack_mods(
        &self,
        manifest: CfManifest,
        names: &[String],
    ) -> Result<PackMods, String> {
        if manifest.files.len() > 10_000 {
            return Err("Formato de manifiesto CurseForge no compatible".into());
        }
        let mut ids: Vec<u32> = manifest
            .files
            .iter()
            .map(|file| file.project)
            .filter(|id| *id > 0)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        // Each batch takes about a second through the Global proxy: a few at once
        // (well below its 300 requests a minute) instead of one after another.
        let mut found = HashMap::new();
        let mut batches = stream::iter(ids.chunks(CF_BATCH).map(<[u32]>::to_vec))
            .map(|batch| {
                let api = self.clone();
                async move { api.cf_pack_projects(&batch, BATCH_BYTES).await }
            })
            .buffered(PARALLEL_BATCHES);
        while let Some(batch) = batches.next().await {
            found.extend(batch?);
        }
        drop(batches);
        let mut mods: Vec<PackMod> = manifest
            .files
            .iter()
            .filter_map(|file| {
                let project = found.get(&file.project);
                // Resource packs, shaders and worlds come in the manifest too.
                if project.is_some_and(|project| project.class != 6) {
                    return None;
                }
                Some(PackMod {
                    project: Some(file.project.to_string()),
                    title: project.map_or_else(|| file.project.to_string(), |p| p.title.clone()),
                    author: project.map(|p| p.author.clone()).unwrap_or_default(),
                    icon: project.and_then(|p| p.icon.clone()),
                    optional: !file.required,
                    ..Default::default()
                })
            })
            .collect();
        let root = [manifest.overrides];
        mods.extend(
            names
                .iter()
                .filter(|name| bundled_jar(name, &root))
                .map(|name| PackMod {
                    title: file_title(name),
                    bundled: true,
                    ..Default::default()
                }),
        );
        Ok(sort_and_bound(mods))
    }
}

impl PackMods {
    fn with_omitted(mut self, earlier: usize) -> Self {
        self.omitted += earlier;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mod_catalog::tests::Server;
    use serde_json::json;

    #[test]
    fn sides_projects_and_bundled_jars_read_from_the_pack() {
        assert_eq!(
            ModSide::from_support("required", "unsupported"),
            ModSide::Client
        );
        assert_eq!(
            ModSide::from_support("unsupported", "required"),
            ModSide::Server
        );
        assert_eq!(ModSide::from_support("optional", "required"), ModSide::Both);
        assert_eq!(
            ModSide::from_support("unknown", "unknown"),
            ModSide::Unknown
        );
        assert_eq!(
            modrinth_project("https://cdn.modrinth.com/data/AANobbMI/versions/x/sodium.jar"),
            Some("AANobbMI".into())
        );
        assert_eq!(
            modrinth_project("https://github.com/data/AANobbMI/versions/x/a.jar"),
            None
        );
        let roots = ["overrides".to_owned()];
        assert!(bundled_jar("overrides/mods/extra.jar", &roots));
        assert!(!bundled_jar("overrides/mods/sub/extra.jar", &roots));
        assert!(!bundled_jar("overrides/config/extra.jar", &roots));
        assert!(!bundled_jar("server-overrides/mods/extra.jar", &roots));
        assert_eq!(file_title("mods/Sodium-0.6.jar"), "Sodium-0.6");
    }

    #[tokio::test]
    async fn modrinth_pack_lists_its_mods_with_names_icons_and_sides() {
        let server = Server::new(HashMap::from([(
            "/projects".into(),
            json!([
                {"id": "AANobbMI", "title": "Sodium", "icon_url": "https://cdn.modrinth.com/i.png",
                 "client_side": "required", "server_side": "unsupported"},
                {"id": "P7dR8mSH", "title": "Fabric API", "icon_url": null,
                 "client_side": "required", "server_side": "required"},
                {"id": "unasked", "title": "Not in the pack"}
            ]),
        )]));
        let index = json!({
            "files": [
                {"path": "mods/sodium.jar", "downloads": ["https://cdn.modrinth.com/data/AANobbMI/versions/a/sodium.jar"],
                 "env": {"client": "required", "server": "unsupported"}},
                {"path": "mods/fabric-api.jar", "downloads": ["https://cdn.modrinth.com/data/P7dR8mSH/versions/b/fabric-api.jar"]},
                {"path": "mods/zoom.jar", "downloads": ["https://example.com/zoom.jar"],
                 "env": {"client": "optional", "server": "unsupported"}},
                {"path": "resourcepacks/pack.zip", "downloads": ["https://cdn.modrinth.com/data/RRRRRRRR/versions/c/pack.zip"]}
            ]
        })
        .to_string();
        let bytes = remote_zip::tests::archive(
            &[
                ("modrinth.index.json", index.as_bytes()),
                ("overrides/mods/Bundled.jar", b"jar"),
                ("server-overrides/mods/server.jar", b"jar"),
            ],
            0,
            false,
        );
        let listed = server
            .api()
            .pack_mods_from(
                Provider::Modrinth,
                remote_zip::Source::Memory { bytes, read: 0 },
            )
            .await
            .unwrap();
        assert_eq!(listed.omitted, 0);
        let titles: Vec<_> = listed.mods.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["Bundled", "Fabric API", "Sodium", "zoom"]);
        let sodium = &listed.mods[2];
        assert_eq!(sodium.side, ModSide::Client);
        assert_eq!(
            sodium.icon.as_deref(),
            Some("https://cdn.modrinth.com/i.png")
        );
        assert_eq!(listed.mods[1].side, ModSide::Both, "from the project");
        assert!(listed.mods[3].optional && listed.mods[3].project.is_none());
        assert!(listed.mods[0].bundled);
        // One request names every project of the pack.
        let query = server.query("/projects");
        let ids: Vec<String> = serde_json::from_str(&query["ids"]).unwrap();
        assert_eq!(ids, ["AANobbMI", "P7dR8mSH"]);
    }

    #[tokio::test]
    async fn curseforge_pack_lists_mods_with_authors_and_skips_other_classes() {
        let server = Server::new(HashMap::from([(
            "/mods".into(),
            json!({"data": [
                {"id": 238222, "name": "Just Enough Items", "classId": 6,
                 "logo": {"thumbnailUrl": "https://media.forgecdn.net/jei.png"},
                 "authors": [{"name": "mezz"}]},
                {"id": 999, "name": "Faithful", "classId": 12, "authors": []}
            ]}),
        )]));
        let manifest = json!({
            "manifestType": "minecraftModpack", "manifestVersion": 1, "overrides": "extras",
            "files": [
                {"projectID": 238222, "fileID": 1, "required": true},
                {"projectID": 999, "fileID": 2, "required": true},
                {"projectID": 31337, "fileID": 3, "required": false}
            ]
        })
        .to_string();
        let bytes = remote_zip::tests::archive(
            &[
                ("manifest.json", manifest.as_bytes()),
                ("extras/mods/local.jar", b"jar"),
                ("overrides/mods/ignored.jar", b"jar"),
            ],
            0,
            false,
        );
        let listed = server
            .api()
            .pack_mods_from(
                Provider::CurseForge,
                remote_zip::Source::Memory { bytes, read: 0 },
            )
            .await
            .unwrap();
        let titles: Vec<_> = listed.mods.iter().map(|m| m.title.as_str()).collect();
        // A project CurseForge did not return keeps its ID as the name.
        assert_eq!(titles, ["31337", "Just Enough Items", "local"]);
        assert_eq!(listed.mods[1].author, "mezz");
        assert_eq!(
            listed.mods[1].icon.as_deref(),
            Some("https://media.forgecdn.net/jei.png")
        );
        assert!(listed.mods[0].optional);
        assert!(listed.mods[2].bundled);
    }

    #[tokio::test]
    #[ignore = "Reads the newest .mrpack index of Fabulously Optimized (small, read whole) and Cobbleverse (over 200 MB, byte ranges) from Modrinth"]
    async fn live_modrinth_packs_list_their_mods() {
        let root = tempfile::tempdir().unwrap();
        let api = CatalogApi::new(&LauncherPaths::new(root.path()));
        for (project, expected) in [("1KVo5zza", "Sodium"), ("Jkb29YJU", "Cobblemon")] {
            let details = api
                .browse_filtered_details(Provider::Modrinth, BrowseType::Modpack, project, None)
                .await
                .unwrap();
            let release = details
                .versions
                .iter()
                .find(|release| release.file.is_some())
                .unwrap();
            let started = std::time::Instant::now();
            let listed = api.pack_mods(Provider::Modrinth, release).await.unwrap();
            let found = listed.mods.iter().find(|m| m.title == expected).unwrap();
            assert!(found.project.is_some() && found.icon.is_some());
            println!(
                "{project} {} ({} MB): {} mods in {:?}, e.g. {:?}",
                release.name,
                release.file.as_ref().unwrap().size / 1_000_000,
                listed.mods.len(),
                started.elapsed(),
                listed
                    .mods
                    .iter()
                    .take(4)
                    .map(|m| &m.title)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[tokio::test]
    #[ignore = "Uses the existing Minecraft login for the Noxmera CurseForge proxy; reads a CurseForge modpack's manifest with byte ranges; requires NOXMERA_CF_SERVICE_PROFILE"]
    async fn live_curseforge_pack_lists_its_mods() {
        let profile = std::env::var_os("NOXMERA_CF_SERVICE_PROFILE")
            .expect("Set NOXMERA_CF_SERVICE_PROFILE to the existing launcher data root");
        let api = CatalogApi::fixture_service(&LauncherPaths::new(profile));
        let page = api
            .browse_filtered_search(
                Provider::CurseForge,
                BrowseFilter {
                    kind: BrowseType::Modpack,
                    compatibility: None,
                    categories: &[],
                    environment: None,
                },
                "Better MC",
                0,
                SortOrder::Relevance,
            )
            .await
            .unwrap();
        let project = &page.projects[0];
        let details = api
            .browse_filtered_details(Provider::CurseForge, BrowseType::Modpack, &project.id, None)
            .await
            .unwrap();
        let release = details
            .versions
            .iter()
            .find(|release| release.file.is_some())
            .unwrap();
        let listed = api.pack_mods(Provider::CurseForge, release).await.unwrap();
        assert!(
            listed
                .mods
                .iter()
                .any(|m| !m.author.is_empty() && m.icon.is_some())
        );
        println!(
            "{} {}: {} mods, e.g. {:?}",
            project.title,
            release.name,
            listed.mods.len(),
            listed
                .mods
                .iter()
                .take(4)
                .map(|m| &m.title)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn large_packs_are_bounded() {
        let mods = (0..MAX_PACK_MODS + 5)
            .map(|i| PackMod {
                title: format!("m{i:05}"),
                ..Default::default()
            })
            .collect();
        let bounded = sort_and_bound(mods);
        assert_eq!(bounded.mods.len(), MAX_PACK_MODS);
        assert_eq!(bounded.omitted, 5);
        assert_eq!(bounded.with_omitted(2).omitted, 7);
    }
}
