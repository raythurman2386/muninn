//! Engine seam: one reader turns pixels into lines of text.
//!
//! Adapted from the `PictureReader` contract in notecraft-ocr-lab
//! (`crates/ocr`, MIT or Apache-2.0): lines in reading order, boxes inside
//! the picture, an empty list when the picture has no text, and a reader
//! that any thread may call. See `NOTICE.md`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Identifies the producer of a cache entry: engine name, engine version and
/// the hashes of the models it loaded.
///
/// A model or engine upgrade changes this value, so stale derived text is
/// recomputed.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineId {
    /// Short engine name, such as `fake` or later `ocrs`.
    pub name: String,
    /// Engine or wrapper version.
    pub version: String,
    /// SHA-256 hex digests of the model files this engine loaded, if any.
    pub model_hashes: Vec<String>,
}

impl EngineId {
    /// Build an id from its three parts.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        model_hashes: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            model_hashes,
        }
    }

    /// Stable producer string stored in the cache and compared by [`crate::is_current`].
    ///
    /// Each field is length-prefixed, so a `+` or comma in the version cannot
    /// be mistaken for a model hash.
    #[must_use]
    pub fn producer_id(&self) -> String {
        let mut out = String::new();
        encode_field(&mut out, &self.name);
        encode_field(&mut out, &self.version);
        for hash in &self.model_hashes {
            encode_field(&mut out, hash);
        }
        out
    }
}

fn encode_field(out: &mut String, value: &str) {
    out.push_str(&value.len().to_string());
    out.push(':');
    out.push_str(value);
    out.push(';');
}

impl fmt::Display for EngineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.producer_id())
    }
}

/// One recognised line, with a quadrilateral in image pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcrLine {
    /// The line's text, already joined in reading order.
    pub text: String,
    /// Four corners of the line box, clockwise from the top-left.
    pub quad: [(f32, f32); 4],
    /// Engine confidence in `0.0..=1.0`, when the engine reports one.
    pub confidence: Option<f32>,
}

/// Text read from one picture.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OcrOutput {
    /// Lines in reading order. Empty when the picture has no text.
    pub lines: Vec<OcrLine>,
}

impl OcrOutput {
    /// Join line texts with newlines, the form stored in a cache entry.
    #[must_use]
    pub fn joined_text(&self) -> String {
        self.lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Packed RGB pixels, row-major, three bytes per pixel.
///
/// M1 does not decode image files. Callers (and later milestones) fill this
/// from bytes; [`crate::FakeReader`] ignores the pixels and returns its fixed lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 3` bytes, RGB order.
    pub pixels: Vec<u8>,
}

impl RgbImage {
    /// Build an image, rejecting a pixel buffer that does not match the size.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::InvalidImage`] when `pixels.len()` is not
    /// `width * height * 3`.
    pub fn from_rgb(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, OcrError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(3))
            .ok_or(OcrError::InvalidImage)?;
        if pixels.len() != expected {
            return Err(OcrError::InvalidImage);
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
}

/// Why a reader could not return text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcrError {
    /// The pixel buffer does not match the declared size.
    InvalidImage,
    /// The encoded bytes could not be decoded as an image.
    Decode(String),
    /// The image exceeds an input size limit.
    TooLarge(String),
    /// A model file is missing, corrupt or unloadable.
    Model(String),
    /// The engine failed while reading a valid picture.
    Failed(String),
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidImage => f.write_str("image pixels do not match the declared size"),
            Self::Decode(detail) => write!(f, "could not decode the image: {detail}"),
            Self::TooLarge(detail) => write!(f, "image is too large: {detail}"),
            Self::Model(detail) => write!(f, "could not load an OCR model: {detail}"),
            Self::Failed(detail) => write!(f, "OCR engine failed: {detail}"),
        }
    }
}

impl std::error::Error for OcrError {}

/// Reads text from one RGB picture.
///
/// Contract:
/// - lines are in reading order;
/// - boxes lie inside the picture;
/// - a picture with no text returns an empty list, not an error;
/// - the reader is callable from any thread.
pub trait TextReader: Send + Sync {
    /// Producer id written into cache entries this reader creates.
    fn id(&self) -> EngineId;

    /// Read `image`. An empty [`OcrOutput`] means no text was found.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError`] when the picture is unusable or the engine fails.
    fn read(&self, image: &RgbImage) -> Result<OcrOutput, OcrError>;
}
