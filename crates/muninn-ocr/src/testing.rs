//! Test double that returns fixed lines and counts calls.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::engine::{EngineId, OcrError, OcrLine, OcrOutput, RgbImage, TextReader};

/// A [`TextReader`] that ignores pixels and returns a fixed set of lines.
///
/// Tests use [`FakeReader::calls`] to prove a skipped source never reaches
/// the engine.
#[derive(Debug)]
pub struct FakeReader {
    id: EngineId,
    lines: Vec<OcrLine>,
    calls: AtomicUsize,
}

impl FakeReader {
    /// A reader named `fake` version `1` that returns `lines` on every call.
    #[must_use]
    pub fn new(lines: Vec<OcrLine>) -> Self {
        Self::with_id(EngineId::new("fake", "1", Vec::new()), lines)
    }

    /// A reader with an explicit producer id, so tests can change the producer.
    #[must_use]
    pub fn with_id(id: EngineId, lines: Vec<OcrLine>) -> Self {
        Self {
            id,
            lines,
            calls: AtomicUsize::new(0),
        }
    }

    /// How many times [`TextReader::read`] has been called.
    #[must_use]
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl TextReader for FakeReader {
    fn id(&self) -> EngineId {
        self.id.clone()
    }

    fn read(&self, _image: &RgbImage) -> Result<OcrOutput, OcrError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(OcrOutput {
            lines: self.lines.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_line() -> OcrLine {
        OcrLine {
            text: "hello".to_owned(),
            quad: [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)],
            confidence: Some(0.9),
        }
    }

    fn blank() -> RgbImage {
        RgbImage::from_rgb(1, 1, vec![0, 0, 0]).expect("1x1 rgb")
    }

    #[test]
    fn fake_reader_returns_fixed_lines_and_counts_calls() {
        let reader = FakeReader::new(vec![sample_line()]);
        assert_eq!(reader.calls(), 0);
        let first = reader.read(&blank()).expect("fake read");
        let second = reader.read(&blank()).expect("fake read");
        assert_eq!(first.lines, vec![sample_line()]);
        assert_eq!(second, first);
        assert_eq!(reader.calls(), 2);
        assert_eq!(
            reader.id().producer_id(),
            EngineId::new("fake", "1", Vec::new()).producer_id()
        );
        let digest = "a".repeat(64);
        let version_holds_digest = EngineId::new("ocr", format!("1.0.0+{digest}"), Vec::new());
        let model_holds_digest = EngineId::new("ocr", "1.0.0", vec![digest]);
        assert_ne!(
            version_holds_digest.producer_id(),
            model_holds_digest.producer_id()
        );
    }
}
