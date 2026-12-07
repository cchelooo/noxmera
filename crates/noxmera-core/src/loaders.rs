//! Lists published loader versions compatible with a specific Minecraft release.
use serde::Deserialize;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Loader {
    #[default]
    Vanilla,
    Fabric,
    Forge,
    NeoForge,
    Quilt,
}
impl Loader {
    pub const ALL: [Self; 5] = [
        Self::Vanilla,
        Self::Fabric,
        Self::Forge,
        Self::NeoForge,
        Self::Quilt,
    ];
    /// Loaders offered when creating instances or filtering the catalog. Quilt is
    /// still fully supported for existing instances, imports and Quilt modpacks,
    /// but not offered (20/11: nobody in the user's group uses it).
    pub const OFFERED: [Self; 4] = [Self::Vanilla, Self::Fabric, Self::Forge, Self::NeoForge];
    pub fn label(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Fabric => "Fabric",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
            Self::Quilt => "Quilt",
        }
    }
    pub fn key(self) -> Option<&'static str> {
        match self {
            Self::Vanilla => None,
            Self::Fabric => Some("fabric"),
            Self::Forge => Some("forge"),
            Self::NeoForge => Some("neoforge"),
            Self::Quilt => Some("quilt"),
        }
    }
}

pub async fn versions(loader: Loader, minecraft: &str) -> Result<Vec<String>, String> {
    if !safe_version(minecraft) {
        return Err("Versión de Minecraft inválida".into());
    }
    let request = |url: String| {
        crate::network::client()
            .get(url)
            .timeout(Duration::from_secs(30))
    };
    let mut result = match loader {
        Loader::Vanilla => Vec::new(),
        Loader::Fabric | Loader::Quilt => {
            #[derive(Deserialize)]
            struct Entry {
                loader: Version,
            }
            #[derive(Deserialize)]
            struct Version {
                version: String,
            }
            let base = if loader == Loader::Fabric {
                "https://meta.fabricmc.net/v2"
            } else {
                "https://meta.quiltmc.org/v3"
            };
            let entries: Vec<Entry> =
                crate::network::json(request(format!("{base}/versions/loader/{minecraft}")))
                    .await?;
            entries
                .into_iter()
                .map(|entry| entry.loader.version)
                .collect()
        }
        Loader::Forge => {
            let xml = crate::network::response_bytes(
                request(
                    "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml"
                        .into(),
                ),
                2 * 1024 * 1024,
            )
            .await?;
            let xml = std::str::from_utf8(&xml).map_err(|_| "Metadatos de Forge inválidos")?;
            forge_versions(xml, minecraft)
        }
        Loader::NeoForge => {
            // 1.20.1 predates the NeoForge artifact/versioning change.
            let artifact = if minecraft == "1.20.1" {
                "forge"
            } else {
                "neoforge"
            };
            #[derive(Deserialize)]
            struct Metadata {
                versions: Vec<String>,
            }
            let metadata: Metadata = crate::network::json(request(format!(
                "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/{artifact}"
            )))
            .await?;
            neo_versions(metadata.versions, minecraft)
        }
    };
    result.retain(|version| safe_version(version));
    // Numeric comparison prevents e.g. 0.9 sorting above 0.19.
    result.sort_by(|a, b| version_order(b, a));
    result.dedup();
    Ok(result)
}

fn safe_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 96
        && version
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b".-_+".contains(&ch))
}
fn forge_versions(xml: &str, minecraft: &str) -> Vec<String> {
    let prefix = format!("{minecraft}-");
    xml.split("<version>")
        .skip(1)
        .filter_map(|part| {
            part.split_once("</version>")?
                .0
                .strip_prefix(&prefix)
                .map(str::to_owned)
        })
        .collect()
}
fn neo_prefix(minecraft: &str) -> Option<String> {
    let parts: Vec<u32> = minecraft
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match parts.as_slice() {
        [1, 20, 1] => Some("1.20.1-".into()),
        [1, minor, patch] if *minor >= 20 => Some(format!("{minor}.{patch}.")),
        [1, minor] if *minor >= 21 => Some(format!("{minor}.0.")),
        [year, minor] if *year >= 26 => Some(format!("{year}.{minor}.0.")),
        [year, minor, patch] if *year >= 26 => Some(format!("{year}.{minor}.{patch}.")),
        _ => None,
    }
}
fn neo_versions(versions: Vec<String>, minecraft: &str) -> Vec<String> {
    let Some(prefix) = neo_prefix(minecraft) else {
        return Vec::new();
    };
    versions
        .into_iter()
        .filter_map(|version| {
            if !version.starts_with(&prefix) {
                return None;
            }
            if minecraft == "1.20.1" {
                version.strip_prefix(&prefix).map(str::to_owned)
            } else {
                Some(version)
            }
        })
        .collect()
}
fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    for (a, b) in a
        .split(['.', '-', '+', '_'])
        .zip(b.split(['.', '-', '+', '_']))
    {
        let ordering = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            _ => a.cmp(b),
        };
        if !ordering.is_eq() {
            return ordering;
        }
    }
    a.cmp(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quilt_is_supported_but_not_offered() {
        assert!(Loader::ALL.contains(&Loader::Quilt));
        assert!(!Loader::OFFERED.contains(&Loader::Quilt));
        assert_eq!(Loader::Quilt.key(), Some("quilt"));
    }
    #[test]
    fn forge_filters_exact_game_version_and_reads_compact_xml() {
        assert_eq!(
            forge_versions(
                "<version>1.21.1-52.0.1</version><version>1.21-51.0.1</version><version>1.21.1-52.0.2</version>",
                "1.21.1"
            ),
            ["52.0.1", "52.0.2"]
        );
    }
    #[test]
    fn neoforge_never_falls_back_to_incompatible_releases() {
        let versions = ["20.1.1", "21.0.30", "21.1.90", "26.3.0.48-beta", "26.3.1.2"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(neo_versions(versions.clone(), "1.21"), ["21.0.30"]);
        assert_eq!(neo_versions(versions.clone(), "26.3"), ["26.3.0.48-beta"]);
        assert!(neo_versions(versions, "26.4-snapshot-2").is_empty());
        assert_eq!(
            neo_versions(vec!["1.20.1-47.1.106".into()], "1.20.1"),
            ["47.1.106"]
        );
    }
    #[test]
    fn numeric_ordering_and_path_validation() {
        assert!(version_order("0.19.2", "0.9.1").is_gt());
        assert!(!safe_version("../../other"));
        assert!(safe_version("26.1.0.1-beta"));
    }
}
