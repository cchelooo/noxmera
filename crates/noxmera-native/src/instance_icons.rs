//! Shared small icon library, bounded image cache and one-time source normalization.
use gpui::{
    App, AppContext, Div, Entity, Global, ImageCache, ImageCacheError, RenderImage, Resource,
    RetainAllImageCache, Window, div, img, prelude::*, px,
};
use noxmera_core::{
    InstanceStore,
    icons::{IconEntry, custom_id},
};
use std::{
    collections::VecDeque,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct IconLibrary {
    pub entries: Vec<IconEntry>,
    root: PathBuf,
    paths: std::collections::HashMap<String, PathBuf>,
    cache: Entity<IconCache>,
}
impl Global for IconLibrary {}

struct IconCache {
    inner: Entity<RetainAllImageCache>,
    recent: VecDeque<Resource>,
}
impl ImageCache for IconCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        if let Some(index) = self.recent.iter().position(|item| item == resource) {
            self.recent.remove(index);
        }
        self.recent.push_back(resource.clone());
        while self.recent.len() > 128 {
            if let Some(evicted) = self.recent.pop_front() {
                self.inner
                    .update(cx, |cache, cx| cache.remove(&evicted, window, cx));
            }
        }
        self.inner
            .update(cx, |cache, cx| cache.load(resource, window, cx))
    }
}

pub fn init(store: InstanceStore, entries: Vec<IconEntry>, cx: &mut App) {
    let inner = RetainAllImageCache::new(cx);
    let cache = cx.new(|_| IconCache {
        inner,
        recent: VecDeque::new(),
    });
    let root = store.paths().icons();
    let paths = icon_paths(&root, &entries);
    cx.set_global(IconLibrary {
        root,
        paths,
        entries,
        cache,
    });
}

fn icon_paths(root: &Path, entries: &[IconEntry]) -> std::collections::HashMap<String, PathBuf> {
    entries
        .iter()
        .filter_map(|entry| {
            custom_id(&entry.id).map(|id| (entry.id.clone(), root.join(format!("{id}.png"))))
        })
        .collect()
}

pub fn replace(entries: Vec<IconEntry>, cx: &mut App) {
    // Replacing the cache also releases its textures if the picker has closed.
    let inner = RetainAllImageCache::new(cx);
    let cache = cx.new(|_| IconCache {
        inner,
        recent: VecDeque::new(),
    });
    let library = cx.global_mut::<IconLibrary>();
    library.cache = cache;
    library.paths = icon_paths(&library.root, &entries);
    library.entries = entries;
    cx.refresh_windows();
}

pub fn render(reference: Option<&str>, loader: Option<&str>, edge: f32, cx: &App) -> Div {
    render_with(reference, loader, edge, false, cx)
}

/// `waiting`: grey and faded, as while Global looks for updates after opening.
pub fn render_with(
    reference: Option<&str>,
    loader: Option<&str>,
    edge: f32,
    waiting: bool,
    cx: &App,
) -> Div {
    let icon = if let Some(builtin) = reference.and_then(|id| id.strip_prefix("builtin:"))
        && noxmera_core::icons::BUILTINS
            .iter()
            .any(|(id, _)| *id == builtin)
    {
        crate::assets::instance_with(Some(builtin), edge, waiting)
    } else if let Some(reference) = reference
        && custom_id(reference).is_some()
        && let Some(library) = cx.try_global::<IconLibrary>()
        && let Some(path) = library.paths.get(reference)
    {
        let fallback = crate::assets::instance_path(loader);
        div().size(px(edge)).flex_shrink_0().child(
            img(path.clone())
                .image_cache(&library.cache)
                .with_fallback(move || {
                    img(fallback)
                        .grayscale(waiting)
                        .size(px(edge))
                        .into_any_element()
                })
                .grayscale(waiting)
                .size_full()
                .object_fit(gpui::ObjectFit::Contain),
        )
    } else {
        crate::assets::instance_with(loader, edge, waiting)
    };
    icon.when(waiting, |icon| icon.opacity(WAITING_OPACITY))
}

/// The opacity of disabled cards elsewhere (catalog merge review).
const WAITING_OPACITY: f32 = 0.45;

