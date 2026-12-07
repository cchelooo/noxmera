use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
}

#[derive(Deserialize)]
pub struct VersionCatalog {
    pub latest: LatestVersions,
    pub versions: Vec<VersionEntry>,
}
#[derive(Deserialize)]
pub struct LatestVersions {
    pub release: String,
}

pub async fn version_catalog() -> Result<VersionCatalog, String> {
    crate::network::json(
        crate::network::client()
            .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
            .timeout(std::time::Duration::from_secs(30)),
    )
    .await
}

pub async fn all_versions() -> Result<Vec<VersionEntry>, String> {
    Ok(version_catalog().await?.versions)
}

pub async fn release_versions() -> Result<Vec<VersionEntry>, String> {
    Ok(all_versions()
        .await?
        .into_iter()
        .filter(|entry| entry.version_type == "release")
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeRequirement {
    pub major: u32,
    pub architecture: String,
}

pub async fn runtime_requirement(entry: &VersionEntry) -> Result<RuntimeRequirement, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Details {
        java_version: Option<Java>,
        #[serde(default)]
        libraries: Vec<Library>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Java {
        major_version: u32,
    }
    #[derive(Deserialize)]
    struct Library {
        name: String,
        downloads: Option<Downloads>,
    }
    #[derive(Deserialize)]
    struct Downloads {
        #[serde(default)]
        classifiers: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
    }
    let details: Details = crate::network::json(
        crate::network::client()
            .get(&entry.url)
            .timeout(std::time::Duration::from_secs(30)),
    )
    .await?;
    let major = details.java_version.map_or(8, |java| java.major_version);
    if !(6..=100).contains(&major) {
        return Err("Requisito Java inválido en el manifiesto".into());
    }
    let arm_classifier = format!("natives-{}-arm64", std::env::consts::OS);
    let arm_lwjgl = details.libraries.iter().any(|library| {
        library.name.starts_with("org.lwjgl:lwjgl:")
            && (library.name.contains(&arm_classifier)
                || library
                    .downloads
                    .as_ref()
                    .is_some_and(|downloads| downloads.classifiers.contains_key(&arm_classifier)))
    });
    let architecture =
        runtime_architecture(std::env::consts::OS, std::env::consts::ARCH, arm_lwjgl).into();
    Ok(RuntimeRequirement {
        major,
        architecture,
    })
}

fn runtime_architecture<'a>(os: &str, host: &'a str, arm_lwjgl: bool) -> &'a str {
    if matches!(os, "macos" | "windows") && host == "aarch64" && !arm_lwjgl {
        "x86_64"
    } else {
        host
    }
}

pub async fn java_major(version: &str) -> Result<u32, String> {
    let entry = all_versions()
        .await?
        .into_iter()
        .find(|entry| entry.id == version)
        .ok_or_else(|| format!("Minecraft {version} no aparece en el manifiesto oficial"))?;
    Ok(runtime_requirement(&entry).await?.major)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn older_macos_versions_use_intel_java() {
        assert_eq!(runtime_architecture("macos", "aarch64", false), "x86_64");
        assert_eq!(runtime_architecture("macos", "aarch64", true), "aarch64");
        assert_eq!(runtime_architecture("linux", "aarch64", false), "aarch64");
        assert_eq!(runtime_architecture("windows", "aarch64", false), "x86_64");
        assert_eq!(runtime_architecture("windows", "aarch64", true), "aarch64");
    }
}
