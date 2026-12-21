//! Decode image bytes to RGB in memory.
//!
//! Private attachment bytes never land in a scratch file. Size limits reject
//! oversized inputs before and during decode. EXIF orientation is applied so
//! a phone photo is read the way it is displayed.

use std::io::Cursor;

use image::{ImageDecoder, ImageReader, Limits};

use crate::engine::{OcrError, RgbImage};

/// Largest encoded image accepted, matching the vault attachment sync cap.
pub const MAX_INPUT_BYTES: usize = 20 * 1024 * 1024;

/// Largest width or height accepted, in pixels.
pub const MAX_DIMENSION: u32 = 8_192;

/// Largest decoded pixel count accepted (`width * height`).
pub const MAX_PIXELS: u64 = 32_000_000;

/// Decode `bytes` to packed RGB, applying EXIF orientation.
///
/// # Errors
///
/// Returns [`OcrError::TooLarge`] when the encoded bytes or decoded size
/// exceed the limits, and [`OcrError::Decode`] when the bytes are not a
/// supported image.
pub fn decode_rgb(bytes: &[u8]) -> Result<RgbImage, OcrError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(OcrError::TooLarge(format!(
            "encoded image is {} bytes, limit is {MAX_INPUT_BYTES}",
            bytes.len()
        )));
    }

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| OcrError::Decode(error.to_string()))?;
    reader.limits(decode_limits());

    let mut decoder = reader
        .into_decoder()
        .map_err(|error| OcrError::Decode(error.to_string()))?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height)?;
    let orientation = decoder
        .orientation()
        .map_err(|error| OcrError::Decode(error.to_string()))?;
    let mut image = image::DynamicImage::from_decoder(decoder)
        .map_err(|error| OcrError::Decode(error.to_string()))?;
    image.apply_orientation(orientation);
    let rgb = image.into_rgb8();
    let (width, height) = rgb.dimensions();
    check_dimensions(width, height)?;
    RgbImage::from_rgb(width, height, rgb.into_raw())
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_PIXELS.saturating_mul(4));
    limits
}

fn check_dimensions(width: u32, height: u32) -> Result<(), OcrError> {
    if width == 0 || height == 0 {
        return Err(OcrError::Decode("image has a zero dimension".to_owned()));
    }
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(OcrError::TooLarge(format!(
            "image is {width}x{height}, limit is {MAX_DIMENSION} on each side"
        )));
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > MAX_PIXELS {
        return Err(OcrError::TooLarge(format!(
            "image has {pixels} pixels, limit is {MAX_PIXELS}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_reads_the_hello_fixture_in_memory() {
        let bytes = include_bytes!("../tests/fixtures/hello.png");
        let image = decode_rgb(bytes).expect("decode fixture");
        assert_eq!((image.width, image.height), (640, 160));
        assert_eq!(image.pixels.len(), 640 * 160 * 3);
    }

    #[test]
    fn oversized_encoded_bytes_are_rejected_before_decode() {
        let bytes = vec![0; MAX_INPUT_BYTES + 1];
        let error = decode_rgb(&bytes).expect_err("too large");
        assert!(matches!(error, OcrError::TooLarge(_)));
    }

    #[test]
    fn garbage_bytes_are_a_decode_error() {
        let error = decode_rgb(b"not an image").expect_err("garbage");
        assert!(matches!(error, OcrError::Decode(_)));
    }
}
