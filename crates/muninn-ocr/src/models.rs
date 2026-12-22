//! ocrs model catalog and folder health.
//!
//! The two ONNX files are the official ocrs models. Their weights are
//! CC BY-SA 4.0 (Robert Knight / ocrs). The crate code that runs them is
//! MIT or Apache-2.0. Nothing here downloads: a later user action may fetch
//! the files; tests never do.
//!
//! Catalog shape and health states follow notecraft-ocr-lab
//! (`tools/ocr-lab/src/models.rs`, MIT or Apache-2.0). See `NOTICE.md`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cache::sha256_hex;

/// SPDX identifier of the ocrs weight license.
pub const WEIGHTS_LICENSE: &str = "CC-BY-SA-4.0";

/// Human-readable license name.
pub const WEIGHTS_LICENSE_NAME: &str = "Creative Commons Attribution-ShareAlike 4.0 International";

/// License URI.
pub const WEIGHTS_LICENSE_URL: &str = "https://creativecommons.org/licenses/by-sa/4.0/";

/// Creator of the ocrs weights.
pub const WEIGHTS_CREATOR: &str = "Robert Knight";

/// Project that published the weights.
pub const WEIGHTS_SOURCE: &str = "https://github.com/robertknight/ocrs";

/// One catalogued model file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFile {
    /// File name inside the model folder.
    pub name: &'static str,
    /// Upstream URL recorded for a later explicit download. Not fetched here.
    pub url: &'static str,
    /// Expected size in bytes.
    pub size: u64,
    /// Expected SHA-256, lowercase hex.
    pub sha256: &'static str,
    /// Detection or recognition.
    pub role: &'static str,
    /// Weight license identifier.
    pub license: &'static str,
}

/// Apache-2.0 identifier for the official PP-OCRv5 weights.
#[cfg(feature = "paddle-onnx")]
pub const PADDLE_LICENSE: &str = "Apache-2.0";

/// Official PP-OCRv5 mobile ONNX models and the recognition config that holds
/// the character dictionary. Pinned to the Hugging Face revisions that match
/// the recorded hashes.
#[cfg(feature = "paddle-onnx")]
pub const PADDLE_MODELS: [ModelFile; 3] = [
    ModelFile {
        name: "ppocrv5-det.onnx",
        url: "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx",
        size: 4_826_518,
        sha256: "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d",
        role: "detection",
        license: PADDLE_LICENSE,
    },
    ModelFile {
        name: "ppocrv5-rec.onnx",
        url: "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/ed152b8b495f84de93cda5709d768548a9127622/inference.onnx",
        size: 16_534_782,
        sha256: "da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092",
        role: "recognition",
        license: PADDLE_LICENSE,
    },
    ModelFile {
        name: "ppocrv5-rec.yml",
        url: "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/ed152b8b495f84de93cda5709d768548a9127622/inference.yml",
        size: 148_345,
        sha256: "5dfeb2777f6d0db8177d8128a8acfcf6e6276dc4ac73ea3bf0dc06d6a5e85d8e",
        role: "dictionary",
        license: PADDLE_LICENSE,
    },
];

/// Check a folder against [`PADDLE_MODELS`].
#[cfg(feature = "paddle-onnx")]
#[must_use]
pub fn check_paddle_models(dir: Option<&Path>) -> ModelHealth {
    let Some(dir) = dir else {
        return ModelHealth::NotSet;
    };
    for model in &PADDLE_MODELS {
        let path = dir.join(model.name);
        let Ok(meta) = fs::metadata(&path) else {
            return ModelHealth::Missing(model.name.to_owned());
        };
        if meta.len() != model.size {
            return ModelHealth::Corrupt(format!(
                "{} is {} bytes, expected {}.",
                model.name,
                meta.len(),
                model.size
            ));
        }
        match fs::read(&path) {
            Ok(bytes) if sha256_hex(&bytes) == model.sha256 => {}
            Ok(_) => {
                return ModelHealth::Corrupt(format!("{} does not match its SHA-256.", model.name));
            }
            Err(error) => {
                return ModelHealth::Corrupt(format!("{}: {error}", path.display()));
            }
        }
    }
    ModelHealth::Ok
}

/// Official ocrs detection and recognition models (ONNX).
///
/// `.rten` variants were withdrawn upstream; ocrs 0.14 loads these ONNX files
/// through rten. Sizes and hashes were measured from the published files.
pub const MODELS: [ModelFile; 2] = [
    ModelFile {
        name: "text-detection.onnx",
        url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx",
        size: 2_499_479,
        sha256: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
        role: "detection",
        license: WEIGHTS_LICENSE,
    },
    ModelFile {
        name: "text-recognition.onnx",
        url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx",
        size: 9_713_177,
        sha256: "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
        role: "recognition",
        license: WEIGHTS_LICENSE,
    },
];

