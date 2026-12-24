//! Renders a whole document into a print-ready PDF.

use crate::color::{Output, Space};
use crate::heal::healed;
use crate::imaging::{self, SourceImage};
use crate::layout;
use crate::model::{Doc, Mode, Photo, Spot};
use crate::pdf::{self, PdfPage, Pixels};
use crate::render::{self, RenderOptions};
use crate::text::Fonts;
use image::{imageops, RgbImage};
use serde::Serialize;
use std::path::Path;

/// Density for PDFs that aren't going to a known driver mode. Prints on an Epson use
/// [`crate::cups::Plan::dpi`] instead: photo modes work from a 720 dpi raster.
pub const PRINT_DPI: f32 = 360.0;

/// Colours of saved files: what print shops expect, and larger than sRGB.
const FILE_SPACE: Space = Space::AdobeRgb;

/// Where the finished pages go.
pub enum Target {
    /// Into a file: the pages are the way round they were designed.
    File,
    /// To the printer: upright, the way the paper is fed.
    Printer {
        mount: Option<Mount>,
        output: Output,
        /// -100 to 100: prints darker or lighter than on screen, to make up for a screen that's
        /// brighter than paper.
        lighter: f32,
    },
}

/// A page larger than the paper, for drivers that enlarge borderless pages so the ink
/// reaches past the edges: with the paper drawn smaller to match, sizes come out exact.
/// All in pixels; `x` and `y` are where the paper's top left corner lies.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Mount {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Mount {
    /// The surroundings repeat the paper's outermost pixels, so a sheet that is fed a
    /// fraction of a millimetre off doesn't get a white line along its edge.
    fn apply(&self, paper: &RgbImage) -> RgbImage {
        let (pw, ph) = paper.dimensions();
        RgbImage::from_fn(self.w, self.h, |x, y| {
            *paper.get_pixel(x.saturating_sub(self.x).min(pw - 1), y.saturating_sub(self.y).min(ph - 1))
        })
    }
}

pub fn build_pdf(doc: &Doc, fonts: &mut Fonts, dpi: f32, target: &Target) -> Result<Vec<u8>, String> {
    if doc.mode == Mode::Photos && layout::print_count(doc) == 0 {
        return Err("Add at least one photo (with copies > 0) first.".into());
    }
    let (w_mm, h_mm) = if matches!(target, Target::File) { layout::page_size(doc)? } else { layout::paper_size(doc)? };
    let to_pt = |mm: f32| mm / 25.4 * 72.0;

    // Copies of the same photo sit next to each other, so remembering the last
    // full-resolution decode avoids decoding it again for every cell.
    let mut last: Option<(String, Vec<Spot>, SourceImage)> = None;
    let mut src = |photo: &Photo| -> Result<SourceImage, String> {
        if let Some((_, _, img)) = last.as_ref().filter(|(path, spots, _)| *path == photo.path && *spots == photo.adjust.spots) {
            return Ok(img.clone());
        }
        last = None; // a full-size photo takes a lot of memory: one at a time
        let img = healed(imaging::load(Path::new(&photo.path), None)?, &photo.adjust.spots);
        last = Some((photo.path.clone(), photo.adjust.spots.clone(), img.clone()));
        Ok(img)
    };

    let opts = RenderOptions { dpi, preview: false, hq: true };
    let mut pages = Vec::new();
    for page in 0..layout::page_count(doc) {
        let r = render::render_page(doc, page, &opts, &mut src, fonts)?;
        if doc.mode == Mode::Photos && r.cells.is_empty() {
            continue; // nothing on this sheet of a free layout
        }
        let (image, pixels) = match target {
            Target::File => {
                let image = Output::Space(FILE_SPACE).finish(&r.image, 0.0);
                let jpeg = imaging::encode_jpeg(&image, 95, None)?;
                (image, Pixels::Jpeg(jpeg))
            }
            Target::Printer { mount, output, lighter } => {
                let mut image = output.finish(&r.image, *lighter);
                drop(r);
                if layout::is_landscape(doc) {
                    image = imageops::rotate90(&image);
                }
                if let Some(m) = mount {
                    image = m.apply(&image);
                }
                let pixels = Pixels::exact(&image);
                (image, pixels)
            }
        };
        let (px_w, px_h) = image.dimensions();
        pages.push(PdfPage { pixels, px_w, px_h, w_pt: to_pt(w_mm), h_pt: to_pt(h_mm) });
    }
    let space = match target {
        Target::File => FILE_SPACE,
        Target::Printer { output, .. } => output.space(),
    };
    Ok(pdf::write_pdf(&pages, Some(space.icc())))
}

/// Paper size in points (for the native print dialog).
pub fn paper_size_pt(doc: &Doc) -> Result<(f64, f64), String> {
    let (w, h) = layout::paper_size(doc)?;
    Ok((w as f64 / 25.4 * 72.0, h as f64 / 25.4 * 72.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layout, Photo, Placement};
    use image::Rgb;

    #[test]
    fn mounting_keeps_the_paper_and_continues_its_edges() {
        let paper = RgbImage::from_fn(10, 20, |x, y| Rgb([x as u8, y as u8, 0]));
        let page = Mount { x: 2, y: 1, w: 15, h: 24 }.apply(&paper);
        assert_eq!(page.dimensions(), (15, 24));
        assert_eq!(page.get_pixel(2 + 4, 1 + 7).0, [4, 7, 0]);
        assert_eq!((page.get_pixel(0, 0).0, page.get_pixel(14, 23).0), ([0, 0, 0], [9, 19, 0]));
    }

    #[test]
    fn printer_pages_are_upright_and_blank_sheets_are_skipped() {
        let file = std::env::temp_dir().join("lustre-test-job.png");
        RgbImage::from_pixel(40, 30, Rgb([200, 60, 30])).save(&file).unwrap();
        let photo = Photo { path: file.to_string_lossy().into_owned(), copies: 2, ..Default::default() };
        let at = |page| Placement { page, x: 10.0, y: 10.0, w: 40.0, h: 30.0, ..Default::default() };
        let doc = Doc { layout: Layout::Free, landscape: true, photos: vec![photo], placements: vec![at(0), at(2)], ..Default::default() };
        let pages = |target| {
            let pdf = build_pdf(&doc, &mut Fonts::default(), 50.0, &target).unwrap();
            String::from_utf8_lossy(&pdf).matches("/MediaBox [0 0 ").count()
                + if String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 288 432]") { 100 } else { 0 }
        };
        let printer = Target::Printer { mount: None, output: Output::Space(Space::AdobeRgb), lighter: 0.0 };
        assert_eq!(pages(printer), 102, "two upright 4 × 6 in pages");
        assert_eq!(pages(Target::File), 2, "two landscape ones");
        let _ = std::fs::remove_file(file);
    }
}
