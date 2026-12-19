//! Palette-based vector artwork; also used by the maintenance generator.
use gpui::{DevicePixels, RenderImage, SvgRenderer, SvgSize, size};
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
pub const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const UI_SIZES: [u32; 17] = [
    18, 23, 27, 32, 36, 40, 41, 45, 48, 54, 56, 64, 72, 80, 96, 112, 128,
];
pub struct Artwork {
    // Colors and icons feed the Windows shell icons only.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub colors: Colors,
    pub header: Arc<RenderImage>,
    pub ui: BTreeMap<u32, Arc<RenderImage>>,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub icons: BTreeMap<u32, Arc<[u8]>>,
}
fn svg(template: &str, colors: Colors) -> String {
    template
        .replace("{{background}}", &format!("#{:06x}", colors.background))
        .replace("{{text}}", &format!("#{:06x}", colors.text))
        .replace("{{surface}}", &format!("#{:06x}", colors.surface))
}
pub fn bake(colors: Colors, renderer: &SvgRenderer) -> Result<Artwork, String> {
    bake_template(
        colors,
        renderer,
        include_str!("../../../assets/app/logo-template.svg"),
    )
}
pub fn bake_template(
    colors: Colors,
    renderer: &SvgRenderer,
    template: &str,
) -> Result<Artwork, String> {
    let parsed = renderer
        .parse_svg(svg(template, colors).as_bytes())
        .map_err(|error| error.to_string())?;
    let header = renderer
        .render_parsed(
            &parsed,
            SvgSize::ExactSize(size(DevicePixels(128), DevicePixels(128))),
        )
        .map_err(|error| error.to_string())?;
    let mut ui = BTreeMap::new();
    for edge in UI_SIZES {
        ui.insert(
            edge,
            renderer
                .render_parsed(
                    &parsed,
                    SvgSize::ExactSize(size(DevicePixels(edge as i32), DevicePixels(edge as i32))),
                )
                .map_err(|error| error.to_string())?,
        );
    }
    let mut icons = BTreeMap::new();
    for edge in SIZES {
        let rendered = renderer
            .render_parsed(
                &parsed,
                SvgSize::ExactSize(size(DevicePixels(edge as i32), DevicePixels(edge as i32))),
            )
            .map_err(|error| error.to_string())?;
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
    Ok(Artwork {
        colors,
        header,
        ui,
        icons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_preserves_original_geometry_at_every_size() {
        let original = include_str!("../../../static/icons/noxmera.svg");
        let template = include_str!("../../../assets/app/logo-template.svg");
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
                if let Some(png) = art.icons.get(&edge) {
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
                if edge == 128 {
                    assert_eq!(alpha(art.header.as_bytes(0).unwrap()), expected);
                }
            }
        }
    }
}