/// Whether a model folder is usable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelHealth {
    /// No folder has been chosen.
    NotSet,
    /// A catalogued file is absent.
    Missing(String),
    /// A file is present but its size or SHA-256 does not match.
    Corrupt(String),
    /// Both files are present and match the catalog.
    Ok,
}

impl ModelHealth {
    /// Short description for logs and later settings UI.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::NotSet => "No model folder is set.".to_owned(),
            Self::Missing(name) => format!("{name} is missing."),
            Self::Corrupt(reason) => reason.clone(),
            Self::Ok => "Models present and intact.".to_owned(),
        }
    }
}

/// `<state home>/muninn/models/ocr`.
#[must_use]
pub fn model_dir(state_home: &Path) -> PathBuf {
    state_home.join("muninn").join("models").join("ocr")
}

/// Check `dir` against [`MODELS`]. `None` is [`ModelHealth::NotSet`].
#[must_use]
pub fn check_models(dir: Option<&Path>) -> ModelHealth {
    let Some(dir) = dir else {
        return ModelHealth::NotSet;
    };
    for model in &MODELS {
        let path = dir.join(model.name);
        let Ok(meta) = fs::metadata(&path) else {
            return ModelHealth::Missing(model.name.to_owned());
        };
        if meta.len() != model.size {
            return ModelHealth::Corrupt(format!(
                "{} is {} bytes, expected {}.",
                model.name,
                meta.len(),
                model.size
            ));
        }
        match fs::read(&path) {
            Ok(bytes) => {
                let hash = sha256_hex(&bytes);
                if hash != model.sha256 {
                    return ModelHealth::Corrupt(format!(
                        "{} does not match its SHA-256.",
                        model.name
                    ));
                }
            }
            Err(error) => {
                return ModelHealth::Corrupt(format!("{}: {error}", path.display()));
            }
        }
    }
    ModelHealth::Ok
}

/// SHA-256 hashes of the catalogued models, in catalog order.
#[must_use]
pub fn catalog_hashes() -> Vec<String> {
    MODELS.iter().map(|model| model.sha256.to_owned()).collect()
}

/// Write `bytes` as `model` after checking size and SHA-256.
///
/// Used by the settings download action after an explicit user press. Tests
/// never call a network; they only exercise this check with local bytes.
///
/// # Errors
///
/// Returns a message when the bytes do not match the catalog or the write
/// fails. A failed check leaves any previous file untouched.
pub fn install_model(dir: &Path, model: &ModelFile, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 != model.size {
        return Err(format!(
            "{} came back with {} bytes, expected {}.",
            model.name,
            bytes.len(),
            model.size
        ));
    }
    let hash = sha256_hex(bytes);
    if hash != model.sha256 {
        return Err(format!("{} came back with the wrong checksum.", model.name));
    }
    fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let target = dir.join(model.name);
    let tmp = dir.join(format!("{}.part", model.name));
    fs::write(&tmp, bytes).map_err(|error| format!("{}: {error}", tmp.display()))?;
    fs::rename(&tmp, &target).map_err(|error| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {error}", target.display())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "muninn-ocr-models-{tag}-{}-{}",
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp model dir");
        dir
    }

    #[test]
    fn no_folder_is_not_set_and_an_empty_folder_is_missing() {
        assert_eq!(check_models(None), ModelHealth::NotSet);
        let dir = temp_dir("empty");
        assert_eq!(
            check_models(Some(&dir)),
            ModelHealth::Missing("text-detection.onnx".to_owned())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_of_the_wrong_size_is_corrupt() {
        let dir = temp_dir("size");
        fs::write(dir.join("text-detection.onnx"), b"short").expect("file");
        assert!(matches!(check_models(Some(&dir)), ModelHealth::Corrupt(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_model_rejects_bytes_that_fail_the_checksum() {
        let dir = temp_dir("install");
        let error = install_model(&dir, &MODELS[0], b"short").expect_err("bad bytes");
        assert!(error.contains("text-detection.onnx"));
        assert!(!dir.join("text-detection.onnx").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_records_cc_by_sa_and_measured_hashes() {
        assert_eq!(MODELS[0].license, "CC-BY-SA-4.0");
        assert_eq!(MODELS[0].size, 2_499_479);
        assert_eq!(MODELS[1].sha256.len(), 64);
        assert_eq!(
            model_dir(Path::new("/state")),
            PathBuf::from("/state/muninn/models/ocr")
        );
    }
}
