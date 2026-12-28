//! The Modrinth catalog, translated to the launcher's own types.
use super::*;
use serde::Deserialize;
#[derive(Deserialize)]
struct Version {
    id: String,
    project_id: String,
    name: String,
    version_number: String,
    version_type: String,
    date_published: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<File>,
    #[serde(default)]
    dependencies: Vec<Dep>,
}
#[derive(Deserialize)]
struct File {
    filename: String,
    url: String,
    size: u64,
    #[serde(default)]
    primary: bool,
    hashes: Hashes,
}
#[derive(Deserialize)]
struct Hashes {
    #[serde(default)]
    sha1: String,
}
#[derive(Deserialize)]
struct Dep {
    version_id: Option<String>,
    project_id: Option<String>,
    dependency_type: String,
}
impl Version {
    fn into_release(self) -> Release {
        let primary = self
            .files
            .into_iter()
            .filter(|file| {
                let n = file.filename.to_ascii_lowercase();
                n.ends_with(".jar") || n.ends_with(".zip") || n.ends_with(".mrpack")
            })
            .max_by_key(|file| file.primary);
        let mut required = vec![];
        let mut incompatible = vec![];
        for dep in self.dependencies {
            let item = Dependency {
                project: dep.project_id,
                version: dep.version_id,
            };
            match dep.dependency_type.as_str() {
                "required" => required.push(item),
                "incompatible" => incompatible.push(item),
                _ => {}
            }
        }
        Release {
            id: self.id,
            project: self.project_id,
            name: short(
                if self.version_number.is_empty() {
                    &self.name
                } else {
                    &self.version_number
                },
                160,
            ),
            channel: self.version_type,
            published: self.date_published,
            game_versions: self.game_versions,
            loaders: self.loaders,
            file: primary.map(|file| DownloadFile {
                name: file.filename,
                url: file.url,
                sha1: file.hashes.sha1,
                size: file.size,
            }),
            required,
            incompatible,
        }
    }
}
impl CatalogApi {
    pub(super) async fn mr_categories(&self, kind: BrowseType) -> Result<Vec<Category>, String> {
        #[derive(Deserialize)]
        struct Tag {
            name: String,
            project_type: String,
            #[serde(default)]
            header: String,
        }
        let tags: Vec<Tag> = network::json(
            network::client()
                .get(format!("{}/tag/category", self.modrinth))
                .timeout(std::time::Duration::from_secs(30)),
        )
        .await?;
        Ok(tags
            .into_iter()
            .filter(|tag| tag.project_type == kind.id())
            .filter(|tag| !tag.name.is_empty() && tag.name.len() <= 96)
            .map(|tag| Category {
                label: tag.name.replace('-', " "),
                id: tag.name,
                group: (!tag.header.is_empty() && tag.header.len() <= 64).then_some(tag.header),
            })
            .collect())
    }
    pub(super) async fn mr_project(&self, id: &str) -> Result<Project, String> {
        #[derive(Deserialize)]
        struct Meta {
            title: String,
            description: String,
            icon_url: Option<String>,
            #[serde(default)]
            project_type: String,
        }
        let meta: Meta = network::json(
            network::client()
                .get(format!("{}/project/{id}", self.modrinth))
                .timeout(std::time::Duration::from_secs(30)),
        )
        .await?;
        Ok(Project {
            id: id.into(),
            title: short(&meta.title, 160),
            summary: short(&meta.description, 512),
            author: String::new(),
            icon: meta.icon_url,
            url: format!(
                "https://modrinth.com/{}/{id}",
                match meta.project_type.as_str() {
                    "resourcepack" => "resourcepack",
                    "shader" => "shader",
                    "datapack" => "datapack",
                    "modpack" => "modpack",
                    _ => "mod",
                }
            ),
            ..Default::default()
        })
    }

