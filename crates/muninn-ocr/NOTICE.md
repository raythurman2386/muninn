# muninn-ocr notices

The `TextReader` trait, the line-and-box result shape, content-hash cache
invalidation and atomic cache writes in this crate are adapted from ideas in
[notecraft-ocr-lab](https://github.com/AlienTechSoftware/notecraft-ocr-lab)
(`crates/ocr`), copyright its authors, dual-licensed MIT or Apache-2.0.

Muninn's copy is original code: the cache lives in the app state home rather
than beside each picture, and this milestone ships no OCR engine and no model
weights.

ocrs model weights (CC BY-SA 4.0) are not downloaded or bundled in M1. Later
milestones that fetch those weights must ship their license text and credit.

notes-app-research and Ente informed the design only. No code from those
projects is included.
