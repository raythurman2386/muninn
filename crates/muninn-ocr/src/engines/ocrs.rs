//! ocrs engine: load the two ONNX models once and read RGB pixels in memory.
//!
//! Adapted from `OcrsReader` in notecraft-ocr-lab (`crates/ocr`, MIT or
//! Apache-2.0): load from files or bytes, never write private pixels to a
//! scratch file, and join pieces that share a row so a receipt line stays
//! one line. See `NOTICE.md`.
//!
//! The model weights this engine loads are CC BY-SA 4.0. See [`crate::models`].

use std::fs;
use std::path::Path;

use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};

use crate::cache::sha256_hex;
use crate::engine::{EngineId, OcrError, OcrLine, OcrOutput, RgbImage, TextReader};
use crate::models::{MODELS, ModelHealth, check_models};

/// ocrs wrapper version stored in [`EngineId`].
pub const OCRS_ENGINE_VERSION: &str = "0.14.0";

/// [`TextReader`] backed by ocrs 0.14 and the official ONNX models.
pub struct OcrsReader {
    engine: OcrEngine,
    id: EngineId,
}

impl OcrsReader {
    /// Load models from `dir` after checking size and SHA-256.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Model`] when the folder is missing, incomplete or
    /// corrupt, or when rten cannot load a file.
    pub fn from_model_dir(dir: &Path) -> Result<Self, OcrError> {
        match check_models(Some(dir)) {
            ModelHealth::Ok => {}
            other => return Err(OcrError::Model(other.describe())),
        }
        Self::from_model_files(&dir.join(MODELS[0].name), &dir.join(MODELS[1].name))
    }

    /// Load models from explicit paths. The engine id records the SHA-256
    /// hashes of the actual files loaded, so different weights never share a
    /// cache producer id even when the caller skips the catalog check.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Model`] when a file cannot be read or loaded.
    pub fn from_model_files(detection: &Path, recognition: &Path) -> Result<Self, OcrError> {
        let detection_bytes = fs::read(detection)
            .map_err(|error| OcrError::Model(format!("{}: {error}", detection.display())))?;
        let recognition_bytes = fs::read(recognition)
            .map_err(|error| OcrError::Model(format!("{}: {error}", recognition.display())))?;
        let detection_hash = sha256_hex(&detection_bytes);
        let recognition_hash = sha256_hex(&recognition_bytes);
        let detection_model = rten::Model::load(detection_bytes)
            .map_err(|error| OcrError::Model(format!("{}: {error}", detection.display())))?;
        let recognition_model = rten::Model::load(recognition_bytes)
            .map_err(|error| OcrError::Model(format!("{}: {error}", recognition.display())))?;
        Self::from_loaded(
            detection_model,
            recognition_model,
            vec![detection_hash, recognition_hash],
        )
    }

    /// Load models from bytes, for hosts that cannot open a model folder.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Model`] when the bytes are not a usable model.
    pub fn from_model_bytes(detection: &[u8], recognition: &[u8]) -> Result<Self, OcrError> {
        let detection_hash = sha256_hex(detection);
        let recognition_hash = sha256_hex(recognition);
        let detection_model = rten::Model::load(detection.to_vec())
            .map_err(|error| OcrError::Model(format!("detection: {error}")))?;
        let recognition_model = rten::Model::load(recognition.to_vec())
            .map_err(|error| OcrError::Model(format!("recognition: {error}")))?;
        Self::from_loaded(
            detection_model,
            recognition_model,
            vec![detection_hash, recognition_hash],
        )
    }

    fn from_loaded(
        detection_model: rten::Model,
        recognition_model: rten::Model,
        model_hashes: Vec<String>,
    ) -> Result<Self, OcrError> {
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection_model),
            recognition_model: Some(recognition_model),
            ..Default::default()
        })
        .map_err(|error| OcrError::Model(error.to_string()))?;
        Ok(Self {
            engine,
            id: EngineId::new("ocrs", OCRS_ENGINE_VERSION, model_hashes),
        })
    }
}

impl TextReader for OcrsReader {
    fn id(&self) -> EngineId {
        self.id.clone()
    }

    fn read(&self, image: &RgbImage) -> Result<OcrOutput, OcrError> {
        validate_rgb(image)?;
        let source = ImageSource::from_bytes(&image.pixels, (image.width, image.height))
            .map_err(|error| OcrError::Decode(error.to_string()))?;
        let input = self
            .engine
            .prepare_input(source)
            .map_err(|error| OcrError::Failed(error.to_string()))?;
        let words = self
            .engine
            .detect_words(&input)
            .map_err(|error| OcrError::Failed(error.to_string()))?;
        let lines = self.engine.find_text_lines(&input, &words);
        let texts = self
            .engine
            .recognize_text(&input, &lines)
            .map_err(|error| OcrError::Failed(error.to_string()))?;

        let width = image.width as i32;
        let height = image.height as i32;
        let clamp = |x: i32, y: i32| (x.clamp(0, width) as f32, y.clamp(0, height) as f32);
        let mut output = Vec::with_capacity(texts.len());
        for text_line in texts.into_iter().flatten() {
            let text = text_line.to_string();
            if text.trim().is_empty() {
                continue;
            }
            let [top, left, bottom, right] = text_line.bounding_rect().tlbr();
            let (left, top) = clamp(left, top);
            let (right, bottom) = clamp(right, bottom);
            output.push(OcrLine {
                text: text.trim().to_owned(),
                quad: [(left, top), (right, top), (right, bottom), (left, bottom)],
                confidence: None,
            });
        }
        Ok(OcrOutput { lines: output })
    }
}

fn validate_rgb(image: &RgbImage) -> Result<(), OcrError> {
    let expected = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or(OcrError::InvalidImage)?;
    if image.pixels.len() != expected {
        return Err(OcrError::InvalidImage);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unloadable_model_bytes_are_a_model_error() {
        match OcrsReader::from_model_bytes(b"not a model", b"still not a model") {
            Err(OcrError::Model(_)) => {}
            Err(other) => panic!("expected a model error, got {other}"),
            Ok(_) => panic!("bad model bytes must not load"),
        }
    }

    #[test]
    fn malformed_rgb_buffers_are_invalid_images() {
        let short = RgbImage {
            width: 4,
            height: 3,
            pixels: vec![0; 12],
        };
        assert_eq!(validate_rgb(&short), Err(OcrError::InvalidImage));
        let overflow = RgbImage {
            width: u32::MAX,
            height: u32::MAX,
            pixels: Vec::new(),
        };
        assert_eq!(validate_rgb(&overflow), Err(OcrError::InvalidImage));
        let valid = RgbImage {
            width: 2,
            height: 2,
            pixels: vec![0; 12],
        };
        assert!(validate_rgb(&valid).is_ok());
    }
}
