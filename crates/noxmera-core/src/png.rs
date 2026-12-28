//! Bounded PNG decoding. `image::ImageReader` brings every format GPUI turns on (WebP, TIFF,
//! EXR…) into each crate that uses it, about 0.65 MB of code per reader type; the files read
//! here are always PNG.
use image::{DynamicImage, ImageDecoder, ImageResult, Limits, codecs::png::PngDecoder};
use std::io::Cursor;

pub fn decode(
    bytes: &[u8],
    max_width: u32,
    max_height: u32,
    max_alloc: u64,
) -> ImageResult<DynamicImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_width);
    limits.max_image_height = Some(max_height);
    limits.max_alloc = Some(max_alloc);
    let mut decoder = PngDecoder::with_limits(Cursor::new(bytes), limits.clone())?;
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    DynamicImage::from_decoder(decoder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageError, ImageFormat, RgbaImage};

    #[test]
    fn limits_and_other_formats_are_rejected() {
        let encode = |format| {
            let mut out = Cursor::new(Vec::new());
            RgbaImage::from_pixel(40, 20, image::Rgba([1, 2, 3, 255]))
                .write_to(&mut out, format)
                .unwrap();
            out.into_inner()
        };
        let png = encode(ImageFormat::Png);
        let image = decode(&png, 40, 20, 40 * 20 * 4).unwrap();
        assert_eq!((image.width(), image.height()), (40, 20));
        for (width, height, alloc) in [(39, 20, 1 << 20), (40, 19, 1 << 20), (40, 20, 40 * 20)] {
            let error = decode(&png, width, height, alloc).unwrap_err();
            assert!(matches!(error, ImageError::Limits(_)), "{error}");
        }
        assert!(decode(&png[..png.len() / 2], 40, 20, 1 << 20).is_err());
        assert!(decode(b"GIF89a", 40, 20, 1 << 20).is_err());
    }
}
