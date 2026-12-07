use serde::{Deserialize, Serialize};

pub const PAGE_SIZE: usize = 20;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthProject {
    #[serde(rename(deserialize = "project_id", serialize = "projectId"))]
    pub project_id: String,
    pub title: String,
    pub description: String,
    #[serde(rename(deserialize = "icon_url", serialize = "iconUrl"))]
    pub icon_url: Option<String>,
    pub author: String,
    pub versions: Vec<String>,
    #[serde(rename(deserialize = "project_type", serialize = "projectType"))]
    pub project_type: String,
    #[serde(default, skip_serializing)]
    pub downloads: u64,
    #[serde(default, skip_serializing, rename(deserialize = "date_modified"))]
    pub date_modified: String,
    #[serde(default, skip_serializing)]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing)]
    pub gallery: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SearchPage {
    pub hits: Vec<ModrinthProject>,
    #[serde(default)]
    pub total_hits: usize,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilters {
    pub query: String,
    pub version: String,
    pub loaders: Vec<String>,
    pub ignore_version: bool,
    pub category: Option<String>,
    pub env_client: bool,
    pub env_server: bool,
    pub project_type: Option<String>,
}

impl SearchFilters {
    fn facets(&self) -> Result<Vec<Vec<String>>, String> {
        let kind = self.project_type.as_deref().unwrap_or("mod");
        if !matches!(kind, "mod" | "modpack" | "resourcepack" | "shader") {
            return Err("Tipo de proyecto no válido".into());
        }
        if self.query.len() > 1024 {
            return Err("La búsqueda supera el límite de 1024 bytes".into());
        }
        let mut facets = vec![vec![format!("project_type:{kind}")]];
        if matches!(kind, "mod" | "modpack") && !self.loaders.is_empty() {
            facets.push(
                self.loaders
                    .iter()
                    .map(|loader| format!("categories:{}", loader.to_lowercase()))
                    .collect(),
            );
        }
        if !self.ignore_version && !self.version.is_empty() {
            facets.push(vec![format!("versions:{}", self.version)]);
        }
        if let Some(category) = &self.category
            && !category.is_empty()
        {
            facets.push(vec![format!("categories:{category}")]);
        }
        if self.env_client {
            facets.push(vec!["client_side:required".into()]);
        }
        if self.env_server {
            facets.push(vec!["server_side:required".into()]);
        }
        Ok(facets)
    }
}

pub async fn search(filters: &SearchFilters, offset: u64) -> Result<SearchPage, String> {
    search_at("https://api.modrinth.com/v2/search", filters, offset).await
}

async fn search_at(
    endpoint: &str,
    filters: &SearchFilters,
    offset: u64,
) -> Result<SearchPage, String> {
    let facets = serde_json::to_string(&filters.facets()?).map_err(|error| error.to_string())?;
    let request = crate::network::client().get(endpoint).query(&[
        ("facets", facets),
        ("offset", offset.to_string()),
        ("limit", PAGE_SIZE.to_string()),
        ("query", filters.query.trim().to_owned()),
    ]);
    let page: SearchPage =
        crate::network::json(request.timeout(std::time::Duration::from_secs(30))).await?;
    if page.hits.len() > PAGE_SIZE {
        return Err("El catálogo devolvió más resultados que el límite solicitado".into());
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    #[tokio::test]
    async fn uses_paginated_modrinth_contract_and_typed_fields() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v2/search", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 8192];
            let len = stream.read(&mut request).unwrap();
            let text = std::str::from_utf8(&request[..len]).unwrap();
            let path = text
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            let url = reqwest::Url::parse(&format!("http://localhost{path}")).unwrap();
            let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(query["limit"], "20");
            assert_eq!(query["offset"], "40");
            assert_eq!(query["query"], "Sodium");
            let facets: Vec<Vec<String>> = serde_json::from_str(&query["facets"]).unwrap();
            assert!(facets.contains(&vec!["versions:1.21.1".into()]));
            let body = r#"{"total_hits":42,"hits":[{"project_id":"abc","title":"Sodium","description":"Renderer","author":"author","icon_url":null,"versions":["1.21.1"],"project_type":"mod"}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        let page = search_at(
            &endpoint,
            &SearchFilters {
                query: "Sodium".into(),
                version: "1.21.1".into(),
                ..SearchFilters::default()
            },
            40,
        )
        .await
        .unwrap();
        assert_eq!(page.hits[0].project_id, "abc");
        assert_eq!(page.total_hits, 42);
        server.join().unwrap();
    }
}
