//! The CurseForge catalog, translated to the launcher's own types.
use super::*;
use serde::Deserialize;
mod packs;
#[derive(Deserialize)]
struct Data<T> {
    data: T,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    data: Vec<T>,
    pagination: Pagination,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    total_count: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mod {
    id: u32,
    name: String,
    summary: String,
    logo: Option<Logo>,
    authors: Vec<Author>,
    #[serde(default)]
    links: Links,
    #[serde(default)]
    download_count: f64,
    #[serde(default)]
    date_modified: String,
    #[serde(default)]
    latest_files_indexes: Vec<FileIndex>,
    #[serde(default)]
    screenshots: Vec<Screenshot>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileIndex {
    #[serde(default)]
    mod_loader: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Screenshot {
    #[serde(default)]
    thumbnail_url: String,
}
impl Mod {
    /// Loaders in [`LOADERS`] order, from the latest files' loader types.
    fn loaders(&self) -> Vec<String> {
        let types: Vec<u32> = self
            .latest_files_indexes
            .iter()
            .filter_map(|index| index.mod_loader)
            .collect();
        LOADERS
            .iter()
            .filter(|name| types.contains(&loader(name)))
            .map(|name| (*name).to_owned())
            .collect()
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Logo {
    #[serde(default)]
    thumbnail_url: String,
    #[serde(default)]
    url: String,
}
impl Logo {
    /// Some logos (animated WebP ones among them) come without a thumbnail;
    /// Prism then shows the full logo, and so do we.
    fn icon(self) -> Option<String> {
        [self.thumbnail_url, self.url]
            .into_iter()
            .find(|url| !url.is_empty())
    }
}
#[derive(Deserialize)]
struct Author {
    name: String,
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Links {
    website_url: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    id: u32,
    mod_id: u32,
    display_name: String,
    file_name: String,
    file_date: String,
    file_length: u64,
    download_url: Option<String>,
    game_versions: Vec<String>,
    hashes: Vec<Hash>,
    release_type: u32,
    #[serde(default)]
    dependencies: Vec<Dep>,
    #[serde(default = "yes")]
    is_available: bool,
}
fn yes() -> bool {
    true
}
#[derive(Deserialize)]
struct Hash {
    algo: u32,
    value: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dep {
    mod_id: u32,
    relation_type: u32,
}
fn loader(loader: &str) -> u32 {
    match loader {
        "forge" => 1,
        "fabric" => 4,
        "quilt" => 5,
        "neoforge" => 6,
        _ => 0,
    }
}
impl File {
    fn into_release(self) -> Release {
        let mut required = vec![];
        let mut incompatible = vec![];
        for dep in self.dependencies {
            let item = Dependency {
                project: Some(dep.mod_id.to_string()),
                version: None,
            };
            match dep.relation_type {
                3 => required.push(item),
                5 => incompatible.push(item),
                _ => {}
            }
        }
        let loaders = self
            .game_versions
            .iter()
            .map(|version| version.to_lowercase())
            .filter(|version| matches!(version.as_str(), "forge" | "fabric" | "quilt" | "neoforge"))
            .collect();
        let file = if self.is_available {
            self.download_url.map(|url| DownloadFile {
                name: self.file_name,
                url,
                size: self.file_length,
                sha1: self
                    .hashes
                    .into_iter()
                    .find(|hash| hash.algo == 1)
                    .map_or(String::new(), |hash| hash.value),
            })
        } else {
            None
        };
        Release {
            id: self.id.to_string(),
            project: self.mod_id.to_string(),
            name: short(&self.display_name, 160),
            channel: match self.release_type {
                1 => "release",
                2 => "beta",
                _ => "alpha",
            }
            .into(),
            published: self.file_date,
            game_versions: self.game_versions,
            loaders,
            file,
            required,
            incompatible,
        }
    }
}
impl CatalogApi {
    pub(super) async fn cf_categories(&self, kind: BrowseType) -> Result<Vec<Category>, String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Tag {
            id: u32,
            name: String,
            class_id: Option<u32>,
            #[serde(default)]
            is_class: bool,
        }
        let class = self.cf_class(kind.id()).await?;
        let tags: Data<Vec<Tag>> = network::json(
            self.cf_request("/categories")
                .await?
                .query(&[("gameId", "432".to_owned()), ("classId", class.to_string())]),
        )
        .await?;
        Ok(tags
            .data
            .into_iter()
            .filter(|tag| !tag.is_class && tag.id != 0 && tag.class_id == Some(class))
            .map(|tag| Category {
                id: tag.id.to_string(),
                label: short(&tag.name, 96),
                group: None,
            })
            .collect())
    }
    pub(super) async fn cf_project(&self, id: &str) -> Result<Project, String> {
        let id = numeric_id(id)?;
        let data: Data<Mod> = network::json(self.cf_request(&format!("/mods/{id}")).await?).await?;
        let meta = data.data;
        Ok(Project {
            id: id.to_string(),
            title: short(&meta.name, 160),
            summary: short(&meta.summary, 512),
            author: String::new(),
            icon: meta.logo.and_then(Logo::icon),
            url: meta
                .links
                .website_url
                .unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/mc-mods/{id}")),
            ..Default::default()
        })
    }
    pub(super) async fn cf_changelog(&self, project: &str, file: &str) -> Result<String, String> {
        let (project, file) = (numeric_id(project)?, numeric_id(file)?);
        let data: Data<String> = network::json(
            self.cf_request(&format!("/mods/{project}/files/{file}/changelog"))
                .await?,
        )
        .await?;
        Ok(data.data)
    }

    pub(super) async fn cf_search(
        &self,
        compatibility: &Compatibility,
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        self.cf_search_class(
            compatibility.kind.project_type(),
            Some(&BrowseCompatibility::from_instance_filter(compatibility)),
            &[],
            query,
            offset,
            sort,
        )
        .await
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn cf_browse_search(
        &self,
        kind: BrowseType,
        compatibility: Option<&BrowseCompatibility>,
        categories: &[CategoryTerm],
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        self.cf_search_class(kind.id(), compatibility, categories, query, offset, sort)
            .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn cf_search_class(
        &self,
        project_type: &str,
        compatibility: Option<&BrowseCompatibility>,
        categories: &[CategoryTerm],
        query: &str,
        offset: usize,
        sort: SortOrder,
    ) -> Result<SearchPage, String> {
        if offset > 10_000 - PAGE_SIZE {
            return Err("CurseForge permite explorar hasta 10.000 resultados por búsqueda".into());
        }
        let sort = match sort {
            SortOrder::Relevance => 2,
            SortOrder::Downloads => 6,
            SortOrder::Updated => 3,
            SortOrder::Newest => 11,
        };
        let mut params = vec![
            ("gameId", "432".into()),
            ("classId", self.cf_class(project_type).await?.to_string()),
            ("searchFilter", query.trim().into()),
            ("sortField", sort.to_string()),
            ("sortOrder", "desc".into()),
            ("index", offset.to_string()),
            ("pageSize", PAGE_SIZE.to_string()),
        ];
        if let Some(compatibility) = compatibility {
            if let Some(minecraft) = &compatibility.minecraft {
                params.push(("gameVersion", minecraft.clone()));
            }
            if let Some(value) = &compatibility.loader {
                // The list parameter supports all Minecraft versions. The legacy
                // singular search parameter is documented as coupled to gameVersion.
                let (key, value) = if compatibility.minecraft.is_none() {
                    ("modLoaderTypes", format!("[{}]", loader(value)))
                } else {
                    ("modLoaderType", loader(value).to_string())
                };
                params.push((key, value));
            }
        }
        // Exclusions are rejected earlier; several IDs match any of them.
        let ids = categories
            .iter()
            .map(|term| numeric_id(&term.id))
            .collect::<Result<Vec<_>, _>>()?;
        match ids.as_slice() {
            [] => {}
            [id] => params.push(("categoryId", id.to_string())),
            ids => params.push((
                "categoryIds",
                format!(
                    "[{}]",
                    ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
                ),
            )),
        }
        let page: Page<Mod> =
            network::json(self.cf_request("/mods/search").await?.query(&params)).await?;
        if page.data.len() > PAGE_SIZE {
            return Err("El catálogo excedió la página solicitada".into());
        }
        Ok(SearchPage {
            total: page.pagination.total_count.min(10_000),
            projects: page
                .data
                .into_iter()
                .map(|project| Project {
                    loaders: project.loaders(),
                    downloads: project.download_count.max(0.) as u64,
                    updated: short(&project.date_modified, 40),
                    gallery: project
                        .screenshots
                        .iter()
                        .map(|shot| shot.thumbnail_url.clone())
                        .filter(|url| url.starts_with("https://media.forgecdn.net/"))
                        .take(MAX_GALLERY)
                        .collect(),
                    id: project.id.to_string(),
                    title: short(&project.name, 160),
                    summary: short(&project.summary, 512),
                    author: short(
                        &project
                            .authors
                            .iter()
                            .take(8)
                            .map(|author| author.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        160,
                    ),
                    icon: project.logo.and_then(Logo::icon),
                    url: project.links.website_url.unwrap_or_else(|| {
                        format!(
                            "https://www.curseforge.com/minecraft/mc-mods/{}",
                            project.id
                        )
                    }),
                })
                .collect(),
        })
    }
    async fn cf_class(&self, project_type: &str) -> Result<u32, String> {
        if project_type == "mod" {
            return Ok(6);
        }
        if let Some(id) = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.classes.get(project_type).copied())
        {
            return Ok(id);
        }
        #[derive(Deserialize)]
        struct Class {
            id: u32,
            name: String,
            slug: String,
        }
        let classes: Data<Vec<Class>> = network::json(
            self.cf_request("/categories")
                .await?
                .query(&[("gameId", "432"), ("classesOnly", "true")]),
        )
        .await?;
        let class = classes
            .data
            .into_iter()
            .find(|c| match project_type {
                "resourcepack" => {
                    c.slug == "texture-packs" || c.name.eq_ignore_ascii_case("Resource Packs")
                }
                "shader" => c.slug == "shaders" || c.name.eq_ignore_ascii_case("Shaders"),
                "datapack" => c.slug == "data-packs" || c.name.eq_ignore_ascii_case("Data Packs"),
                "modpack" => c.slug == "modpacks" || c.name.eq_ignore_ascii_case("Modpacks"),
                _ => false,
            })
            .ok_or("El proveedor no ofrece esta categoría")?;
        if let Ok(mut cache) = self.cache.lock() {
            cache.classes.insert(project_type.into(), class.id);
        }
        Ok(class.id)
    }
    pub(super) async fn cf_body(&self, project: &str) -> Result<String, String> {
        let id = numeric_id(project)?;
        let data: Data<String> =
            network::json(self.cf_request(&format!("/mods/{id}/description")).await?).await?;
        Ok(data.data)
    }
    pub(super) async fn cf_versions(
        &self,
        project: &str,
        compatibility: &Compatibility,
    ) -> Result<Vec<Release>, String> {
        self.cf_browse_versions(
            project,
            Some(&BrowseCompatibility::from_instance_filter(compatibility)),
        )
        .await
    }
    pub(super) async fn cf_browse_versions(
        &self,
        project: &str,
        compatibility: Option<&BrowseCompatibility>,
    ) -> Result<Vec<Release>, String> {
        let id = numeric_id(project)?;
        let mut versions = vec![];
        loop {
            let offset = versions.len();
            let mut params = vec![("pageSize", "50".into()), ("index", offset.to_string())];
            if let Some(compatibility) = compatibility {
                if let Some(minecraft) = &compatibility.minecraft {
                    params.push(("gameVersion", minecraft.clone()));
                }
                if let Some(value) = &compatibility.loader {
                    params.push(("modLoaderType", loader(value).to_string()));
                }
            }
            let page: Page<File> = network::json(
                self.cf_request(&format!("/mods/{id}/files"))
                    .await?
                    .query(&params),
            )
            .await?;
            if page.data.len() > 50 {
                return Err("Demasiados archivos en la respuesta CurseForge".into());
            }
            let end =
                page.data.is_empty() || offset + page.data.len() >= page.pagination.total_count;
            versions.extend(page.data.into_iter().map(File::into_release));
            if end || versions.len() > MAX_VERSIONS {
                break;
            }
        }
        Ok(versions)
    }
    pub(super) async fn cf_version(&self, project: &str, id: &str) -> Result<Release, String> {
        let project = numeric_id(project)?;
        let id = numeric_id(id)?;
        let file: Data<File> = network::json(
            self.cf_request(&format!("/mods/{project}/files/{id}"))
                .await?,
        )
        .await?;
        Ok(file.data.into_release())
    }
}

#[cfg(test)]
mod tests {
    use super::Logo;

    /// Cobblemon SMP has an animated WebP logo and an empty thumbnail.
    #[test]
    fn logos_without_a_thumbnail_use_the_full_logo() {
        let icon = |json: &str| serde_json::from_str::<Logo>(json).unwrap().icon();
        let full = "https://media.forgecdn.net/avatars/1497/387/638972731634654794.webp";
        assert_eq!(
            icon(&format!(r#"{{"thumbnailUrl":"","url":"{full}"}}"#)).as_deref(),
            Some(full)
        );
        assert_eq!(
            icon(r#"{"thumbnailUrl":"https://media.forgecdn.net/t.png","url":"x"}"#).as_deref(),
            Some("https://media.forgecdn.net/t.png")
        );
        assert_eq!(icon(r#"{"thumbnailUrl":""}"#), None);
    }
}
