//! Catalog icons and player heads: downloaded with a limit, reduced to the size they are
//! drawn at, and freed when they leave the list.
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
        .text_size(crate::ui::typography::xs());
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
/// A PNG or JPEG logo can't be read in part: when CurseForge has no thumbnail and the
/// full logo goes past [`STILL_BYTES`], it is read whole up to this much and scaled down.
const WHOLE_STILL_BYTES: usize = 2 * 1024 * 1024;
/// An animated icon (an opt-in setting) reads at most this much and keeps at most
/// [`ANIMATED_FRAMES`] frames, each scaled to the icon's size.
const ANIMATED_BYTES: usize = 2 * 1024 * 1024;
pub const ANIMATED_FRAMES: usize = 120;

/// The bytes of an icon as they arrive, up to `limit`. GIF and WebP stop there
/// (their first frames come first); any other format needs the whole file, so its
/// limit grows to `whole`.
struct IconRead {
    bytes: Vec<u8>,
    limit: usize,
    whole: usize,
}
impl IconRead {
    fn new(limit: usize, whole: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
            whole: whole.max(limit),
        }
    }
    /// Adds a chunk; `true` once the file goes past its limit and was cut.
    fn push(&mut self, chunk: &[u8]) -> bool {
        let mut room = self.limit - self.bytes.len();
        if chunk.len() > room && self.limit < self.whole {
            let head: Vec<u8> = self.bytes.iter().chain(chunk).take(12).copied().collect();
            if !is_gif(&head) && !is_webp(&head) {
                self.limit = self.whole;
                room = self.limit - self.bytes.len();
            }
        }
        if chunk.len() > room {
            self.bytes.extend_from_slice(&chunk[..room]);
            return true;
        }
        self.bytes.extend_from_slice(chunk);
        false
    }
}

/// The first bytes of an icon (see [`IconRead`]), and whether the file goes on past them.
async fn icon_bytes(
    url: &str,
    limit: usize,
    whole: usize,
    seconds: u64,
) -> Result<(Vec<u8>, bool), String> {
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
    let mut read = IconRead::new(limit, whole);
    while let Some(chunk) = noxmera_core::network::next_chunk(&mut response).await? {
        if read.push(&chunk) {
            return Ok((read.bytes, true));
        }
    }
    Ok((read.bytes, false))
}

fn is_gif(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
}
fn is_webp(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP"
}
/// An animated WebP declares it in its extended header.
fn is_animated_webp(bytes: &[u8]) -> bool {
    is_webp(bytes)
        && bytes.get(12..16) == Some(b"VP8X")
        && bytes.get(20).is_some_and(|f| f & 2 != 0)
}

/// A WebP read in part ends at its last whole chunk, with the RIFF size to
/// match: its first frames come first, and a chunk cut in half fails the file.
/// EXIF and XMP go after the frames, so the header stops promising them.
fn whole_webp_chunks(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.get(12..16) == Some(b"VP8X")
        && let Some(flags) = bytes.get_mut(20)
    {
        *flags &= !0b1100;
    }
    let mut end = 12;
    while let Some(header) = bytes.get(end..end + 8) {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let next = end
            .saturating_add(8)
            .saturating_add(size)
            .saturating_add(size % 2);
        if next > bytes.len() {
            break;
        }
        end = next;
    }
    bytes.truncate(end);
    let riff = u32::try_from(end - 8).unwrap_or(u32::MAX);
    bytes[4..8].copy_from_slice(&riff.to_le_bytes());
    bytes
}

/// The icon's bytes from the smallest copy the CDN has, checked to come from it.
async fn catalog_bytes(
    url: &str,
    limit: usize,
    whole: usize,
    seconds: u64,
) -> Result<Vec<u8>, String> {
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
        Some(small) => icon_bytes(&small, limit, whole, seconds).await.ok(),
        None => None,
    };
    let (bytes, cut) = match small {
        Some(read) => read,
        None => icon_bytes(url, limit, whole, seconds).await?,
    };
    readable_part(bytes, cut)
}

