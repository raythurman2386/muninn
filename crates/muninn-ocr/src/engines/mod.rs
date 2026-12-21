//! OCR engines behind cargo features.

#[cfg(feature = "ocrs")]
mod ocrs;
#[cfg(feature = "paddle-onnx")]
mod paddle;

#[cfg(feature = "ocrs")]
pub use ocrs::OcrsReader;
#[cfg(feature = "paddle-onnx")]
pub use paddle::PaddleReader;
