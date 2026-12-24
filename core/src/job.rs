//! Renders a whole document into a print-ready PDF.

use crate::imaging::{self, SourceImage};
use crate::layout;
use crate::model::Doc;
use crate::pdf::{self, PdfPage};
use crate::render::{self, RenderOptions};
use crate::text::Fonts;
use std::path::Path;

/// Density for PDFs that aren't going to a known driver mode. Prints on an Epson use
/// [`crate::cups::Plan::dpi`] instead: photo modes work from a 720 dpi raster.
pub const PRINT_DPI: f32 = 360.0;

pub fn build_pdf(doc: &Doc, fonts: &mut Fonts, dpi: f32) -> Result<Vec<u8>, String> {
    if doc.mode == crate::model::Mode::Photos && layout::slots(doc).is_empty() {
        return Err("Add at least one photo (with copies > 0) first.".into());
    }
    let (w_mm, h_mm) = layout::page_size(doc)?;
    let to_pt = |mm: f32| mm / 25.4 * 72.0;

    // Copies of the same photo sit next to each other, so remembering the last
    // full-resolution decode avoids decoding it again for every cell.
    let mut last: Option<(String, SourceImage)> = None;
    let mut src = |path: &str| -> Result<SourceImage, String> {
        if let Some((p, img)) = &last {
            if p == path {
                return Ok(img.clone());
            }
        }
        let img = imaging::load(Path::new(path), None)?;
        last = Some((path.to_string(), img.clone()));
        Ok(img)
    };

    let opts = RenderOptions { dpi, preview: false, hq: true };
    let mut pages = Vec::new();
    for page in 0..layout::page_count(doc) {
        let r = render::render_page(doc, page, &opts, &mut src, fonts)?;
        let (px_w, px_h) = r.image.dimensions();
        pages.push(PdfPage {
            jpeg: imaging::encode_jpeg(&r.image, 95, true)?,
            px_w,
            px_h,
            w_pt: to_pt(w_mm),
            h_pt: to_pt(h_mm),
        });
    }
    Ok(pdf::write_pdf(&pages, pdf::system_srgb_profile().as_deref()))
}

/// Page size in points (for the native print dialog).
pub fn page_size_pt(doc: &Doc) -> Result<(f64, f64), String> {
    let (w, h) = layout::page_size(doc)?;
    Ok((w as f64 / 25.4 * 72.0, h as f64 / 25.4 * 72.0))
}
