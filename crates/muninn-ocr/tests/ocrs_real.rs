//! Headless real-OCR check. Runs only when `MUNINN_OCR_MODELS` points at a
//! folder that already holds the catalogued ONNX files. Never downloads.

#![cfg(feature = "ocrs")]

use muninn_ocr::{OcrsReader, TextReader, check_models, decode_rgb};

#[test]
fn real_ocr_runs_when_models_are_provided() {
    let Some(dir) = std::env::var_os("MUNINN_OCR_MODELS") else {
        eprintln!("skipping real OCR: MUNINN_OCR_MODELS is not set");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    match check_models(Some(&dir)) {
        muninn_ocr::ModelHealth::Ok => {}
        other => panic!(
            "MUNINN_OCR_MODELS={} is not a healthy model folder: {}",
            dir.display(),
            other.describe()
        ),
    }

    let reader = OcrsReader::from_model_dir(&dir).expect("load models");
    assert_eq!(
        reader.id().producer_id(),
        muninn_ocr::EngineId::new("ocrs", "0.14.0", muninn_ocr::catalog_hashes()).producer_id(),
        "catalog model files keep the catalog producer id"
    );
    let image = decode_rgb(include_bytes!("fixtures/hello.png")).expect("decode fixture");
    let output = reader.read(&image).expect("ocr");
    let text = output.joined_text().to_ascii_uppercase();
    assert!(
        text.contains("HELLO") && text.contains("MUNINN"),
        "expected HELLO MUNINN in OCR output, got {text:?}"
    );
    for line in &output.lines {
        for (x, y) in line.quad {
            assert!(
                (0.0..=image.width as f32).contains(&x) && (0.0..=image.height as f32).contains(&y),
                "box corner ({x},{y}) lies outside the picture"
            );
        }
    }
}

#[test]
fn real_ocr_keeps_two_column_lines_separate() {
    let Some(dir) = std::env::var_os("MUNINN_OCR_MODELS") else {
        eprintln!("skipping real OCR columns: MUNINN_OCR_MODELS is not set");
        return;
    };
    let reader = OcrsReader::from_model_dir(std::path::Path::new(&dir)).expect("load models");
    let image = decode_rgb(include_bytes!("fixtures/two-column.png")).expect("decode fixture");
    let output = reader.read(&image).expect("ocr");
    let text = output.joined_text();
    assert!(
        !text.lines().any(|line| {
            line.contains("LEFT COLUMN ALPHA") && line.contains("RIGHT COLUMN BETA")
        }),
        "columns must not be merged: {text}"
    );
    assert!(text.contains("LEFT COLUMN ALPHA"), "{text}");
    assert!(text.contains("RIGHT COLUMN BETA"), "{text}");
}
