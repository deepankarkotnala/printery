//! Renders a whole document into a print-ready PDF.

use crate::color::{Output, Space};
use crate::heal::healed;
use crate::imaging::{self, SourceImage};
use crate::layout;
use crate::model::{Doc, Mode, Photo, Spot};
use crate::paper::DISC_MM;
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

impl Target {
    /// Width and height of the finished pages, in mm.
    pub fn page_mm(&self, doc: &Doc) -> Result<(f32, f32), String> {
        match self {
            Target::File => layout::page_size(doc),
            Target::Printer { mount: Some(m), .. } => Ok(m.page_mm),
            Target::Printer { .. } => layout::paper_size(doc),
        }
    }
}

/// A page larger than what's printed on it. Drivers enlarge borderless pages so the ink reaches
/// past the edges: with the paper drawn smaller to match, sizes come out exact and nothing is
/// cut off. And discs lie somewhere on the page the driver has for their tray.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Mount {
    /// Where the top left corner of the paper or the disc lies, in pixels.
    pub x: u32,
    pub y: u32,
    /// The whole page, in pixels.
    pub w: u32,
    pub h: u32,
    /// What the driver takes for the size of the page.
    pub page_mm: (f32, f32),
}

impl Mount {
    /// A page of the disc tray, with the middle of the disc at `centre` (mm from the top left).
    pub fn for_disc(page_mm: (f32, f32), centre: (f32, f32), dpi: f32) -> Self {
        let px = |mm: f32| (mm / 25.4 * dpi).round().max(0.0) as u32;
        let corner = |c: f32| px(c - DISC_MM / 2.0);
        Mount { x: corner(centre.0), y: corner(centre.1), w: px(page_mm.0), h: px(page_mm.1), page_mm }
    }

    /// The surroundings repeat the outermost pixels. Around a disc those are white; next to a
    /// photo they make sure that a sheet that's fed a fraction of a millimetre off doesn't get a
    /// white line along its edge.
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
    let (w_mm, h_mm) = target.page_mm(doc)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Disc, Layout, Photo, Placement};
    use image::Rgb;

    #[test]
    fn mounting_keeps_the_paper_and_continues_its_edges() {
        let paper = RgbImage::from_fn(10, 20, |x, y| Rgb([x as u8, y as u8, 0]));
        let page = Mount { x: 2, y: 1, w: 15, h: 24, page_mm: (1.0, 2.0) }.apply(&paper);
        assert_eq!(page.dimensions(), (15, 24));
        assert_eq!(page.get_pixel(2 + 4, 1 + 7).0, [4, 7, 0]);
        assert_eq!((page.get_pixel(0, 0).0, page.get_pixel(14, 23).0), ([0, 0, 0], [9, 19, 0]));
    }

    #[test]
    fn discs_go_where_the_tray_holds_them() {
        let doc = Doc { mode: Mode::Disc, disc: Disc { background: "#000000".into(), ..Default::default() }, ..Default::default() };
        let mount = Mount::for_disc((210.0, 297.0), (75.0, 67.5), 50.8);
        assert_eq!((mount.x, mount.y, mount.w, mount.h), (30, 15, 420, 594), "2 pixels per mm");
        let r = render::render_page(&doc, 0, &RenderOptions { dpi: 50.8, preview: false, hq: false }, &mut |_| Err("no photo".into()), &mut Fonts::default()).unwrap();
        let page = mount.apply(&Output::Space(Space::AdobeRgb).finish(&r.image, 0.0));
        let black: Vec<(f32, f32)> = page.enumerate_pixels().filter(|(_, _, p)| p[1] < 128).map(|(x, y, _)| ((x as f32 + 0.5) / 2.0, (y as f32 + 0.5) / 2.0)).collect();
        let far = |x: f32, y: f32| ((x - 75.0).powi(2) + (y - 67.5).powi(2)).sqrt();
        assert!(black.iter().all(|&(x, y)| (21.0..58.5).contains(&far(x, y))), "ink only on the disc's printable ring");
        assert!(black.len() > 30_000);
        // The PDF has the tray's size, and one that's saved the disc's.
        let size = |target: Target| target.page_mm(&doc).unwrap();
        assert_eq!(size(Target::Printer { mount: Some(mount), output: Output::Space(Space::AdobeRgb), lighter: 0.0 }), (210.0, 297.0));
        assert_eq!(size(Target::File), (120.0, 120.0));
    }

    #[test]
    fn printer_pages_are_upright_and_blank_sheets_are_skipped() {
        let file = std::env::temp_dir().join("printery-test-job.png");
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
