//! ocrs engine: load the two ONNX models once and read RGB pixels in memory.
//!
//! Adapted from `OcrsReader` in notecraft-ocr-lab (`crates/ocr`, MIT or
//! Apache-2.0): load from files or bytes, never write private pixels to a
//! scratch file, and join pieces that share a row so a receipt line stays
//! one line. See `NOTICE.md`.
//!
//! The model weights this engine loads are CC BY-SA 4.0. See [`crate::models`].

use std::path::Path;

use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};

use crate::engine::{EngineId, OcrError, OcrLine, OcrOutput, RgbImage, TextReader};
use crate::models::{MODELS, ModelHealth, catalog_hashes, check_models};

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

    /// Load models from explicit paths. Does not re-check catalog hashes, so
    /// tests can point at a folder the caller already verified.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Model`] when a file cannot be loaded.
    pub fn from_model_files(detection: &Path, recognition: &Path) -> Result<Self, OcrError> {
        let detection_model = rten::Model::load_file(detection)
            .map_err(|error| OcrError::Model(format!("{}: {error}", detection.display())))?;
        let recognition_model = rten::Model::load_file(recognition)
            .map_err(|error| OcrError::Model(format!("{}: {error}", recognition.display())))?;
        Self::from_loaded(detection_model, recognition_model)
    }

    /// Load models from bytes, for hosts that cannot open a model folder.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Model`] when the bytes are not a usable model.
    pub fn from_model_bytes(detection: &[u8], recognition: &[u8]) -> Result<Self, OcrError> {
        let detection_model = rten::Model::load(detection.to_vec())
            .map_err(|error| OcrError::Model(format!("detection: {error}")))?;
        let recognition_model = rten::Model::load(recognition.to_vec())
            .map_err(|error| OcrError::Model(format!("recognition: {error}")))?;
        Self::from_loaded(detection_model, recognition_model)
    }

    fn from_loaded(
        detection_model: rten::Model,
        recognition_model: rten::Model,
    ) -> Result<Self, OcrError> {
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection_model),
            recognition_model: Some(recognition_model),
            ..Default::default()
        })
        .map_err(|error| OcrError::Failed(error.to_string()))?;
        Ok(Self {
            engine,
            id: EngineId::new("ocrs", OCRS_ENGINE_VERSION, catalog_hashes()),
        })
    }
}

impl TextReader for OcrsReader {
    fn id(&self) -> EngineId {
        self.id.clone()
    }

    fn read(&self, image: &RgbImage) -> Result<OcrOutput, OcrError> {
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

        let mut pieces = Vec::new();
        for text_line in texts.into_iter().flatten() {
            let text = text_line.to_string();
            if text.trim().is_empty() {
                continue;
            }
            let [top, left, bottom, right] = text_line.bounding_rect().tlbr();
            pieces.push(Piece {
                text: text.trim().to_owned(),
                left,
                top,
                right,
                bottom,
            });
        }

        let width = image.width as i32;
        let height = image.height as i32;
        let clamp = |x: i32, y: i32| (x.clamp(0, width) as f32, y.clamp(0, height) as f32);
        let mut output = Vec::new();
        for row in group_rows(pieces) {
            let (left, top) = clamp(row.left, row.top);
            let (right, bottom) = clamp(row.right, row.bottom);
            output.push(OcrLine {
                text: row.text,
                quad: [(left, top), (right, top), (right, bottom), (left, bottom)],
                confidence: None,
            });
        }
        Ok(OcrOutput { lines: output })
    }
}

struct Piece {
    text: String,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

fn group_rows(mut pieces: Vec<Piece>) -> Vec<Piece> {
    pieces.sort_by_key(|piece| (piece.top, piece.left));
    let mut rows: Vec<Vec<Piece>> = Vec::new();
    for piece in pieces {
        let joins = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                row.iter()
                    .filter(|other| overlaps_vertically(other, &piece))
                    .map(|other| overlap_amount(other, &piece))
                    .max()
                    .map(|amount| (index, amount))
            })
            .max_by_key(|&(_, amount)| amount)
            .map(|(index, _)| index);
        match joins {
            Some(index) => rows[index].push(piece),
            None => rows.push(vec![piece]),
        }
    }
    rows.into_iter()
        .map(|mut row| {
            row.sort_by_key(|piece| piece.left);
            Piece {
                text: row
                    .iter()
                    .map(|piece| piece.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                left: row.iter().map(|piece| piece.left).min().unwrap_or(0),
                top: row.iter().map(|piece| piece.top).min().unwrap_or(0),
                right: row.iter().map(|piece| piece.right).max().unwrap_or(0),
                bottom: row.iter().map(|piece| piece.bottom).max().unwrap_or(0),
            }
        })
        .collect()
}

fn overlap_amount(a: &Piece, b: &Piece) -> i32 {
    a.bottom.min(b.bottom) - a.top.max(b.top)
}

fn overlaps_vertically(a: &Piece, b: &Piece) -> bool {
    let overlap = overlap_amount(a, b);
    let shorter = (a.bottom - a.top).min(b.bottom - b.top).max(1);
    overlap * 2 >= shorter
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
    fn pieces_on_the_same_row_join_left_to_right() {
        let rows = group_rows(vec![
            Piece {
                text: "6.00".to_owned(),
                left: 200,
                top: 12,
                right: 240,
                bottom: 30,
            },
            Piece {
                text: "Sourdough".to_owned(),
                left: 10,
                top: 10,
                right: 150,
                bottom: 32,
            },
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "Sourdough 6.00");
    }
}
