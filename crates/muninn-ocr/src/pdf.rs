//! Scanned PDF pages: pull out a single embedded image, or render the page.
//!
//! lopdf extracts a page that is one image XObject. hayro renders every other
//! page. Both stay in memory. Oversize pages are skipped instead of rendered.
//! pdf-inspector supplies text for pages that do not need OCR, so a mixed PDF
//! can keep those pages in order. No network call is made.

use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::Document;

use crate::decode::{MAX_DIMENSION, MAX_PIXELS, decode_rgb};
use crate::engine::{RgbImage, TextReader};

/// Largest PDF accepted for page OCR, matching the import cap.
pub const MAX_PDF_BYTES: usize = 50 * 1024 * 1024;

/// Render scale used when the page fits the pixel limits.
const RENDER_SCALE: f32 = 2.0;

/// How a page image was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageSource {
    /// The page's single embedded image, decoded by lopdf.
    Extracted,
    /// The page rasterized by hayro.
    Rendered,
}

/// One page image ready for OCR.
#[derive(Clone, Debug)]
pub struct PageImage {
    /// 1-indexed page number.
    pub page: u32,
    /// Pixels.
    pub image: RgbImage,
    /// Extracted or rendered.
    pub source: PageSource,
}

/// Why a page was not turned into text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageSkip {
    /// The page is larger than the OCR size limits.
    Oversize,
    /// The page could not be extracted or rendered.
    Unreadable,
}

/// Text assembled from a PDF, in page order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfText {
    /// Markdown body, one section per page.
    pub markdown: String,
    /// 1-indexed pages that were skipped.
    pub skipped: Vec<u32>,
}

/// Why PDF OCR stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PdfOcrError {
    /// The PDF is larger than [`MAX_PDF_BYTES`].
    TooLarge,
    /// The PDF could not be read.
    Unreadable(String),
    /// Cancel was requested between pages.
    Cancelled,
}

/// Build one page image. `page` is 1-indexed.
///
/// # Errors
///
/// Returns [`PageSkip`] when the page is oversize or cannot be read.
pub fn page_image(pdf: &[u8], page: u32) -> Result<PageImage, PageSkip> {
    if let Ok(image) = extract_single_image(pdf, page) {
        check_size(&image)?;
        return Ok(PageImage {
            page,
            image,
            source: PageSource::Extracted,
        });
    }
    let image = render_page(pdf, page)?;
    check_size(&image)?;
    Ok(PageImage {
        page,
        image,
        source: PageSource::Rendered,
    })
}

/// OCR the listed pages and keep extracted text for the others, in page order.
///
/// `ocr_pages` and the returned skip list are 1-indexed. `cancel` is checked
/// between pages. `progress` receives `(pages_done, page_count)`.
///
/// # Errors
///
/// Returns [`PdfOcrError`] when the PDF is too large, unreadable, or cancelled.
pub fn ocr_pdf(
    pdf: &[u8],
    ocr_pages: &[u32],
    page_count: u32,
    reader: &dyn TextReader,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u32, u32),
) -> Result<PdfText, PdfOcrError> {
    if pdf.len() > MAX_PDF_BYTES {
        return Err(PdfOcrError::TooLarge);
    }
    let extracted = pdf_inspector::extract_pages_markdown_mem(pdf, None)
        .map_err(|error| PdfOcrError::Unreadable(error.to_string()))?;
    let mut sections = Vec::new();
    let mut skipped = Vec::new();
    for page in 1..=page_count {
        if cancel.load(Ordering::SeqCst) {
            return Err(PdfOcrError::Cancelled);
        }
        if ocr_pages.contains(&page) {
            match page_image(pdf, page) {
                Ok(image) => match reader.read(&image.image) {
                    Ok(output) => {
                        let text = output.joined_text();
                        if !text.trim().is_empty() {
                            sections.push(text);
                        }
                    }
                    Err(_) => {
                        skipped.push(page);
                        sections.push(format!(
                            "Page {page} was skipped because OCR could not read it."
                        ));
                    }
                },
                Err(PageSkip::Oversize) => {
                    skipped.push(page);
                    sections.push(format!(
                        "Page {page} was skipped because it is too large to OCR."
                    ));
                }
                Err(PageSkip::Unreadable) => {
                    skipped.push(page);
                    sections.push(format!(
                        "Page {page} was skipped because it could not be read."
                    ));
                }
            }
        } else if let Some(text) = extracted
            .pages
            .iter()
            .find(|item| item.page + 1 == page)
            .map(|item| item.markdown.trim().to_owned())
            .filter(|text| !text.is_empty())
        {
            sections.push(text);
        }
        progress(page, page_count);
    }
    Ok(PdfText {
        markdown: sections.join("\n\n"),
        skipped,
    })
}

