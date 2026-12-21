# muninn-ocr notices

The `TextReader` trait, the line-and-box result shape, content-hash cache
invalidation, atomic cache writes, the ocrs wrapper (load from files or
bytes, in-memory pixels, join pieces on the same row) and the model catalog
health checks in this crate are adapted from
[notecraft-ocr-lab](https://github.com/AlienTechSoftware/notecraft-ocr-lab)
(`crates/ocr` and `tools/ocr-lab/src/models.rs`), copyright its authors,
dual-licensed MIT or Apache-2.0.

Muninn's copy is original code: the cache lives in the app state home rather
than beside each picture, and this crate never downloads models.

## ocrs model weights (CC BY-SA 4.0)

The official ocrs detection and recognition models are licensed under the
Creative Commons Attribution-ShareAlike 4.0 International license
(CC BY-SA 4.0):

- Creator: Robert Knight
- Source: https://github.com/robertknight/ocrs
- Model card: https://huggingface.co/robertknight/ocrs
- License: https://creativecommons.org/licenses/by-sa/4.0/
- Full license text: `LICENSE-CC-BY-SA-4.0.txt` in this crate

The files catalogued here are:

| File | Size | SHA-256 |
| --- | ---: | --- |
| `text-detection.onnx` | 2,499,479 | `a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe` |
| `text-recognition.onnx` | 9,713,177 | `86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5` |

Muninn does not modify the weights. The ocrs and rten crates that run them
are MIT or Apache-2.0; that code license does not cover the weights.
Share-alike applies to the weight files, not to Muninn's own code, as long
as the weights stay separate files.

## PP-OCRv5 model weights (Apache-2.0)

The optional `paddle-onnx` engine runs the official PP-OCRv5 mobile ONNX
models from PaddlePaddle. Those weights are licensed Apache-2.0:

- Detection: https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx
- Recognition: https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx
- License: https://www.apache.org/licenses/LICENSE-2.0

The files catalogued here are:

| File | Size | SHA-256 |
| --- | ---: | --- |
| `ppocrv5-det.onnx` | 4,826,518 | `a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d` |
| `ppocrv5-rec.onnx` | 16,534,782 | `da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092` |
| `ppocrv5-rec.yml` | 148,345 | `5dfeb2777f6d0db8177d8128a8acfcf6e6276dc4ac73ea3bf0dc06d6a5e85d8e` |

Muninn does not bundle or modify the weights. The engine is off unless the
`paddle-onnx` feature is enabled. rten, which runs the models, is MIT.

notes-app-research and Ente informed the OCR design only. No code from those
projects is included.
