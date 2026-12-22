//! Optional PP-OCRv5 engine.
//!
//! Runs the official PaddlePaddle mobile detection and recognition ONNX models
//! through rten. Images stay in memory. The character dictionary comes from
//! the recognition model's `inference.yml`. Nothing here downloads a model.

use std::path::Path;

use rten::Model;
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

use crate::engine::{EngineId, OcrError, OcrLine, OcrOutput, RgbImage, TextReader};
use crate::models::{ModelHealth, PADDLE_MODELS, check_paddle_models};

/// Wrapper version stored in [`EngineId`].
pub const PADDLE_ENGINE_VERSION: &str = "ppocrv5-mobile";

const DET_LIMIT: u32 = 960;
const DET_THRESH: f32 = 0.3;
const BOX_THRESH: f32 = 0.6;
const REC_HEIGHT: u32 = 48;

/// [`TextReader`] backed by PP-OCRv5 mobile ONNX models.
pub struct PaddleReader {
    detection: Model,
    recognition: Model,
    dictionary: Vec<String>,
    id: EngineId,
}

impl PaddleReader {
    /// Load the catalogued PP-OCRv5 files from `dir` after checking hashes.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Model`] when a file is missing, corrupt, or cannot
    /// be loaded.
    pub fn from_model_dir(dir: &Path) -> Result<Self, OcrError> {
        match check_paddle_models(Some(dir)) {
            ModelHealth::Ok => {}
            other => return Err(OcrError::Model(other.describe())),
        }
        let detection = Model::load_file(dir.join(PADDLE_MODELS[0].name))
            .map_err(|error| OcrError::Model(format!("detection: {error}")))?;
        let recognition = Model::load_file(dir.join(PADDLE_MODELS[1].name))
            .map_err(|error| OcrError::Model(format!("recognition: {error}")))?;
        let yaml = std::fs::read_to_string(dir.join(PADDLE_MODELS[2].name))
            .map_err(|error| OcrError::Model(format!("dictionary: {error}")))?;
        let dictionary = parse_dictionary(&yaml)?;
        let hashes = PADDLE_MODELS
            .iter()
            .map(|model| model.sha256.to_owned())
            .collect();
        Ok(Self {
            detection,
            recognition,
            dictionary,
            id: EngineId::new("paddle", PADDLE_ENGINE_VERSION, hashes),
        })
    }
}

impl TextReader for PaddleReader {
    fn id(&self) -> EngineId {
        self.id.clone()
    }

    fn read(&self, image: &RgbImage) -> Result<OcrOutput, OcrError> {
        let boxes = self.detect(image)?;
        let mut lines = Vec::new();
        for rect in boxes {
            let (text, confidence) = self.recognize(image, rect)?;
            if text.trim().is_empty() || confidence < BOX_THRESH {
                continue;
            }
            let left = rect.left as f32;
            let top = rect.top as f32;
            let right = rect.right as f32;
            let bottom = rect.bottom as f32;
            lines.push(OcrLine {
                text,
                quad: [(left, top), (right, top), (right, bottom), (left, bottom)],
                confidence: Some(confidence),
            });
        }
        sort_reading_order(&mut lines);
        Ok(OcrOutput { lines })
    }
}

/// Sort detected lines into rows by vertical overlap, then left to right.
fn sort_reading_order(lines: &mut Vec<OcrLine>) {
    let mut rows: Vec<Vec<OcrLine>> = Vec::new();
    for line in lines.drain(..) {
        let joins = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                row.iter()
                    .map(|other| vertical_overlap(other, &line))
                    .filter(|&overlap| overlap > 0.0)
                    .reduce(f32::max)
                    .map(|overlap| (index, overlap))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index);
        match joins {
            Some(index) => rows[index].push(line),
            None => rows.push(vec![line]),
        }
    }
    rows.sort_by(|a, b| row_top(a).total_cmp(&row_top(b)));
    for mut row in rows {
        row.sort_by(|a, b| a.quad[0].0.total_cmp(&b.quad[0].0));
        lines.extend(row);
    }
}