fn check_size(image: &RgbImage) -> Result<(), PageSkip> {
    let pixels = u64::from(image.width) * u64::from(image.height);
    if image.width > MAX_DIMENSION || image.height > MAX_DIMENSION || pixels > MAX_PIXELS {
        Err(PageSkip::Oversize)
    } else {
        Ok(())
    }
}

fn extract_single_image(pdf: &[u8], page: u32) -> Result<RgbImage, PageSkip> {
    let doc = Document::load_mem(pdf).map_err(|_| PageSkip::Unreadable)?;
    let pages = doc.get_pages();
    let page_id = *pages.get(&page).ok_or(PageSkip::Unreadable)?;
    let images = doc
        .get_page_images(page_id)
        .map_err(|_| PageSkip::Unreadable)?;
    if images.len() != 1 {
        return Err(PageSkip::Unreadable);
    }
    let image = &images[0];
    let filters = image.filters.clone().unwrap_or_default();
    if filters.iter().any(|filter| filter == "DCTDecode") {
        return decode_rgb(image.content).map_err(|_| PageSkip::Unreadable);
    }
    let object = doc.get_object(image.id).map_err(|_| PageSkip::Unreadable)?;
    let stream = object.as_stream().map_err(|_| PageSkip::Unreadable)?;
    let raw = stream
        .decompressed_content()
        .unwrap_or_else(|_| image.content.to_vec());
    let width = u32::try_from(image.width).map_err(|_| PageSkip::Unreadable)?;
    let height = u32::try_from(image.height).map_err(|_| PageSkip::Unreadable)?;
    raw_to_rgb(width, height, image.color_space.as_deref(), &raw)
}

fn raw_to_rgb(
    width: u32,
    height: u32,
    color_space: Option<&str>,
    raw: &[u8],
) -> Result<RgbImage, PageSkip> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(PageSkip::Oversize)?;
    let rgb = match color_space {
        Some("DeviceGray") if raw.len() == pixels => {
            raw.iter().flat_map(|v| [*v, *v, *v]).collect()
        }
        Some("DeviceRGB") | None if raw.len() == pixels * 3 => raw.to_vec(),
        _ => return Err(PageSkip::Unreadable),
    };
    RgbImage::from_rgb(width, height, rgb).map_err(|_| PageSkip::Unreadable)
}

fn render_page(pdf: &[u8], page: u32) -> Result<RgbImage, PageSkip> {
    let document = hayro::hayro_syntax::Pdf::new(pdf.to_vec()).map_err(|_| PageSkip::Unreadable)?;
    let pages = document.pages();
    let page_ref = pages
        .get(page.saturating_sub(1) as usize)
        .ok_or(PageSkip::Unreadable)?;
    let (width, height) = page_ref.render_dimensions();
    let mut scale = RENDER_SCALE;
    let scaled_w = width * scale;
    let scaled_h = height * scale;
    if scaled_w > MAX_DIMENSION as f32
        || scaled_h > MAX_DIMENSION as f32
        || (scaled_w * scaled_h) > MAX_PIXELS as f32
    {
        scale = 1.0;
    }
    let out_w = width * scale;
    let out_h = height * scale;
    if out_w > MAX_DIMENSION as f32
        || out_h > MAX_DIMENSION as f32
        || (out_w * out_h) > MAX_PIXELS as f32
        || out_w < 1.0
        || out_h < 1.0
    {
        return Err(PageSkip::Oversize);
    }
    let cache = hayro::RenderCache::new();
    let settings = hayro::hayro_interpret::InterpreterSettings::default();
    let pixmap = hayro::render(
        page_ref,
        &cache,
        &settings,
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let width = u32::from(pixmap.width());
    let height = u32::from(pixmap.height());
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for pixel in pixmap.data_as_u8_slice().as_chunks::<4>().0 {
        rgb.extend_from_slice(&pixel[..3]);
    }
    RgbImage::from_rgb(width, height, rgb).map_err(|_| PageSkip::Unreadable)
}
