//! OCR engines behind cargo features.

#[cfg(feature = "ocrs")]
mod ocrs;

#[cfg(feature = "ocrs")]
pub use ocrs::OcrsReader;
