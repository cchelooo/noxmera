//! Loader coordinates override vanilla versions of the same Maven artifact.
use super::{arguments::*, models::VersionDetails};
use crate::LauncherPaths;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
fn identity(name: &str) -> Option<String> {
    let (coordinate, extension) = name.split_once('@').unwrap_or((name, "jar"));
    let parts: Vec<_> = coordinate.split(':').collect();
    if !(3..=4).contains(&parts.len()) || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    Some(format!(
        "{}:{}:{}@{extension}",
        parts[0],
        parts[1],
        parts.get(3).unwrap_or(&"")
    ))
}
pub(super) fn merge(
    paths: &LauncherPaths,
    vanilla: &VersionDetails,
    loader: Option<&VersionDetails>,
    architecture: &str,
    classpath: Vec<PathBuf>,
) -> Result<Vec<PathBuf>, String> {
    let root = paths.root().join("libraries");
    let mut identities = HashMap::new();
    for details in loader.into_iter().chain(std::iter::once(vanilla)) {
        for library in &details.libraries {
            if !should_use_artifact(library, architecture) {
                continue;
            }
            if let Some(id) = identity(&library.name) {
                let path = crate::storage::safe_relative(&root, &get_library_path(library)?)?;
                identities.entry(path).or_insert(id);
            }
        }
    }
    let mut seen = HashSet::new();
    Ok(classpath
        .into_iter()
        .filter(|path| {
            identities
                .get(path)
                .is_none_or(|id| seen.insert(id.clone()))
        })
        .collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loader_asm_replaces_vanilla_versions_without_merging_classifiers_or_extensions() {
        let root = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(root.path());
        let details = |names: Vec<String>| -> VersionDetails {
            serde_json::from_value(serde_json::json!({"mainClass":"Fixture","libraries":names.into_iter().map(|name|serde_json::json!({"name":name})).collect::<Vec<_>>()})).unwrap()
        };
        let loader = details(
            ["asm", "asm-analysis", "asm-commons", "asm-tree", "asm-util"]
                .map(|a| format!("org.ow2.asm:{a}:9.11"))
                .to_vec(),
        );
        let vanilla = details(
            ["asm", "asm-analysis", "asm-commons", "asm-tree", "asm-util"]
                .map(|a| format!("org.ow2.asm:{a}:9.6"))
                .into_iter()
                .chain([
                    "fixture:library:1:client".into(),
                    "fixture:library:1:server".into(),
                    "fixture:library:1@zip".into(),
                    "fixture:library:1".into(),
                ])
                .collect(),
        );
        let before: Vec<_> = loader
            .libraries
            .iter()
            .chain(&vanilla.libraries)
            .map(|l| {
                paths
                    .root()
                    .join("libraries")
                    .join(get_library_path(l).unwrap())
            })
            .collect();
        let after = merge(&paths, &vanilla, Some(&loader), "x86_64", before.clone()).unwrap();
        assert_eq!(after.len(), 9);
        assert_eq!(&after[..5], &before[..5]);
        assert!(!after.iter().any(|p| p.to_string_lossy().contains("9.6")));
        assert_eq!(&after[5..], &before[10..]);
    }
}
