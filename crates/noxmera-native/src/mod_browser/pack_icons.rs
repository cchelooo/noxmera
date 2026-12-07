//! One-time project artwork for newly installed packs. Library rendering stays local.
use crate::instance_icons::{CATALOG_ICON_LIMIT, normalize_catalog_icon};
use noxmera_core::{
    Instance, InstanceStore,
    icons::{IconEntry, IconStore},
    network,
};
use std::{future::Future, time::Duration};

pub(super) struct InstalledPack {
    pub instance: Instance,
    pub icons: Option<Vec<IconEntry>>,
    pub icon_warning: bool,
}
impl InstalledPack {
    pub(super) fn apply_icon_snapshot(&mut self, store: InstanceStore, cx: &mut gpui::App) {
        if let Some(entries) = self.icons.take() {
            match cx.try_global::<crate::instance_icons::IconLibrary>() {
                Some(library) if library.entries == entries => {}
                Some(_) => crate::instance_icons::replace(entries, cx),
                None => crate::instance_icons::init(store, entries, cx),
            }
        }
    }
}

pub(super) async fn attach(
    store: InstanceStore,
    instance: Instance,
    url: Option<String>,
    renderer: gpui::SvgRenderer,
) -> InstalledPack {
    attach_with(store, instance, url, renderer, |url| async move {
        network::public_image_bytes(&url, CATALOG_ICON_LIMIT).await
    })
    .await
}

fn artwork_url(value: &str) -> Result<String, String> {
    let normalized = network::media_url(value).ok_or("Invalid project icon URL")?;
    let parsed =
        gpui::http_client::Url::parse(&normalized).map_err(|_| "Invalid project icon URL")?;
    let host = parsed.host_str().unwrap_or_default();
    if host != "cdn.modrinth.com" && !host.ends_with(".forgecdn.net") {
        return Err("Project icon is outside the catalog CDN".into());
    }
    Ok(normalized)
}