    pub(super) async fn mr_search(
        &self,
        compatibility: &Compatibility,
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        self.mr_browse_search(
            compatibility.kind.project_type(),
            Some(&BrowseCompatibility::from_instance_filter(compatibility)),
            &[],
            None,
            query,
            offset,
            sort,
        )
        .await
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn mr_browse_search(
        &self,
        project_type: &str,
        compatibility: Option<&BrowseCompatibility>,
        categories: &[CategoryTerm],
        environment: Option<Environment>,
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        let mut facets = vec![vec![format!("project_type:{project_type}")]];
        match environment {
            Some(Environment::Client) => {
                facets.push(vec!["client_side!=unsupported".into()]);
                facets.push(vec!["server_side!=required".into()]);
            }
            Some(Environment::Server) => facets.push(vec!["server_side!=unsupported".into()]),
            None => {}
        }
        if let Some(compatibility) = compatibility {
            if let Some(minecraft) = &compatibility.minecraft {
                facets.push(vec![format!("versions:{minecraft}")]);
            }
            if let Some(loader) = &compatibility.loader {
                facets.push(vec![format!("categories:{loader}")]);
            }
        }
        // Separate facet groups are ANDed: every included category must match and
        // `!=` removes projects carrying an excluded one.
        for term in categories {
            let operator = if term.exclude { "!=" } else { ":" };
            facets.push(vec![format!("categories{operator}{}", term.id)]);
        }
        let page: crate::catalog::SearchPage = network::json(
            network::client()
                .get(format!("{}/search", self.modrinth))
                .timeout(std::time::Duration::from_secs(30))
                .query(&[
                    ("query", query.trim().to_owned()),
                    (
                        "facets",
                        serde_json::to_string(&facets).map_err(|e| e.to_string())?,
                    ),
                    ("offset", offset.to_string()),
                    ("limit", PAGE_SIZE.to_string()),
                    ("index", sort.id().into()),
                ]),
        )
        .await?;
        if page.hits.len() > PAGE_SIZE {
            return Err("El catálogo excedió la página solicitada".into());
        }
        Ok(SearchPage {
            total: page.total_hits,
            projects: page
                .hits
                .into_iter()
                .map(|project| Project {
                    id: project.project_id.clone(),
                    title: short(&project.title, 160),
                    summary: short(&project.description, 512),
                    author: short(&project.author, 160),
                    icon: project.icon_url,
                    url: format!(
                        "https://modrinth.com/{}/{}",
                        project_type, project.project_id
                    ),
                    downloads: project.downloads,
                    updated: short(&project.date_modified, 40),
                    loaders: LOADERS
                        .iter()
                        .filter(|loader| project.categories.iter().any(|c| c == *loader))
                        .map(|loader| (*loader).to_owned())
                        .collect(),
                    gallery: project
                        .gallery
                        .into_iter()
                        .filter(|url| url.starts_with("https://cdn.modrinth.com/"))
                        .take(MAX_GALLERY)
                        .collect(),
                })
                .collect(),
        })
    }
    pub(super) async fn mr_changelog(&self, version: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Meta {
            #[serde(default)]
            changelog: Option<String>,
        }
        let meta: Meta = network::json(
            network::client()
                .get(format!("{}/version/{version}", self.modrinth))
                .timeout(std::time::Duration::from_secs(30)),
        )
        .await?;
        Ok(meta.changelog.unwrap_or_default())
    }
    pub(super) async fn mr_body(&self, project: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Body {
            body: String,
        }
        let body: Body = network::json(
            network::client()
                .get(format!("{}/project/{project}", self.modrinth))
                .timeout(std::time::Duration::from_secs(30)),
        )
        .await?;
        Ok(body.body)
    }
    pub(super) async fn mr_versions(
        &self,
        project: &str,
        compatibility: &Compatibility,
    ) -> Result<Vec<Release>, String> {
        self.mr_browse_versions(
            project,
            Some(&BrowseCompatibility::from_instance_filter(compatibility)),
        )
        .await
    }
    pub(super) async fn mr_browse_versions(
        &self,
        project: &str,
        compatibility: Option<&BrowseCompatibility>,
    ) -> Result<Vec<Release>, String> {
        let mut params = vec![("include_changelog", "false".into())];
        if let Some(compatibility) = compatibility {
            if let Some(minecraft) = &compatibility.minecraft {
                params.push((
                    "game_versions",
                    serde_json::to_string(&[minecraft]).map_err(|e| e.to_string())?,
                ));
            }
            if let Some(loader) = &compatibility.loader {
                params.push((
                    "loaders",
                    serde_json::to_string(&[loader]).map_err(|e| e.to_string())?,
                ));
            }
        }
        // Popular projects have multi-megabyte version histories, even when
        // include_changelog=false is requested. Keep a dedicated bounded budget.
        let bytes = network::response_bytes(
            network::client()
                .get(format!("{}/project/{project}/version", self.modrinth))
                .timeout(std::time::Duration::from_secs(30))
                .query(&params),
            16 * 1024 * 1024,
        )
        .await?;
        let versions: Vec<Version> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        Ok(versions.into_iter().map(Version::into_release).collect())
    }
    pub(super) async fn mr_version(&self, id: &str) -> Result<Release, String> {
        let version: Version = network::json(
            network::client()
                .get(format!("{}/version/{id}", self.modrinth))
                .timeout(std::time::Duration::from_secs(30)),
        )
        .await?;
        Ok(version.into_release())
    }
}
