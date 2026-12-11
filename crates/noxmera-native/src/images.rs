use gpui::{App, Div, Pixels, RenderImage, div, img, prelude::*, rgb};
use image::{ImageReader, Limits};
use std::{io::Cursor, sync::Arc};

pub fn catalog_tile(title: &str, image: Option<&Arc<RenderImage>>, size: Pixels, cx: &App) -> Div {
    let tile = div()
        .size(size)
        .flex_shrink_0()
        .overflow_hidden()
        .bg(rgb(crate::theme::palette(cx).selection))
        .flex()
        .items_center()
        .justify_center()
        .text_xs();
    if let Some(image) = image {
        tile.child(img(image.clone()).size_full())
    } else {
        tile.child(title.chars().next().unwrap_or('?').to_string())
    }
}

/// Frees an image from every window's atlas. GPUI queues the window being
/// updated until its update ends, and keeps a tile still on screen until the
/// first frame that no longer paints it.
pub fn release(image: std::sync::Arc<gpui::RenderImage>, cx: &mut gpui::App) {
    cx.drop_image(image, None);
}

/// Keep only the viewport plus a small overscan, independent of pages visited.
pub fn retained_range(visible: std::ops::Range<usize>, len: usize) -> std::ops::Range<usize> {
    if visible.is_empty() {
        return 0..len.min(8);
    }
    visible.start.saturating_sub(3).min(len)..visible.end.saturating_add(3).min(len)
}

/// CurseForge logos come as 256×256 PNGs (40–100 KB, about half a second each);
/// its CDN also serves the same thumbnail at 64×64 (about 10 KB), enough for a
/// 40 px icon. Other sizes do not exist, so only this exact form is changed.
fn smaller_thumbnail(url: &gpui::http_client::Url) -> Option<String> {
    if url.host_str() != Some("media.forgecdn.net") {
        return None;
    }
    let parts: Vec<&str> = url.path_segments()?.collect();
    match parts.as_slice() {
        ["avatars", "thumbnails", first, second, "256", "256", file] => {
            let mut small = url.clone();
            small.set_path(&format!(
                "/avatars/thumbnails/{first}/{second}/64/64/{file}"
            ));
            Some(small.to_string())
        }
        _ => None,
    }
}

/// A still icon reads at most this much; a GIF only needs its first frame from it.
const STILL_BYTES: usize = 256 * 1024;
/// An animated icon (an opt-in setting) reads at most this much and keeps at most
/// [`ANIMATED_FRAMES`] frames, each scaled to the icon's size.
const ANIMATED_BYTES: usize = 2 * 1024 * 1024;
pub const ANIMATED_FRAMES: usize = 120;

