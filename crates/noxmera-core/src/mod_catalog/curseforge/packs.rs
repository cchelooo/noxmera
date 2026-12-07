//! Resolve exact manifest IDs through the official API, including restricted files.
use super::*;
use std::collections::{HashMap, HashSet};

pub(in crate::mod_catalog) struct PackEntry {
    pub descriptor: DownloadFile,
    pub kind: crate::content::ContentKind,
    pub page: String,
    pub automatic: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackProject {
    id: u32,
    game_id: u32,
    class_id: u32,
    #[serde(default)]
    links: Links,
}

/// What a modpack page names of one manifest project.
pub(in crate::mod_catalog) struct PackProjectInfo {
    pub title: String,
    pub author: String,
    pub icon: Option<String>,
    pub class: u32,
}

impl CatalogApi {
    /// Names, first authors, logos and classes of up to 50 projects (one request,
    /// allowed by the Global proxy); projects CurseForge does not return are absent.
    pub(in crate::mod_catalog) async fn cf_pack_projects(
        &self,
        ids: &[u32],
        limit: usize,
    ) -> Result<HashMap<u32, PackProjectInfo>, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Listed {
            id: u32,
            name: String,
            #[serde(default)]
            class_id: u32,
            logo: Option<Logo>,
            #[serde(default)]
            authors: Vec<Author>,
        }
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let bytes = network::response_bytes(
            self.cf_request_method(reqwest::Method::POST, "/mods")
                .await?
                .json(&serde_json::json!({"modIds": ids})),
            limit,
        )
        .await?;
        let page: Data<Vec<Listed>> =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        Ok(page
            .data
            .into_iter()
            .filter(|project| ids.contains(&project.id))
            .map(|project| {
                let info = PackProjectInfo {
                    title: short(&project.name, 160),
                    author: project
                        .authors
                        .into_iter()
                        .next()
                        .map(|author| short(&author.name, 80))
                        .unwrap_or_default(),
                    icon: project.logo.map(|logo| logo.thumbnail_url),
                    class: project.class_id,
                };
                (project.id, info)
            })
            .collect())
    }

    pub(in crate::mod_catalog) async fn cf_pack_files(
        &self,
        references: &[(u32, u32)],
        control: &DownloadControl,
    ) -> Result<Vec<PackEntry>, String> {
        let mut projects = HashMap::new();
        let mut files = HashMap::new();
        // Small batches keep metadata bounded even for large packs; no per-mod requests.
        let ids: Vec<_> = references
            .iter()
            .map(|(project, _)| *project)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for ids in ids.chunks(50) {
            let request = network::json::<Data<Vec<PackProject>>>(
                self.cf_request_method(reqwest::Method::POST, "/mods")
                    .await?
                    .json(&serde_json::json!({"modIds": ids})),
            );
            let page = tokio::select! {
                biased;
                _ = control.cancelled() => return Err(DOWNLOAD_ABORTED.into()),
                page = request => page?,
            };
            if page.data.len() != ids.len() {
                return Err("Faltan proyectos del manifiesto CurseForge".into());
            }
            for project in page.data {
                if project.game_id != 432
                    || !ids.contains(&project.id)
                    || projects.insert(project.id, project).is_some()
                {
                    return Err(
                        "CurseForge devolvió un proyecto que no corresponde al manifiesto".into(),
                    );
                }
            }
        }
        for ids in references.chunks(50) {
            let file_ids: Vec<_> = ids.iter().map(|(_, file)| *file).collect();
            let request = network::json::<Data<Vec<File>>>(
                self.cf_request_method(reqwest::Method::POST, "/mods/files")
                    .await?
                    .json(&serde_json::json!({"fileIds": file_ids})),
            );
            let page = tokio::select! {
                biased;
                _ = control.cancelled() => return Err(DOWNLOAD_ABORTED.into()),
                page = request => page?,
            };
            if page.data.len() != ids.len() {
                return Err("Faltan archivos del manifiesto CurseForge".into());
            }
            for file in page.data {
                if !ids.contains(&(file.mod_id, file.id)) || files.insert(file.id, file).is_some() {
                    return Err(
                        "CurseForge devolvió un archivo que no corresponde al manifiesto".into(),
                    );
                }
            }
        }
        let mut entries = Vec::with_capacity(references.len());
        for (project, id) in references {
            control.check()?;
            let project = projects
                .get(project)
                .ok_or("Falta un proyecto CurseForge")?;
            let file = files.remove(id).ok_or("Falta un archivo CurseForge")?;
            let kind = match project.class_id {
                6 => crate::content::ContentKind::Mod,
                // Other classes are discovered rather than inferred from the filename.
                class if class == self.cf_class("resourcepack").await? => {
                    crate::content::ContentKind::ResourcePack
                }
                class if class == self.cf_class("shader").await? => {
                    crate::content::ContentKind::Shader
                }
                class if class == self.cf_class("datapack").await? => {
                    crate::content::ContentKind::DataPack
                }
                _ => return Err("El manifiesto contiene un tipo de contenido no compatible".into()),
            };
            let automatic = file.is_available
                && file
                    .download_url
                    .as_ref()
                    .is_some_and(|url| !url.is_empty());
            let descriptor = DownloadFile {
                name: file.file_name,
                url: file
                    .download_url
                    .filter(|url| !url.is_empty())
                    .unwrap_or_default(),
                size: file.file_length,
                sha1: file
                    .hashes
                    .into_iter()
                    .find(|hash| hash.algo == 1)
                    .map_or(String::new(), |hash| hash.value),
            };
            if automatic {
                check_files(&descriptor, Provider::CurseForge)?;
            } else {
                check_file_metadata(&descriptor, Provider::CurseForge)?;
            }
            if !kind.accepts(&descriptor.name) || descriptor.name.ends_with(".disabled") {
                return Err("El archivo CurseForge no corresponde a su tipo de contenido".into());
            }
            let base = project
                .links
                .website_url
                .as_deref()
                .filter(|url| safe_project_link(url))
                .ok_or("CurseForge no devolvió la página del proyecto")?;
            let mut page = reqwest::Url::parse(base).map_err(|_| "Página CurseForge inválida")?;
            // "/download/<id>" starts the browser download by itself (after the
            // site countdown); "/files/<id>/download" only shows the file page.
            let path = format!("{}/download/{id}", page.path().trim_end_matches('/'));
            page.set_path(&path);
            page.set_query(None);
            page.set_fragment(None);
            entries.push(PackEntry {
                descriptor,
                kind,
                page: page.into(),
                automatic,
            });
        }
        Ok(entries)
    }
}