async fn attach_with<F, Fut>(
    store: InstanceStore,
    instance: Instance,
    url: Option<String>,
    renderer: gpui::SvgRenderer,
    fetch: F,
) -> InstalledPack
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, String>>,
{
    let mut installed = InstalledPack {
        instance,
        icons: None,
        icon_warning: false,
    };
    let Some(url) = url else { return installed };
    let result = async {
        let url = artwork_url(&url)?;
        let read = store.clone();
        let name = installed.instance.name.clone();
        let expected =
            tokio::task::spawn_blocking(move || read.load(&name).map_err(|e| e.to_string()))
                .await
                .map_err(|_| "Could not read installed pack")??;
        if expected
            .instance
            .icon
            .as_deref()
            .is_some_and(noxmera_core::icons::valid_reference)
            || expected.instance.modpack_provider != installed.instance.modpack_provider
            || expected.instance.modpack_id != installed.instance.modpack_id
            || expected.instance.modpack_version != installed.instance.modpack_version
        {
            return Ok((expected.instance, None));
        }
        let bytes = tokio::time::timeout(Duration::from_secs(8), fetch(url))
            .await
            .map_err(|_| "Project icon timed out")??;
        if bytes.len() > CATALOG_ICON_LIMIT {
            return Err("Project icon exceeds 1 MiB".into());
        }
        let revision = expected.revision().to_vec();
        let name = expected.instance.name;
        tokio::task::spawn_blocking(move || {
            let png = normalize_catalog_icon(&bytes, &renderer)?;
            let icons = IconStore::new(store.clone());
            let entry = icons.import_png(&name, &png)?;
            // Other edits, custom pictures, renames and deletions win over a late response.
            store
                .set_icon_if_revision(&name, &entry.id, &revision)
                .map_err(|e| e.to_string())?;
            let current = store.load(&name).map_err(|e| e.to_string())?.instance;
            Ok::<_, String>((current, Some(icons.list()?)))
        })
        .await
        .map_err(|_| "Could not save project icon")?
    }
    .await;
    match result {
        Ok((instance, icons)) => {
            installed.instance = instance;
            installed.icons = icons;
        }
        Err(error) => {
            log::warn!("Modpack icon could not be saved: {error}");
            installed.icon_warning = true;
        }
    }
    installed
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::LauncherPaths;
    fn fixture(provider: &str) -> (tempfile::TempDir, InstanceStore, Instance) {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let mut old = Instance::new("Pack".into(), "1.21.1".into());
        old.icon = Some("builtin:forge".into());
        store.create(&old).unwrap();
        let mut instance = Instance::new("Pack".into(), "1.21.1".into());
        instance.modpack_provider = Some(provider.into());
        instance.modpack_id = Some("project".into());
        instance.modpack_version = Some("release".into());
        instance.min_memory = Some(768);
        instance
            .extra
            .insert("future".into(), serde_json::json!({"keep":true}));
        let instance = store.create_unique(&instance).unwrap();
        (root, store, instance)
    }
    fn image(format: image::ImageFormat) -> Vec<u8> {
        let mut output = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            40,
            20,
            image::Rgb([220, 50, 20]),
        ))
        .write_to(&mut output, format)
        .unwrap();
        output.into_inner()
    }
    #[gpui::test]
    fn both_catalogs_persist_small_icons_and_refresh_the_local_image_library(
        cx: &mut gpui::TestAppContext,
    ) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (provider, url, format) in [
            (
                "modrinth",
                "https://cdn.modrinth.com/fixture.png",
                image::ImageFormat::Png,
            ),
            (
                "curseforge",
                "https://media.forgecdn.net/fixture.jpg",
                image::ImageFormat::Jpeg,
            ),
        ] {
            let (_root, store, instance) = fixture(provider);
            let renderer = cx.update(|cx| cx.svg_renderer());
            let bytes = image(format);
            let original = instance.clone();
            let mut installed = runtime.block_on(attach_with(
                store.clone(),
                instance,
                Some(url.into()),
                renderer,
                move |requested| async move {
                    assert_eq!(requested, url);
                    Ok(bytes)
                },
            ));
            assert!(!installed.icon_warning);
            assert_eq!(installed.instance.name, "Pack(2)");
            let saved = store.load(&installed.instance.name).unwrap().instance;
            assert!(
                saved
                    .icon
                    .as_deref()
                    .is_some_and(|id| id.starts_with("custom:"))
            );
            assert_eq!(saved.min_memory, Some(768));
            assert_eq!(saved.extra, original.extra);
            assert_eq!(saved.modpack_provider, original.modpack_provider);
            assert_eq!(saved.modpack_id, original.modpack_id);
            assert_eq!(saved.modpack_version, original.modpack_version);
            assert_eq!(
                store.load("Pack").unwrap().instance.icon.as_deref(),
                Some("builtin:forge")
            );
            let icons = IconStore::new(store.clone());
            let png =
                std::fs::read(icons.image_path(saved.icon.as_deref().unwrap()).unwrap()).unwrap();
            let picture = image::load_from_memory(&png).unwrap().into_rgba8();
            assert_eq!(picture.dimensions(), (128, 128));
            assert_eq!(picture.get_pixel(0, 0)[3], 0);
            assert!(
                picture.get_pixel(64, 64)[0] > 180 && picture.get_pixel(64, 64)[2] < 50,
                "RGBA stays RGB, not BGRA"
            );
            cx.update(|cx| {
                crate::instance_icons::init(store.clone(), vec![], cx);
                installed.apply_icon_snapshot(store.clone(), cx);
                assert_eq!(
                    cx.global::<crate::instance_icons::IconLibrary>().entries,
                    icons.list().unwrap()
                );
            });
            let reopened = InstanceStore::new(store.paths().clone());
            assert_eq!(
                reopened.load(&saved.name).unwrap().instance.icon,
                saved.icon
            );
        }
    }
    #[gpui::test]
    fn missing_or_failed_artwork_keeps_the_completed_pack_and_rejects_unsafe_urls(
        cx: &mut gpui::TestAppContext,
    ) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (_root, store, instance) = fixture("modrinth");
        for url in [
            None,
            Some("file:///private/icon.png"),
            Some("http://cdn.modrinth.com/a.png"),
            Some("https://cdn.modrinth.com.evil.test/a.png"),
            Some("https://user:secret@cdn.modrinth.com/a.png"),
        ] {
            let renderer = cx.update(|cx| cx.svg_renderer());
            let result = runtime.block_on(attach_with(
                store.clone(),
                instance.clone(),
                url.map(str::to_owned),
                renderer,
                |_| async {
                    panic!("No request for missing/unsafe artwork");
                    #[allow(unreachable_code)]
                    Ok(Vec::new())
                },
            ));
            assert_eq!(result.icon_warning, url.is_some());
            assert_eq!(
                store.load(&instance.name).unwrap().instance.icon,
                instance.icon
            );
        }
        for failure in [
            Err("image unavailable".into()),
            Ok(b"invalid PNG".to_vec()),
            Ok(vec![0; CATALOG_ICON_LIMIT + 1]),
        ] {
            let renderer = cx.update(|cx| cx.svg_renderer());
            let result = runtime.block_on(attach_with(
                store.clone(),
                instance.clone(),
                Some("https://cdn.modrinth.com/a.png".into()),
                renderer,
                |_| async move { failure },
            ));
            assert!(result.icon_warning);
            assert_eq!(
                store.load(&instance.name).unwrap().instance.icon,
                instance.icon
            );
        }
        assert!(IconStore::new(store).list().unwrap().is_empty());
    }
    #[gpui::test]
    fn vector_artwork_is_small_and_late_downloads_preserve_custom_icons(
        cx: &mut gpui::TestAppContext,
    ) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (_root, store, instance) = fixture("modrinth");
        let renderer = cx.update(|cx| cx.svg_renderer());
        let changing = store.clone();
        let name = instance.name.clone();
        let result=runtime.block_on(attach_with(store.clone(),instance.clone(),Some("https://cdn.modrinth.com/a.svg".into()),renderer,move |_|async move {
            changing.set_icon(&name,Some("builtin:quilt")).unwrap();Ok(br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="#fa0000"/></svg>"##.to_vec())
        }));
        assert!(!result.icon_warning);
        assert_eq!(
            store.load(&instance.name).unwrap().instance.icon.as_deref(),
            Some("builtin:quilt")
        );
        assert_eq!(IconStore::new(store.clone()).list().unwrap().len(), 1);
        // An existing custom choice also suppresses any subsequent icon request.
        let renderer = cx.update(|cx| cx.svg_renderer());
        let result = runtime.block_on(attach_with(
            store.clone(),
            instance,
            Some("https://cdn.modrinth.com/a.png".into()),
            renderer,
            |_| async {
                panic!("Custom icon already set");
                #[allow(unreachable_code)]
                Ok(Vec::new())
            },
        ));
        assert!(!result.icon_warning);
    }
    #[gpui::test]
    fn catalog_artwork_rejects_excessive_pixels_and_external_svg(cx: &mut gpui::TestAppContext) {
        let renderer = cx.update(|cx| cx.svg_renderer());
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2049, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert!(normalize_catalog_icon(&png.into_inner(), &renderer).is_err());
        assert!(
            normalize_catalog_icon(
                br#"<svg><image href="https://example.com/remote.png"/></svg>"#,
                &renderer
            )
            .is_err()
        );
    }
}