/// The first `limit` bytes of an icon, and whether the file goes on past them.
async fn icon_bytes(url: &str, limit: usize, seconds: u64) -> Result<(Vec<u8>, bool), String> {
    let mut response = noxmera_core::network::client()
        .get(url)
        .timeout(std::time::Duration::from_secs(seconds))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("El servidor respondió HTTP {status}"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = noxmera_core::network::next_chunk(&mut response).await? {
        let room = limit - bytes.len();
        if chunk.len() > room {
            bytes.extend_from_slice(&chunk[..room]);
            return Ok((bytes, true));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((bytes, false))
}

fn is_gif(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
}

/// The icon's bytes from the smallest copy the CDN has, checked to come from it.
async fn catalog_bytes(url: &str, limit: usize, seconds: u64) -> Result<Vec<u8>, String> {
    let parsed = url
        .parse::<gpui::http_client::Url>()
        .map_err(|_| "URL de icono inválida")?;
    let host = parsed.host_str().unwrap_or_default();
    if parsed.scheme() != "https"
        || !(host == "cdn.modrinth.com" || host.ends_with(".forgecdn.net"))
    {
        return Err("Icono fuera del CDN del catálogo".into());
    }
    let small = match smaller_thumbnail(&parsed) {
        Some(small) => icon_bytes(&small, limit, seconds).await.ok(),
        None => None,
    };
    let (bytes, cut) = match small {
        Some(read) => read,
        None => icon_bytes(url, limit, seconds).await?,
    };
    // Animated GIFs (CurseForge logos weigh up to several MB) are read only as far
    // as needed: the first frame, or the frames that fit. Other formats need it all.
    if cut && !is_gif(&bytes) {
        return Err("El icono es demasiado grande".into());
    }
    Ok(bytes)
}

/// Small catalog icons from either official CDN; the request never carries an API key.
/// A GIF shows its first frame.
pub async fn catalog_icon(url: &str) -> Result<image::RgbaImage, String> {
    let bytes = catalog_bytes(url, STILL_BYTES, 10).await?;
    tokio::task::spawn_blocking(move || decode_icon(bytes, 40))
        .await
        .map_err(|_| "No se pudo leer el icono")?
}

/// Like [`catalog_icon`], but an animated GIF keeps its frames when `animate`
/// (Settings → Advanced): more memory and data, so it is off by default.
pub async fn catalog_icon_frames(url: &str, animate: bool) -> Result<Vec<image::Frame>, String> {
    if animate && let Ok(bytes) = catalog_bytes(url, ANIMATED_BYTES, 30).await {
        let frames = tokio::task::spawn_blocking(move || {
            if is_gif(&bytes) {
                decode_frames(bytes, 40)
            } else {
                decode_icon(bytes, 40).map(|image| vec![image::Frame::new(image)])
            }
        })
        .await
        .map_err(|_| "No se pudo leer el icono")?;
        if frames.is_ok() {
            return frames;
        }
    }
    Ok(vec![image::Frame::new(catalog_icon(url).await?)])
}

/// Every frame of a GIF that decodes (a cut file keeps the frames before the
/// cut), at most [`ANIMATED_FRAMES`], scaled to `edge` and in BGRA.
pub(crate) fn decode_frames(bytes: Vec<u8>, edge: u32) -> Result<Vec<image::Frame>, String> {
    use image::{AnimationDecoder, ImageDecoder};
    let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .map_err(|error| error.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    decoder
        .set_limits(limits)
        .map_err(|error| error.to_string())?;
    let mut frames = Vec::new();
    for frame in decoder.into_frames().take(ANIMATED_FRAMES) {
        let Ok(frame) = frame else {
            break;
        };
        let delay = frame.delay();
        let mut small = image::DynamicImage::ImageRgba8(frame.into_buffer())
            .thumbnail(edge, edge)
            .into_rgba8();
        for pixel in small.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        frames.push(image::Frame::from_parts(small, 0, 0, delay));
    }
    if frames.is_empty() {
        return Err("El GIF no tiene fotogramas legibles".into());
    }
    Ok(frames)
}

pub(crate) fn decode_icon(bytes: Vec<u8>, edge: u32) -> Result<image::RgbaImage, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = Limits::default();
    // Some embedded mod icons (including Iris) exceed 512 px. Bound decoding
    // independently of the tiny thumbnail retained in the viewport cache.
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|error| error.to_string())?;
    let mut rgba = image.thumbnail(edge, edge).into_rgba8();
    // GPUI's RenderImage expects BGRA pixels.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(rgba)
}

/// Fetch the saved Minecraft skin directly from Mojang, retaining only its face.
pub async fn player_head(url: &str) -> Result<image::RgbaImage, String> {
    let mut parsed = url
        .parse::<gpui::http_client::Url>()
        .map_err(|_| "La URL de la skin no es válida")?;
    if !matches!(parsed.scheme(), "https" | "http")
        || parsed.host_str() != Some("textures.minecraft.net")
        || !parsed.path().starts_with("/texture/")
    {
        return Err("La skin no procede de Mojang".into());
    }
    parsed
        .set_scheme("https")
        .map_err(|_| "URL de skin inválida")?;
    let request = noxmera_core::network::client()
        .get(parsed.as_str())
        .timeout(std::time::Duration::from_secs(10));
    let bytes = noxmera_core::network::response_bytes(request, 128 * 1024).await?;
    tokio::task::spawn_blocking(move || decode_head(bytes))
        .await
        .map_err(|_| "No se pudo decodificar la cabeza")?
}

fn decode_head(bytes: Vec<u8>) -> Result<image::RgbaImage, String> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(64);
    limits.max_image_height = Some(64);
    limits.max_alloc = Some(64 * 64 * 8);
    reader.limits(limits);
    let skin = reader
        .decode()
        .map_err(|_| "Skin PNG inválida")?
        .into_rgba8();
    if skin.width() != 64 || !matches!(skin.height(), 32 | 64) {
        return Err("Dimensiones de skin inválidas".into());
    }
    let mut face = image::imageops::crop_imm(&skin, 8, 8, 8, 8).to_image();
    let hat = image::imageops::crop_imm(&skin, 40, 8, 8, 8).to_image();
    image::imageops::overlay(&mut face, &hat, 0, 0);
    let mut face = image::imageops::resize(&face, 32, 32, image::imageops::FilterType::Nearest);
    for pixel in face.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(face)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, RgbaImage};

    #[gpui::test]
    fn eviction_reaches_the_window_currently_being_updated(cx: &mut gpui::TestAppContext) {
        use gpui::{IntoElement, prelude::*, px};
        let window = cx.add_empty_window();
        // Repeated navigation/scroll must not leave each previous image in the atlas.
        for _ in 0..100 {
            let image = std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(
                RgbaImage::new(32, 32),
            )]));
            window.draw(
                gpui::point(px(0.), px(0.)),
                gpui::size(px(32.), px(32.)),
                |_, _| gpui::img(image.clone()).size_full().into_any_element(),
            );
            window.update(|window, cx| {
                assert!(window.has_image_atlas_entry(&image));
                release(image.clone(), cx);
            });
            // GPUI keeps a tile painted in the last frame until a frame without it.
            window.draw(
                gpui::point(px(0.), px(0.)),
                gpui::size(px(32.), px(32.)),
                |_, _| gpui::div().into_any_element(),
            );
            window.update(|window, _| {
                assert!(!window.has_image_atlas_entry(&image));
            });
        }
    }

    #[test]
    fn thumbnail_work_stays_near_viewport_even_after_long_scroll() {
        assert_eq!(retained_range(0..0, 20), 0..8);
        assert_eq!(retained_range(0..6, 20), 0..9);
        assert_eq!(retained_range(1000..1006, 1020), 997..1009);
        assert_eq!(retained_range(19..20, 20), 16..20);
        assert_eq!(retained_range(20..25, 0), 0..0);
    }

    fn animated_gif(frames: usize, edge: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            encoder
                .set_repeat(image::codecs::gif::Repeat::Infinite)
                .unwrap();
            for index in 0..frames {
                // Noise keeps each frame from compressing to nothing.
                let frame = RgbaImage::from_fn(edge, edge, |x, y| {
                    let n = (x * 31 + y * 17 + index as u32 * 7) as u8;
                    image::Rgba([n, n.wrapping_mul(3), index as u8, 255])
                });
                encoder
                    .encode_frame(image::Frame::from_parts(
                        frame,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(50, 1),
                    ))
                    .unwrap();
            }
        }
        bytes
    }

    #[test]
    fn gifs_show_their_first_frame_from_a_cut_file_or_every_frame_when_animated() {
        let gif = animated_gif(10, 64);
        assert!(is_gif(&gif));
        // Still icons read only the start of a large GIF: the first frame is enough.
        let cut = gif[..gif.len() / 3].to_vec();
        let still = decode_icon(cut.clone(), 40).unwrap();
        assert_eq!(still.dimensions(), (40, 40));
        // Animated: every frame, scaled; a cut file keeps the frames before the cut.
        let frames = decode_frames(gif, 40).unwrap();
        assert_eq!(frames.len(), 10);
        assert!(
            frames
                .iter()
                .all(|frame| frame.buffer().dimensions() == (40, 40))
        );
        let partial = decode_frames(cut, 40).unwrap();
        assert!(!partial.is_empty() && partial.len() < 10);
        // Long animations are bounded.
        let long = decode_frames(animated_gif(ANIMATED_FRAMES + 10, 4), 40).unwrap();
        assert_eq!(long.len(), ANIMATED_FRAMES);
        assert!(decode_frames(b"GIF89a".to_vec(), 40).is_err());
    }

    #[test]
    fn curseforge_logos_use_the_64_px_thumbnail() {
        let small = |url: &str| smaller_thumbnail(&url.parse().unwrap());
        assert_eq!(
            small("https://media.forgecdn.net/avatars/thumbnails/727/100/256/256/638080208599452100.png")
                .as_deref(),
            Some("https://media.forgecdn.net/avatars/thumbnails/727/100/64/64/638080208599452100.png")
        );
        // Only CurseForge's 256 px thumbnails: anything else is requested as given.
        assert_eq!(
            small("https://media.forgecdn.net/avatars/727/100/638080208599452100.png"),
            None
        );
        assert_eq!(
            small("https://media.forgecdn.net/avatars/thumbnails/1/2/128/128/a.png"),
            None
        );
        assert_eq!(
            small("https://cdn.modrinth.com/avatars/thumbnails/1/2/256/256/a.png"),
            None
        );
    }

    #[test]
    fn rejects_large_dimensions_and_bounds_rendered_thumbnail() {
        for (size, valid) in [(256, true), (620, true), (1024, true), (2049, false)] {
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(RgbaImage::new(size, size))
                .write_to(&mut bytes, ImageFormat::Png)
                .unwrap();
            let result = decode_icon(bytes.into_inner(), 40);
            if valid {
                let image = result.unwrap();
                assert!(image.width() <= 40 && image.height() <= 40);
                assert!(image.len() <= 40_usize * 40_usize * 4);
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn head_extracts_face_and_transparent_hat_with_bounded_bgra_pixels() {
        let mut skin = RgbaImage::new(64, 64);
        skin.put_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
        skin.put_pixel(41, 8, image::Rgba([40, 50, 60, 255]));
        let mut bytes = Cursor::new(Vec::new());
        skin.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let head = decode_head(bytes.into_inner()).unwrap();
        assert_eq!(head.dimensions(), (32, 32));
        assert_eq!(head.get_pixel(0, 0).0, [30, 20, 10, 255]);
        assert_eq!(head.get_pixel(4, 0).0, [60, 50, 40, 255]);
        assert_eq!(head.len(), 4096);
        let mut invalid = Cursor::new(Vec::new());
        RgbaImage::new(128, 128)
            .write_to(&mut invalid, ImageFormat::Png)
            .unwrap();
        assert!(decode_head(invalid.into_inner()).is_err());
    }
}