pub const FORMATS: &str = "SVG, PNG, JPG, JPEG, WebP, GIF, BMP, ICO";

/// Imported pictures become immutable 128px PNGs. Animated formats use a single frame.
pub fn normalize(path: &Path, renderer: &gpui::SvgRenderer) -> Result<Vec<u8>, String> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico"
    ) {
        return Err(format!("Supported images: {FORMATS}"));
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 8 * 1024 * 1024 {
        return Err("Image must be a local file up to 8 MiB".into());
    }
    let mut bytes = vec![];
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("Image is too large".into());
    }
    normalize_data(&bytes, &extension, renderer)
}

pub fn normalize_data(
    bytes: &[u8],
    extension: &str,
    renderer: &gpui::SvgRenderer,
) -> Result<Vec<u8>, String> {
    normalize_with_limits(bytes, extension, renderer, 4096, 64 * 1024 * 1024)
}

pub(crate) const CATALOG_ICON_LIMIT: usize = 1024 * 1024;
/// Project artwork is persisted once as a tiny PNG, never retained at source resolution.
pub(crate) fn normalize_catalog_icon(
    bytes: &[u8],
    renderer: &gpui::SvgRenderer,
) -> Result<Vec<u8>, String> {
    if bytes.len() > CATALOG_ICON_LIMIT {
        return Err("Project icon exceeds 1 MiB".into());
    }
    let extension = if image::guess_format(bytes).is_ok() {
        "png"
    } else {
        "svg"
    };
    normalize_with_limits(bytes, extension, renderer, 2048, 32 * 1024 * 1024)
}

fn normalize_with_limits(
    bytes: &[u8],
    extension: &str,
    renderer: &gpui::SvgRenderer,
    max_dimension: u32,
    max_alloc: u64,
) -> Result<Vec<u8>, String> {
    if bytes.len() > 8 * 1024 * 1024
        || !matches!(
            extension,
            "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico"
        )
    {
        return Err(format!("Supported images up to 8 MiB: {FORMATS}"));
    }
    let image = if extension == "svg" {
        validate_svg(bytes)?;
        let dimensions = usvg::Tree::from_data(bytes, &usvg::Options::default())
            .map_err(|_| "Invalid SVG image")?
            .size();
        let scale = 128. / dimensions.width().max(dimensions.height());
        let width = (dimensions.width() * scale).round().clamp(1., 128.) as i32;
        let height = (dimensions.height() * scale).round().clamp(1., 128.) as i32;
        let svg = renderer.parse_svg(bytes).map_err(|_| "Invalid SVG image")?;
        let rendered = renderer
            .render_parsed(
                &svg,
                gpui::SvgSize::ExactSize(gpui::size(
                    gpui::DevicePixels(width),
                    gpui::DevicePixels(height),
                )),
            )
            .map_err(|_| "Could not render SVG")?;
        let size = rendered.size(0);
        let mut rgba = rendered.as_bytes(0).ok_or("Empty SVG")?.to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, rgba)
            .ok_or("Invalid SVG size")?
    } else {
        let mut reader = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| "Invalid image")?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(max_dimension);
        limits.max_image_height = Some(max_dimension);
        limits.max_alloc = Some(max_alloc);
        reader.limits(limits);
        reader
            .decode()
            .map_err(|error| format!("Could not decode image: {error}"))?
            .thumbnail(128, 128)
            .into_rgba8()
    };
    let mut square = image::RgbaImage::new(128, 128);
    image::imageops::overlay(
        &mut square,
        &image,
        ((128 - image.width()) / 2).into(),
        ((128 - image.height()) / 2).into(),
    );
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(square)
        .write_to(&mut output, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(output.into_inner())
}