/// Animated logos (GIF and WebP; on CurseForge they weigh up to several MB) are
/// read only as far as needed: the first frame, or the frames that fit. Other
/// formats need the whole file.
fn readable_part(bytes: Vec<u8>, cut: bool) -> Result<Vec<u8>, String> {
    if !cut || is_gif(&bytes) {
        Ok(bytes)
    } else if is_webp(&bytes) {
        Ok(whole_webp_chunks(bytes))
    } else {
        Err("El icono es demasiado grande".into())
    }
}

/// Small catalog icons from either official CDN; the request never carries an API key.
/// A GIF or an animated WebP shows its first frame.
pub async fn catalog_icon(url: &str) -> Result<image::RgbaImage, String> {
    let bytes = catalog_bytes(url, STILL_BYTES, WHOLE_STILL_BYTES, 20).await?;
    tokio::task::spawn_blocking(move || decode_icon(bytes, 40))
        .await
        .map_err(|_| "No se pudo leer el icono")?
}

/// Like [`catalog_icon`], but an animated GIF or WebP keeps its frames when `animate`
/// (Settings → Advanced): more memory and data, so it is off by default.
pub async fn catalog_icon_frames(url: &str, animate: bool) -> Result<Vec<image::Frame>, String> {
    if animate && let Ok(bytes) = catalog_bytes(url, ANIMATED_BYTES, ANIMATED_BYTES, 30).await {
        let frames = tokio::task::spawn_blocking(move || {
            if is_gif(&bytes) || is_animated_webp(&bytes) {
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

/// Every frame of a GIF or an animated WebP that decodes (a cut file keeps the
/// frames before the cut), at most [`ANIMATED_FRAMES`], scaled to `edge` and in BGRA.
pub(crate) fn decode_frames(bytes: Vec<u8>, edge: u32) -> Result<Vec<image::Frame>, String> {
    use image::{AnimationDecoder, ImageDecoder};
    let mut limits = Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    let error = |error: image::ImageError| error.to_string();
    let decoded = if is_webp(&bytes) {
        let mut decoder =
            image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(error)?;
        decoder.set_limits(limits).map_err(error)?;
        decoder.into_frames()
    } else {
        let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(error)?;
        decoder.set_limits(limits).map_err(error)?;
        decoder.into_frames()
    };
    let mut frames = Vec::new();
    for frame in decoded.take(ANIMATED_FRAMES) {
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
        return Err("La animación no tiene fotogramas legibles".into());
    }
    Ok(frames)
}

/// Reads any supported picture. Always over a slice: `ImageReader` compiles a copy of every
/// decoder (~0.65 MB) for each type it reads from. For PNG alone, `noxmera_core::png`.
pub(crate) fn reader(bytes: &[u8]) -> ImageReader<Cursor<&[u8]>> {
    ImageReader::new(Cursor::new(bytes))
}

pub(crate) fn decode_icon(bytes: Vec<u8>, edge: u32) -> Result<image::RgbaImage, String> {
    let mut reader = reader(&bytes)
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
    let skin = noxmera_core::png::decode(&bytes, 64, 64, 64 * 64 * 8)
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

    fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut bytes = id.to_vec();
        bytes.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            bytes.push(0);
        }
        bytes
    }
    fn u24(value: u32) -> [u8; 3] {
        let [a, b, c, _] = value.to_le_bytes();
        [a, b, c]
    }
    /// Like CurseForge's animated logos: VP8X, ANIM, one ANMF per frame and EXIF last.
    fn animated_webp(frames: u32, edge: u32) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        let mut header = vec![0b1_1010, 0, 0, 0]; // alpha, EXIF, animation
        header.extend(u24(edge - 1));
        header.extend(u24(edge - 1));
        body.extend(chunk(b"VP8X", &header));
        body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
        for index in 0..frames {
            let frame = RgbaImage::from_fn(edge, edge, |x, y| {
                let n = (x * 31 + y * 17 + index * 7) as u8;
                image::Rgba([n, n.wrapping_mul(3), index as u8, 255])
            });
            let mut still = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut still)
                .encode(&frame, edge, edge, image::ExtendedColorType::Rgba8)
                .unwrap();
            let mut payload = [0u8; 6].to_vec();
            payload.extend(u24(edge - 1));
            payload.extend(u24(edge - 1));
            payload.extend(u24(50));
            payload.push(0b10); // no blending
            payload.extend_from_slice(&still[12..]);
            body.extend(chunk(b"ANMF", &payload));
        }
        body.extend(chunk(b"EXIF", b"Exif\0\0"));
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        bytes.extend(body);
        bytes
    }

    #[test]
    fn animated_webps_read_in_part_show_their_first_frames() {
        let webp = animated_webp(6, 64);
        assert!(is_webp(&webp) && is_animated_webp(&webp));
        assert_eq!(decode_frames(webp.clone(), 40).unwrap().len(), 6);
        // Cut inside the fourth frame, as a long logo is after 256 KB.
        let cut = webp[..webp.len() * 3 / 5].to_vec();
        assert!(decode_icon(cut.clone(), 40).is_err());
        let part = readable_part(cut, true).unwrap();
        assert_eq!(
            decode_icon(part.clone(), 40).unwrap().dimensions(),
            (40, 40)
        );
        let frames = decode_frames(part, 40).unwrap();
        assert!((1..6).contains(&frames.len()), "{}", frames.len());
        // Whole files are left alone; other cut formats are still refused.
        assert_eq!(readable_part(webp.clone(), false).unwrap(), webp);
        assert!(readable_part(b"\x89PNG\r\n\x1a\n".to_vec(), true).is_err());
    }

    /// Reads `bytes` in 16 KB chunks like a download, with the still-icon limits.
    fn read_like_a_download(bytes: &[u8]) -> (Vec<u8>, bool) {
        let mut read = IconRead::new(STILL_BYTES, WHOLE_STILL_BYTES);
        for chunk in bytes.chunks(16 * 1024) {
            if read.push(chunk) {
                return (read.bytes, true);
            }
        }
        (read.bytes, false)
    }

    #[test]
    fn large_still_logos_without_a_thumbnail_are_read_whole_and_scaled() {
        // A full CurseForge logo with no thumbnail: noise keeps a 512 px PNG near 1 MB.
        let logo = RgbaImage::from_fn(512, 512, |x, y| {
            let n = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503);
            let [a, b, c, _] = n.wrapping_mul(97).to_le_bytes();
            image::Rgba([a, b, c, 255])
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(logo)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(
            png.len() > STILL_BYTES && png.len() < WHOLE_STILL_BYTES,
            "{}",
            png.len()
        );
        let (bytes, cut) = read_like_a_download(&png);
        assert!(!cut);
        assert_eq!(bytes, png);
        let icon = decode_icon(readable_part(bytes, cut).unwrap(), 40).unwrap();
        assert_eq!(icon.dimensions(), (40, 40));
        // Past the whole limit it is still cut and left to the letter.
        let mut huge = png.clone();
        huge.resize(WHOLE_STILL_BYTES + 1, 0);
        let (bytes, cut) = read_like_a_download(&huge);
        assert!(cut && bytes.len() == WHOLE_STILL_BYTES);
        assert!(readable_part(bytes, cut).is_err());
        // GIF and WebP keep stopping at the still limit: their first frames come first.
        let mut gif = animated_gif(1, 4);
        gif.resize(STILL_BYTES * 2, 0);
        let (bytes, cut) = read_like_a_download(&gif);
        assert!(cut && bytes.len() == STILL_BYTES);
        let mut webp = animated_webp(1, 4);
        webp.resize(STILL_BYTES * 2, 0);
        assert_eq!(read_like_a_download(&webp).0.len(), STILL_BYTES);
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