fn vertical_overlap(a: &OcrLine, b: &OcrLine) -> f32 {
    let a_top = a.quad[0].1.min(a.quad[1].1);
    let a_bottom = a.quad[2].1.max(a.quad[3].1);
    let b_top = b.quad[0].1.min(b.quad[1].1);
    let b_bottom = b.quad[2].1.max(b.quad[3].1);
    let overlap = a_bottom.min(b_bottom) - a_top.max(b_top);
    let shorter = (a_bottom - a_top).min(b_bottom - b_top).max(1.0);
    if overlap * 2.0 >= shorter {
        overlap
    } else {
        0.0
    }
}

fn row_top(row: &[OcrLine]) -> f32 {
    row.iter()
        .map(|line| line.quad[0].1.min(line.quad[1].1))
        .fold(f32::INFINITY, f32::min)
}

#[derive(Clone, Copy)]
struct Rect {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl PaddleReader {
    fn detect(&self, image: &RgbImage) -> Result<Vec<Rect>, OcrError> {
        let (resized, scale_x, scale_y) = resize_for_det(image);
        let input = det_tensor(&resized);
        let output = self
            .detection
            .run_one(input.into(), None)
            .map_err(|error| OcrError::Failed(error.to_string()))?;
        let map = NdTensor::<f32, 4>::try_from(output)
            .map_err(|error| OcrError::Failed(error.to_string()))?;
        let height = map.size(2);
        let width = map.size(3);
        let mut scores = vec![0.0f32; height * width];
        for y in 0..height {
            for x in 0..width {
                scores[y * width + x] = map[[0, 0, y, x]];
            }
        }
        let mut boxes = Vec::new();
        let mut seen = vec![false; scores.len()];
        for y in 0..height {
            for x in 0..width {
                let index = y * width + x;
                if seen[index] || scores[index] < DET_THRESH {
                    continue;
                }
                let component = flood(&scores, &mut seen, width, height, x, y);
                if component.count < 8 {
                    continue;
                }
                let mean = component.score / component.count as f32;
                if mean < BOX_THRESH {
                    continue;
                }
                let left = ((component.min_x as f32) / scale_x).floor().max(0.0) as u32;
                let top = ((component.min_y as f32) / scale_y).floor().max(0.0) as u32;
                let right = ((component.max_x as f32 + 1.0) / scale_x)
                    .ceil()
                    .min(image.width as f32) as u32;
                let bottom = ((component.max_y as f32 + 1.0) / scale_y)
                    .ceil()
                    .min(image.height as f32) as u32;
                if right > left && bottom > top {
                    boxes.push(expand(
                        Rect {
                            left,
                            top,
                            right,
                            bottom,
                        },
                        image,
                    ));
                }
            }
        }
        Ok(boxes)
    }

