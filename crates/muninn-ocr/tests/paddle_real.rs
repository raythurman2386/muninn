//! Headless PP-OCRv5 check. Runs only when `MUNINN_PADDLE_MODELS` points at a
//! folder that already holds the catalogued files. Never downloads.

use muninn_ocr::{PaddleReader, TextReader, check_paddle_models, decode_rgb};

#[test]
fn paddle_ocr_runs_when_models_are_provided() {
    let Some(dir) = std::env::var_os("MUNINN_PADDLE_MODELS") else {
        eprintln!("skipping PaddleOCR: MUNINN_PADDLE_MODELS is not set");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    match check_paddle_models(Some(&dir)) {
        muninn_ocr::ModelHealth::Ok => {}
        other => panic!(
            "MUNINN_PADDLE_MODELS={} is not a healthy model folder: {}",
            dir.display(),
            other.describe()
        ),
    }

    let reader = PaddleReader::from_model_dir(&dir).expect("load models");
    let image = decode_rgb(include_bytes!("fixtures/hello.png")).expect("decode fixture");
    let output = reader.read(&image).expect("ocr");
    let text = output.joined_text().to_ascii_uppercase();
    assert!(
        text.contains("HELLO") && text.contains("MUNINN"),
        "expected HELLO MUNINN in OCR output, got {text:?}"
    );
}
