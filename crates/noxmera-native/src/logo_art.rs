//! Palette-based vector artwork; also used by the maintenance generator.
use gpui::{DevicePixels, ParsedSvg, RenderImage, SvgRenderer, SvgSize, size};
use std::{collections::BTreeMap, io::Cursor, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub background: u32,
    pub text: u32,
    pub surface: u32,
}
pub const DARK: Colors = Colors {
    background: 0x0b0b0b,
    text: 0xeeeeee,
    surface: 0x111111,
};
/// PNG sizes inside the Windows icons.
pub const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];
/// Every size stays in memory. The app draws the logo at 18 and 32 px, and macOS only
/// scales by 1 or 2; Windows and Linux also have the fractional scales, up to 300 %.
#[cfg(target_os = "macos")]
const UI_SIZES: [u32; 4] = [18, 32, 36, 64];
#[cfg(not(target_os = "macos"))]
const UI_SIZES: [u32; 14] = [18, 23, 27, 32, 36, 40, 45, 48, 54, 56, 64, 72, 80, 96];
pub struct Artwork {
    // Colors and icons feed the Windows shell icons only.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub colors: Colors,
    pub ui: BTreeMap<u32, Arc<RenderImage>>,
    #[cfg(target_os = "windows")]
    pub icons: BTreeMap<u32, Arc<[u8]>>,
}
impl Artwork {
    /// The image closest to `edge` physical pixels.
    #[allow(dead_code)] // Not used by `examples/app_icons.rs`.
    pub fn nearest(&self, edge: u32) -> Option<Arc<RenderImage>> {
        let (_, image) = self.ui.iter().min_by_key(|(size, _)| size.abs_diff(edge))?;
        Some(image.clone())
    }
}
const TEMPLATE: &str = include_str!("../../../assets/app/logo-template.svg");

fn svg(template: &str, colors: Colors) -> String {
    template
        .replace("{{background}}", &format!("#{:06x}", colors.background))
        .replace("{{text}}", &format!("#{:06x}", colors.text))
        .replace("{{surface}}", &format!("#{:06x}", colors.surface))
}
fn parse(colors: Colors, renderer: &SvgRenderer, template: &str) -> Result<ParsedSvg, String> {
    renderer
        .parse_svg(svg(template, colors).as_bytes())
        .map_err(|error| error.to_string())
}
fn render(svg: &ParsedSvg, edge: u32, renderer: &SvgRenderer) -> Result<Arc<RenderImage>, String> {
    let edge = DevicePixels(edge as i32);
    renderer
        .render_parsed(svg, SvgSize::ExactSize(size(edge, edge)))
        .map_err(|error| error.to_string())
}
pub fn bake(colors: Colors, renderer: &SvgRenderer) -> Result<Artwork, String> {
    let svg = parse(colors, renderer, TEMPLATE)?;
    let mut ui = BTreeMap::new();
    for edge in UI_SIZES {
        ui.insert(edge, render(&svg, edge, renderer)?);
    }
    Ok(Artwork {
        colors,
        ui,
        #[cfg(target_os = "windows")]
        icons: png_icons(&svg, renderer)?,
    })
}
/// The icon images of any template. Only `examples/app_icons.rs` and the tests call it.
#[allow(dead_code)]
pub fn icons(
    colors: Colors,
    renderer: &SvgRenderer,
    template: &str,
) -> Result<BTreeMap<u32, Arc<[u8]>>, String> {
    png_icons(&parse(colors, renderer, template)?, renderer)
}
fn png_icons(svg: &ParsedSvg, renderer: &SvgRenderer) -> Result<BTreeMap<u32, Arc<[u8]>>, String> {
    let mut icons = BTreeMap::new();
    for edge in SIZES {
        let rendered = render(svg, edge, renderer)?;
        let mut rgba = rendered.as_bytes(0).ok_or("Missing logo frame")?.to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let image = image::RgbaImage::from_raw(edge, edge, rgba).ok_or("Invalid logo size")?;
        let mut png = Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        icons.insert(edge, Arc::from(png.into_inner()));
    }
    Ok(icons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_preserves_original_geometry_at_every_size() {
        let original = include_str!("../../../static/icons/noxmera.svg");
        let template = TEMPLATE;
        // All paths, polygons and their order must remain exactly as supplied.
        let original_body = original[original.find("<g i:extraneous=\"self\">").unwrap()
            ..original.find("</switch>").unwrap()]
            .replace(" i:extraneous=\"self\"", "");
        let template_body = template[template.find("</style>").unwrap() + "</style>".len()
            ..template.rfind("</svg>").unwrap()]
            .trim_end();
        assert_eq!(template_body, original_body.trim_end());

        let view_box = regex::Regex::new(r#"viewBox="[^"]*""#).unwrap();
        let framed = view_box.replace(original, view_box.find(template).unwrap().as_str());
        let renderer = SvgRenderer::new(Arc::new(()));
        let source = renderer.parse_svg(framed.as_bytes()).unwrap();
        for colors in [
            DARK,
            Colors {
                background: 0xfafafa,
                text: 0x202020,
                surface: 0xf2f2f2,
            },
        ] {
            let art = bake(colors, &renderer).unwrap();
            let icons = icons(colors, &renderer, TEMPLATE).unwrap();
            for edge in SIZES.into_iter().chain(UI_SIZES) {
                let color = renderer
                    .render_parsed(
                        &source,
                        SvgSize::ExactSize(size(
                            DevicePixels(edge as i32),
                            DevicePixels(edge as i32),
                        )),
                    )
                    .unwrap();
                let alpha = |bytes: &[u8]| {
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| p[3])
                        .collect::<Vec<_>>()
                };
                let expected = alpha(color.as_bytes(0).unwrap());
                if let Some(png) = icons.get(&edge) {
                    let image = image::load_from_memory(png).unwrap().into_rgba8();
                    assert_eq!(alpha(image.as_raw()), expected, "ICO {edge}px {colors:?}");
                }
                if let Some(image) = art.ui.get(&edge) {
                    assert_eq!(
                        alpha(image.as_bytes(0).unwrap()),
                        expected,
                        "UI {edge}px {colors:?}"
                    );
                }
            }
        }
    }
}
