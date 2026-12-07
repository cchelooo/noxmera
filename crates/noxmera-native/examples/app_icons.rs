//! Regenerate application artwork from the owner's SVG, without opening a window.
//! cargo run --locked -p noxmera-native --example app_icons
use gpui::{DevicePixels, SvgRenderer, SvgSize, size};
use image::{ImageFormat, RgbaImage};
use std::{fs, io::Cursor, path::PathBuf, sync::Arc};
#[allow(dead_code)]
#[path = "../src/logo_art.rs"]
mod logo_art;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = fs::read_to_string(root.join("static/icons/noxmera.svg"))?;
    let tree = usvg::Tree::from_data(source.as_bytes(), &usvg::Options::default())?;
    let bounds = tree.root().abs_stroke_bounding_box();
    // Fill 95% of the icon square without changing the artwork's aspect ratio.
    let side = bounds.width().max(bounds.height()) / 0.95;
    let view_box = format!(
        "viewBox=\"{} {} {side} {side}\"",
        bounds.x() + (bounds.width() - side) / 2.,
        bounds.y() + (bounds.height() - side) / 2.
    );
    let pattern = regex::Regex::new(r#"viewBox="[^"]*""#)?;
    if !pattern.is_match(&source) {
        return Err("Source SVG needs a viewBox".into());
    }
    let source = pattern.replacen(&source, 1, view_box);
    let body_start = source
        .find("<g i:extraneous=\"self\">")
        .ok_or("Missing SVG artwork group")?;
    let body_end = source.find("</switch>").ok_or("Missing SVG artwork end")?;
    let body = source[body_start..body_end].replace(" i:extraneous=\"self\"", "");
    // Only the original #343435 outline becomes text. Colored faces use the
    // background, while secondary tones/highlights use the panel surface.
    let roles = [
        "text",
        "surface",
        "surface",
        "background",
        "background",
        "background",
        "background",
        "surface",
        "background", // st8: the X face stays dark; highlights/edges keep their roles.
        "surface",
        "background",
        "background",
        "background",
        "surface",
        "background",
        "surface",
        "background",
        "surface",
        "background",
        "surface",
        "surface",
        "surface",
        "background",
        "surface",
        "surface",
        "background",
        "surface",
        "background",
    ];
    let css = roles
        .iter()
        .enumerate()
        .map(|(index, role)| format!(".st{index}{{fill:{{{{{role}}}}};}}\n"))
        .collect::<String>();
    let framing = pattern.find(&source).unwrap().as_str();
    let template = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" {framing}><style>{css}</style>{body}</svg>\n"
    );
    fs::write(root.join("assets/app/logo-template.svg"), &template)?;
    let renderer = SvgRenderer::new(Arc::new(()));
    let mono = logo_art::bake_template(logo_art::DARK, &renderer, &template)?;
    fs::write(
        root.join("assets/app/logo-monochrome.png"),
        &mono.icons[&128],
    )?;
    let svg = renderer.parse_svg(source.as_bytes())?;
    let render = |edge: u32| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let rendered = renderer.render_parsed(
            &svg,
            SvgSize::ExactSize(size(DevicePixels(edge as i32), DevicePixels(edge as i32))),
        )?;
        let mut rgba = rendered.as_bytes(0).unwrap().to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2); // GPUI returns straight-alpha BGRA.
        }
        let image = RgbaImage::from_raw(edge, edge, rgba).unwrap();
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png)?;
        Ok(png.into_inner())
    };
    fs::write(root.join("assets/app/icon.png"), render(1024)?)?;
    fs::write(root.join("assets/app/logo.png"), render(128)?)?;

    // PNG-backed ICO directory, with independent rasterization at every size.
    let sizes = [16_u32, 20, 24, 32, 40, 48, 64, 128, 256];
    for (monochrome, path) in [
        (false, "assets/app/icon.ico"),
        (true, "assets/app/icon-monochrome.ico"),
    ] {
        let frames = sizes.map(|edge| {
            if monochrome {
                mono.icons[&edge].to_vec()
            } else {
                render(edge).unwrap()
            }
        });
        let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
        let mut offset = 6 + 16 * sizes.len() as u32;
        for (edge, frame) in sizes.iter().zip(&frames) {
            ico.extend_from_slice(&[*edge as u8, *edge as u8, 0, 0]);
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.extend_from_slice(&32_u16.to_le_bytes());
            ico.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset.to_le_bytes());
            offset += frame.len() as u32;
        }
        for frame in frames {
            ico.extend_from_slice(&frame);
        }
        fs::write(root.join(path), ico)?;
    }

    let mut entries = Vec::new();
    for (kind, edge) in [
        (b"icp4", 16),
        (b"icp5", 32),
        (b"icp6", 64),
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ] {
        let png = render(edge)?;
        entries.extend_from_slice(kind);
        entries.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
        entries.extend_from_slice(&png);
    }
    let mut icns = b"icns".to_vec();
    icns.extend_from_slice(&(entries.len() as u32 + 8).to_be_bytes());
    icns.extend_from_slice(&entries);
    fs::write(root.join("assets/app/icon.icns"), icns)?;
    println!(
        "Generated tightly framed PNG, header logo, color/monochrome ICO and ICNS from static/icons/noxmera.svg"
    );
    Ok(())
}