    fn recognize(&self, image: &RgbImage, rect: Rect) -> Result<(String, f32), OcrError> {
        let crop = crop_bgr(image, rect);
        let input = rec_tensor(&crop);
        let output = self
            .recognition
            .run_one(input.into(), None)
            .map_err(|error| OcrError::Failed(error.to_string()))?;
        let logits = NdTensor::<f32, 3>::try_from(output)
            .map_err(|error| OcrError::Failed(error.to_string()))?;
        Ok(ctc_decode(&logits, &self.dictionary))
    }
}

struct Component {
    min_x: usize,
    min_y: usize,
    max_x: usize,
    max_y: usize,
    score: f32,
    count: u32,
}

fn flood(
    scores: &[f32],
    seen: &mut [bool],
    width: usize,
    height: usize,
    start_x: usize,
    start_y: usize,
) -> Component {
    let mut stack = vec![(start_x, start_y)];
    seen[start_y * width + start_x] = true;
    let mut component = Component {
        min_x: start_x,
        min_y: start_y,
        max_x: start_x,
        max_y: start_y,
        score: 0.0,
        count: 0,
    };
    while let Some((x, y)) = stack.pop() {
        let score = scores[y * width + x];
        component.score += score;
        component.count += 1;
        component.min_x = component.min_x.min(x);
        component.min_y = component.min_y.min(y);
        component.max_x = component.max_x.max(x);
        component.max_y = component.max_y.max(y);
        let neighbours = [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ];
        for (nx, ny) in neighbours {
            if nx >= width || ny >= height {
                continue;
            }
            let index = ny * width + nx;
            if !seen[index] && scores[index] >= DET_THRESH {
                seen[index] = true;
                stack.push((nx, ny));
            }
        }
    }
    component
}

fn expand(rect: Rect, image: &RgbImage) -> Rect {
    let pad_x = ((rect.right - rect.left) / 20).max(4);
    let pad_y = ((rect.bottom - rect.top) / 2).max(8);
    Rect {
        left: rect.left.saturating_sub(pad_x),
        top: rect.top.saturating_sub(pad_y),
        right: (rect.right + pad_x).min(image.width),
        bottom: (rect.bottom + pad_y).min(image.height),
    }
}

fn resize_for_det(image: &RgbImage) -> (RgbImage, f32, f32) {
    let long = image.width.max(image.height).max(1);
    let scale = if long > DET_LIMIT {
        DET_LIMIT as f32 / long as f32
    } else {
        1.0
    };
    let mut width = ((image.width as f32 * scale).round() as u32).max(32);
    let mut height = ((image.height as f32 * scale).round() as u32).max(32);
    width = width.div_ceil(32) * 32;
    height = height.div_ceil(32) * 32;
    let resized = resize_rgb(image, width, height);
    (
        resized,
        width as f32 / image.width.max(1) as f32,
        height as f32 / image.height.max(1) as f32,
    )
}

fn resize_rgb(image: &RgbImage, width: u32, height: u32) -> RgbImage {
    let source = image::RgbImage::from_raw(image.width, image.height, image.pixels.clone())
        .expect("rgb buffer matches size");
    let resized = image::imageops::resize(
        &source,
        width,
        height,
        image::imageops::FilterType::Triangle,
    );
    RgbImage {
        width,
        height,
        pixels: resized.into_raw(),
    }
}

fn det_tensor(image: &RgbImage) -> NdTensor<f32, 4> {
    let mut data = vec![0.0f32; 3 * image.width as usize * image.height as usize];
    let plane = image.width as usize * image.height as usize;
    let mean = [0.485, 0.456, 0.406];
    let std = [0.229, 0.224, 0.225];
    for y in 0..image.height as usize {
        for x in 0..image.width as usize {
            let src = (y * image.width as usize + x) * 3;
            // The official detector expects BGR.
            let bgr = [
                image.pixels[src + 2],
                image.pixels[src + 1],
                image.pixels[src],
            ];
            for channel in 0..3 {
                let value = f32::from(bgr[channel]) / 255.0;
                data[channel * plane + y * image.width as usize + x] =
                    (value - mean[channel]) / std[channel];
            }
        }
    }
    NdTensor::from_data([1, 3, image.height as usize, image.width as usize], data)
}

struct Crop {
    width: u32,
    height: u32,
    bgr: Vec<u8>,
}

fn crop_bgr(image: &RgbImage, rect: Rect) -> Crop {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let mut bgr = vec![0u8; width as usize * height as usize * 3];
    for y in 0..height {
        for x in 0..width {
            let src = (((rect.top + y) * image.width + rect.left + x) * 3) as usize;
            let dst = ((y * width + x) * 3) as usize;
            bgr[dst] = image.pixels[src + 2];
            bgr[dst + 1] = image.pixels[src + 1];
            bgr[dst + 2] = image.pixels[src];
        }
    }
    Crop { width, height, bgr }
}

fn rec_tensor(crop: &Crop) -> NdTensor<f32, 4> {
    let resized_width = ((REC_HEIGHT as f32) * crop.width as f32 / crop.height.max(1) as f32)
        .round()
        .max(1.0) as u32;
    let width = resized_width.max(320);
    let source = image::RgbImage::from_raw(crop.width, crop.height, crop.bgr.clone())
        .expect("crop buffer matches size");
    let resized = image::imageops::resize(
        &source,
        resized_width,
        REC_HEIGHT,
        image::imageops::FilterType::Triangle,
    );
    let mut data = vec![0.0f32; 3 * width as usize * REC_HEIGHT as usize];
    let plane = width as usize * REC_HEIGHT as usize;
    for y in 0..REC_HEIGHT as usize {
        for x in 0..width as usize {
            let src = (y * resized_width as usize + x) * 3;
            if x < resized_width as usize {
                for channel in 0..3 {
                    let value = f32::from(resized.as_raw()[src + channel]) / 255.0;
                    data[channel * plane + y * width as usize + x] = (value - 0.5) / 0.5;
                }
            }
        }
    }
    NdTensor::from_data([1, 3, REC_HEIGHT as usize, width as usize], data)
}

fn ctc_decode(logits: &NdTensor<f32, 3>, dictionary: &[String]) -> (String, f32) {
    let steps = logits.size(1);
    let classes = logits.size(2);
    let mut text = String::new();
    let mut confidence = 0.0f32;
    let mut kept = 0u32;
    let mut previous = usize::MAX;
    for step in 0..steps {
        let mut best = 0usize;
        let mut best_score = f32::NEG_INFINITY;
        for class in 0..classes {
            let score = logits[[0, step, class]];
            if score > best_score {
                best_score = score;
                best = class;
            }
        }
        if best != 0
            && best != previous
            && let Some(token) = token_for(best, dictionary)
        {
            text.push_str(token);
            confidence += best_score;
            kept += 1;
        }
        previous = best;
    }
    let confidence = if kept == 0 {
        0.0
    } else {
        confidence / kept as f32
    };
    (text, confidence)
}

fn token_for(class: usize, dictionary: &[String]) -> Option<&str> {
    if class == 0 {
        return None;
    }
    if class - 1 < dictionary.len() {
        Some(dictionary[class - 1].as_str())
    } else if class == dictionary.len() + 1 {
        Some(" ")
    } else {
        None
    }
}

fn parse_dictionary(yaml: &str) -> Result<Vec<String>, OcrError> {
    let mut lines = yaml.lines();
    let mut found = false;
    let mut dictionary = Vec::new();
    for line in lines.by_ref() {
        if line.trim() == "character_dict:" {
            found = true;
            break;
        }
    }
    if !found {
        return Err(OcrError::Model(
            "recognition config has no character dictionary.".to_owned(),
        ));
    }
    for line in lines {
        let trimmed = line.trim_start();
        if let Some(entry) = trimmed.strip_prefix("- ") {
            dictionary.push(unquote(entry));
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            break;
        }
    }
    if dictionary.is_empty() {
        return Err(OcrError::Model(
            "recognition dictionary is empty.".to_owned(),
        ));
    }
    Ok(dictionary)
}

fn unquote(entry: &str) -> String {
    let entry = entry.trim_matches([' ', '\t']);
    if entry.len() >= 2 && entry.starts_with('\'') && entry.ends_with('\'') {
        entry[1..entry.len() - 1].replace("''", "'")
    } else if entry.len() >= 2 && entry.starts_with('"') && entry.ends_with('"') {
        entry[1..entry.len() - 1].to_owned()
    } else {
        entry.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_parser_reads_character_entries() {
        let yaml = "PostProcess:\n  character_dict:\n  - A\n  - ' '\n  - \"B\"\nOther: 1\n";
        let dictionary = parse_dictionary(yaml).expect("dict");
        assert_eq!(dictionary, vec!["A", " ", "B"]);
    }

    #[test]
    fn dictionary_parser_keeps_ideographic_space_entries() {
        let yaml = "character_dict:\n  - \u{3000}\n  - A\n  - ' '\nOther: 1\n";
        let dictionary = parse_dictionary(yaml).expect("dict");
        assert_eq!(dictionary, vec!["\u{3000}", "A", " "]);
    }

    #[test]
    fn same_row_fragments_sort_left_to_right_with_top_jitter() {
        let line = |text: &str, left: f32, top: f32, right: f32, bottom: f32| OcrLine {
            text: text.to_owned(),
            quad: [(left, top), (right, top), (right, bottom), (left, bottom)],
            confidence: Some(0.9),
        };
        let mut lines = vec![
            line("right", 200.0, 100.0, 300.0, 120.0),
            line("left", 10.0, 101.0, 100.0, 119.0),
            line("below", 10.0, 140.0, 100.0, 160.0),
        ];
        sort_reading_order(&mut lines);
        let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["left", "right", "below"]);
    }

    #[test]
    fn ctc_collapses_repeats_and_drops_blanks() {
        let mut data = vec![0.0f32; 4 * 3];
        // steps: A, A, blank, space. classes: blank, A, space
        let set = |data: &mut [f32], step: usize, class: usize| {
            data[step * 3 + class] = 1.0;
        };
        set(&mut data, 0, 1);
        set(&mut data, 1, 1);
        set(&mut data, 2, 0);
        set(&mut data, 3, 2);
        let logits = NdTensor::from_data([1, 4, 3], data);
        let (text, _) = ctc_decode(&logits, &["A".to_owned()]);
        assert_eq!(text, "A ");
    }
}