pub(crate) fn validate_svg(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > 1024 * 1024 {
        return Err("SVG must be smaller than 1 MiB".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "SVG must be UTF-8")?;
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            nodes_limit: 10_000,
            ..Default::default()
        },
    )
    .map_err(|_| "Invalid SVG")?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err("Invalid SVG root".into());
    }
    for node in doc.descendants() {
        if matches!(
            node.tag_name().name(),
            "script" | "foreignObject" | "image" | "feImage"
        ) {
            return Err("SVG must contain self-contained vector artwork".into());
        }
        for attr in node.attributes() {
            if attr.name().starts_with("on")
                || (attr.name() == "href" && !attr.value().trim().starts_with('#'))
            {
                return Err("SVG external references are not supported".into());
            }
        }
    }
    // CSS references must be local paint servers. No external fonts/styles/images.
    let lower = text.to_ascii_lowercase();
    if lower.contains("@import") || lower.contains("<?xml-stylesheet") {
        return Err("SVG external styles are not supported".into());
    }
    for part in lower.split("url(").skip(1) {
        let url = part
            .split(')')
            .next()
            .ok_or("Invalid SVG URL")?
            .trim()
            .trim_matches(['\'', '"']);
        if !url.starts_with('#') {
            return Err("SVG external references are not supported".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn common_formats_and_svg_are_normalized_without_changing_originals(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let renderer = cx.update(|cx| cx.svg_renderer().clone());
        for (extension, format) in [
            ("png", image::ImageFormat::Png),
            ("jpg", image::ImageFormat::Jpeg),
            ("jpeg", image::ImageFormat::Jpeg),
            ("webp", image::ImageFormat::WebP),
            ("gif", image::ImageFormat::Gif),
            ("bmp", image::ImageFormat::Bmp),
            ("ico", image::ImageFormat::Ico),
        ] {
            let path = root.path().join(format!("image.{extension}"));
            let mut image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                40,
                20,
                image::Rgb([220, 50, 20]),
            ));
            if !matches!(format, image::ImageFormat::Jpeg) {
                image = image::DynamicImage::ImageRgba8(image.into_rgba8());
            }
            let mut encoded = Cursor::new(vec![]);
            image.write_to(&mut encoded, format).unwrap();
            let original = encoded.into_inner();
            std::fs::write(&path, &original).unwrap();
            let normalized =
                normalize(&path, &renderer).unwrap_or_else(|error| panic!("{extension}: {error}"));
            let picture = image::load_from_memory(&normalized).unwrap().into_rgba8();
            assert_eq!(picture.dimensions(), (128, 128));
            assert_eq!(picture.get_pixel(0, 0)[3], 0);
            assert_eq!(std::fs::read(path).unwrap(), original);
        }
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="50000" viewBox="0 0 40 20"><rect width="40" height="20" fill="#fa0000"/></svg>"##;
        let path = root.path().join("vector.SVG");
        std::fs::write(&path, svg).unwrap();
        let image = image::load_from_memory(&normalize(&path, &renderer).unwrap())
            .unwrap()
            .into_rgba8();
        assert_eq!(image.dimensions(), (128, 128));
        assert_eq!(image.get_pixel(64, 64), &image::Rgba([250, 0, 0, 255]));
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        std::fs::write(
            &path,
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="4000"><rect width="20" height="4000" fill="#fa0000"/></svg>"##,
        )
        .unwrap();
        let tall = image::load_from_memory(&normalize(&path, &renderer).unwrap()).unwrap();
        assert_eq!((tall.width(), tall.height()), (128, 128));
    }

    #[gpui::test]
    fn rejects_invalid_large_and_external_svg_inputs(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let renderer = cx.update(|cx| cx.svg_renderer().clone());
        for source in [
            "<svg><image href='file:///private/image.png'/></svg>",
            "<svg><script>bad()</script></svg>",
            "<svg><foreignObject/></svg>",
            "<svg><use href='https://example.com/icon.svg#id'/></svg>",
            "<svg><style>@import 'https://example.com/style.css';</style></svg>",
            "<!DOCTYPE svg [<!ENTITY x SYSTEM 'file:///private'>]><svg>&x;</svg>",
            "<html/>",
        ] {
            assert!(validate_svg(source.as_bytes()).is_err(), "{source}");
        }
        let path = root.path().join("bad.png");
        std::fs::write(&path, b"not an image").unwrap();
        assert!(normalize(&path, &renderer).is_err());
        std::fs::write(&path, vec![0; 8 * 1024 * 1024 + 1]).unwrap();
        assert!(normalize(&path, &renderer).is_err());
        let html = root.path().join("page.html");
        std::fs::write(&html, b"<html/>").unwrap();
        assert!(normalize(&html, &renderer).is_err());
    }
}
