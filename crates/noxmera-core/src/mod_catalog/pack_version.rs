//! A resource or data pack made for another Minecraft version: the version of its
//! Modrinth project for the instance's release, found by the file's SHA-1, and the
//! download that replaces it.
use super::*;
use crate::mods::ModStore;

/// What Modrinth has for a pack on the instance's Minecraft.
#[derive(Clone, Debug)]
pub enum PackVersion {
    /// Modrinth does not publish this file.
    NotOnModrinth,
    /// Its project has no version of this kind for this Minecraft.
    NoVersion,
    /// Modrinth lists this same file for this Minecraft: there is nothing newer.
    Same,
    Found(Box<Release>),
}

/// Modrinth's loader tag for the kind: a data pack project can also ship mods.
fn pack_loader(kind: ContentKind) -> Option<&'static str> {
    match kind {
        ContentKind::ResourcePack => Some("minecraft"),
        ContentKind::DataPack => Some("datapack"),
        _ => None,
    }
}

/// The newest stable release (or, without one, the newest) of the right kind with
/// a `.zip`; `releases` are already for the instance's Minecraft, newest first.
fn choose(releases: &[Release], loader: &str, sha1: &str) -> PackVersion {
    let usable = |release: &&Release| {
        release.loaders.iter().any(|tag| tag == loader)
            && release
                .file
                .as_ref()
                .is_some_and(|file| file.name.to_ascii_lowercase().ends_with(".zip"))
    };
    let chosen = releases
        .iter()
        .filter(usable)
        .find(|release| release.channel == "release")
        .or_else(|| releases.iter().find(usable));
    match chosen {
        None => PackVersion::NoVersion,
        Some(release)
            if release
                .file
                .as_ref()
                .is_some_and(|file| file.sha1.eq_ignore_ascii_case(sha1)) =>
        {
            PackVersion::Same
        }
        Some(release) => PackVersion::Found(Box::new(release.clone())),
    }
}

impl CatalogApi {
    /// The version of this pack (by its lowercase SHA-1) for `compatibility`'s Minecraft.
    pub async fn pack_version(
        &self,
        sha1: &str,
        compatibility: &Compatibility,
    ) -> Result<PackVersion, String> {
        let loader =
            pack_loader(compatibility.kind).ok_or("Solo se buscan resource packs y data packs")?;
        compatibility.validate()?;
        let Some(project) = self.modrinth_project_by_sha1(sha1).await? else {
            return Ok(PackVersion::NotOnModrinth);
        };
        let versions = self
            .versions(Provider::Modrinth, &project, compatibility)
            .await?;
        Ok(choose(&versions.items, loader, sha1))
    }
}

/// Downloads `release` (checked by its hashes) and puts it in place of the pack
/// `old`; returns the new file name.
pub async fn replace_pack(
    store: ModStore,
    old: String,
    release: Release,
) -> Result<String, String> {
    let file = release.file.ok_or("Esta versión no tiene archivo")?;
    let name = file.name.clone();
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let download = staging.path().join("pack.zip");
    save_download(Provider::Modrinth, file, download.clone()).await?;
    tokio::task::spawn_blocking(move || {
        let result = store.replace_pack(&old, &download, &name);
        drop(staging);
        result
    })
    .await
    .map_err(|_| "No se pudo reemplazar el pack".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(id: &str, channel: &str, loaders: &[&str], file: &str, sha1: &str) -> Release {
        Release {
            id: id.into(),
            project: "pack".into(),
            name: id.into(),
            channel: channel.into(),
            published: String::new(),
            game_versions: vec!["1.21.1".into()],
            loaders: loaders.iter().map(|tag| (*tag).into()).collect(),
            file: Some(DownloadFile {
                name: file.into(),
                url: format!("https://cdn.modrinth.com/data/pack/versions/{id}/{file}"),
                sha1: sha1.into(),
                size: 1,
            }),
            required: vec![],
            incompatible: vec![],
        }
    }

    #[test]
    fn the_newest_stable_pack_of_the_right_kind_is_chosen() {
        let releases = [
            release("beta", "beta", &["minecraft"], "Pack-beta.zip", "b"),
            release("mod", "release", &["fabric"], "pack.jar", "m"),
            release("stable", "release", &["minecraft"], "Pack.zip", "s"),
            release("data", "release", &["datapack"], "Pack-data.zip", "d"),
        ];
        let id = |version: PackVersion| match version {
            PackVersion::Found(release) => release.id.clone(),
            other => format!("{other:?}"),
        };
        assert_eq!(id(choose(&releases, "minecraft", "x")), "stable");
        assert_eq!(id(choose(&releases, "datapack", "x")), "data");
        // Only a beta: better than nothing.
        assert_eq!(id(choose(&releases[..1], "minecraft", "x")), "beta");
        assert!(matches!(
            choose(&releases[1..2], "minecraft", "x"),
            PackVersion::NoVersion
        ));
        assert!(matches!(
            choose(&releases, "minecraft", "S"),
            PackVersion::Same
        ));
        assert!(pack_loader(ContentKind::Mod).is_none());
    }
}
