//! Turns a [`Doc`] page into pixels. The preview and the print use this same
//! code path (only the DPI differs), so what you see is what prints.

use crate::imaging::{apply_adjust, resize_region, SourceImage};
use crate::layout;
use crate::model::{parse_color, Doc, Fit, Mode, Photo, TextStyle, DISC_INNER_RANGE, DISC_OUTER_RANGE};
use crate::text::{draw_text, Fonts, TextPath};
use image::{imageops, Rgb, RgbImage};
use serde::Serialize;

pub struct RenderOptions {
    pub dpi: f32,
    /// Draw on-screen helpers (disc silhouette, missing-photo placeholders).
    pub preview: bool,
    /// Lanczos resampling instead of bilinear.
    pub hq: bool,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", content = "index", rename_all = "lowercase")]
pub enum CellTarget {
    Photo(usize),
    Disc,
}

/// Where a photo landed, so the UI can hit-test, pan and warn.
#[derive(Clone, Debug, Serialize)]
pub struct CellInfo {
    /// Cell rectangle as fractions of the page.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub target: CellTarget,
    /// Visible part of the photo, as a fraction of its (rotated) size.
    pub crop_w: f32,
    pub crop_h: f32,
    /// Effective crop centre after clamping.
    pub cx: f32,
    pub cy: f32,
    /// Pixels per inch the original photo delivers in this cell.
    pub ppi: f32,
}

pub struct Rendered {
    pub image: RgbImage,
    pub cells: Vec<CellInfo>,
}

pub type Source<'a> = dyn FnMut(&str) -> Result<SourceImage, String> + 'a;

const WHITE: Rgb<u8> = Rgb([255, 255, 255]);
const TRAY: [u8; 3] = [214, 217, 224];
const DISC_SILVER: [u8; 3] = [238, 240, 244];
const DISC_DIAMETER_MM: f32 = 120.0;
const DISC_HOLE_MM: f32 = 15.0;

pub fn render_page(doc: &Doc, page: usize, opts: &RenderOptions, src: &mut Source, fonts: &mut Fonts) -> Result<Rendered, String> {
    match doc.mode {
        Mode::Photos => render_photos(doc, page, opts, src),
        Mode::Disc => render_disc(doc, opts, src, fonts),
    }
}

fn px(mm: f32, dpi: f32) -> f32 {
    mm / 25.4 * dpi
}

/// Integer pixel box for a rectangle in mm; neighbours share edges exactly.
fn pixel_box(x: f32, y: f32, w: f32, h: f32, dpi: f32) -> (u32, u32, u32, u32) {
    let x0 = px(x, dpi).round() as u32;
    let y0 = px(y, dpi).round() as u32;
    let x1 = px(x + w, dpi).round() as u32;
    let y1 = px(y + h, dpi).round() as u32;
    (x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1))
}

fn render_photos(doc: &Doc, page: usize, opts: &RenderOptions, src: &mut Source) -> Result<Rendered, String> {
    let pl = layout::photo_page(doc, page)?;
    let (pw, ph) = (px(pl.w_mm, opts.dpi).round() as u32, px(pl.h_mm, opts.dpi).round() as u32);
    let mut canvas = RgbImage::from_pixel(pw.max(1), ph.max(1), WHITE);
    let mut cells = Vec::with_capacity(pl.cells.len());
    for (rect, idx) in pl.cells {
        let photo = &doc.photos[idx];
        let cell = pixel_box(rect.x, rect.y, rect.w, rect.h, opts.dpi);
        let frac = |(x, y, w, h): (u32, u32, u32, u32)| {
            (x as f32 / pw as f32, y as f32 / ph as f32, w as f32 / pw as f32, h as f32 / ph as f32)
        };
        let (fx, fy, fw, fh) = frac(cell);
        let placed = match src(&photo.path) {
            Ok(s) => draw_photo(&mut canvas, &s, photo, cell, doc.auto_rotate, opts),
            Err(_) if opts.preview => {
                fill_rect(&mut canvas, cell, [235, 235, 240]);
                Placed::default()
            }
            Err(e) => return Err(e),
        };
        cells.push(CellInfo {
            x: fx,
            y: fy,
            w: fw,
            h: fh,
            target: CellTarget::Photo(idx),
            crop_w: placed.crop_w,
            crop_h: placed.crop_h,
            cx: placed.cx,
            cy: placed.cy,
            ppi: placed.ppi,
        });
    }
    Ok(Rendered { image: canvas, cells })
}

#[derive(Default)]
struct Placed {
    crop_w: f32,
    crop_h: f32,
    cx: f32,
    cy: f32,
    ppi: f32,
}

/// Draws `photo` into the pixel box `cell` (x, y, w, h).
fn draw_photo(canvas: &mut RgbImage, s: &SourceImage, photo: &Photo, cell: (u32, u32, u32, u32), auto_rotate: bool, opts: &RenderOptions) -> Placed {
    let img = &*s.img;
    let (cell_x, cell_y, cell_w, cell_h) = cell;
    let mut rot = (photo.rotation.rem_euclid(360) / 90) * 90;
    let (mut rw, mut rh) = if rot % 180 == 0 { (img.width(), img.height()) } else { (img.height(), img.width()) };
    let mismatch = (rw > rh) != (cell_w > cell_h);
    if auto_rotate && rw != rh && cell_w != cell_h && mismatch {
        rot = (rot + 90) % 360;
        std::mem::swap(&mut rw, &mut rh);
    }
    let (rw, rh) = (rw as f64, rh as f64);
    let proxy_scale = s.orig_w.max(s.orig_h) as f64 / img.width().max(img.height()) as f64;
    let cell_inches = cell_w as f64 / opts.dpi as f64;

    match photo.fit {
        Fit::Fill => {
            let aspect = cell_w as f64 / cell_h as f64;
            let (mut w, mut h) = if rw / rh > aspect { (rh * aspect, rh) } else { (rw, rw / aspect) };
            let zoom = (photo.zoom as f64).clamp(1.0, 5.0);
            w /= zoom;
            h /= zoom;
            let x = (photo.cx.clamp(0.0, 1.0) as f64 * rw - w / 2.0).clamp(0.0, rw - w);
            let y = (photo.cy.clamp(0.0, 1.0) as f64 * rh - h / 2.0).clamp(0.0, rh - h);
            let mut part = resize_rotated(img, rot, (x, y, w, h), cell_w, cell_h, opts.hq);
            apply_adjust(&mut part, &photo.adjust);
            imageops::replace(canvas, &part, cell_x as i64, cell_y as i64);
            Placed {
                crop_w: (w / rw) as f32,
                crop_h: (h / rh) as f32,
                cx: ((x + w / 2.0) / rw) as f32,
                cy: ((y + h / 2.0) / rh) as f32,
                ppi: (w * proxy_scale / cell_inches) as f32,
            }
        }
        Fit::Fit => {
            let scale = (cell_w as f64 / rw).min(cell_h as f64 / rh);
            let (dw, dh) = (((rw * scale).round() as u32).max(1), ((rh * scale).round() as u32).max(1));
            let (ox, oy) = (cell_x + (cell_w - dw.min(cell_w)) / 2, cell_y + (cell_h - dh.min(cell_h)) / 2);
            let mut part = resize_rotated(img, rot, (0.0, 0.0, rw, rh), dw, dh, opts.hq);
            apply_adjust(&mut part, &photo.adjust);
            imageops::replace(canvas, &part, ox as i64, oy as i64);
            Placed {
                crop_w: 1.0,
                crop_h: 1.0,
                cx: 0.5,
                cy: 0.5,
                ppi: (rw * proxy_scale / (dw as f64 / opts.dpi as f64)) as f32,
            }
        }
    }
}

/// Resizes the crop `(x, y, w, h)` — given in the *rotated* photo's coordinates — to
/// `out_w × out_h`, rotating only the small result instead of the whole photo.
fn resize_rotated(img: &RgbImage, rot: i32, crop: (f64, f64, f64, f64), out_w: u32, out_h: u32, hq: bool) -> RgbImage {
    let (sw, sh) = (img.width() as f64, img.height() as f64);
    let (x, y, w, h) = crop;
    let src_crop = match rot {
        90 => (y, sh - x - w, h, w),
        180 => (sw - x - w, sh - y - h, w, h),
        270 => (sw - y - h, x, h, w),
        _ => (x, y, w, h),
    };
    let (dw, dh) = if rot % 180 == 0 { (out_w, out_h) } else { (out_h, out_w) };
    let resized = resize_region(img, src_crop, dw, dh, hq);
    match rot {
        90 => imageops::rotate90(&resized),
        180 => imageops::rotate180(&resized),
        270 => imageops::rotate270(&resized),
        _ => resized,
    }
}

fn fill_rect(canvas: &mut RgbImage, (x, y, w, h): (u32, u32, u32, u32), color: [u8; 3]) {
    let (cw, ch) = canvas.dimensions();
    for yy in y..(y + h).min(ch) {
        for xx in x..(x + w).min(cw) {
            canvas.put_pixel(xx, yy, Rgb(color));
        }
    }
}

fn render_disc(doc: &Doc, opts: &RenderOptions, src: &mut Source, fonts: &mut Fonts) -> Result<Rendered, String> {
    let (w_mm, h_mm) = layout::page_size(doc)?;
    let dpi = opts.dpi;
    let (pw, ph) = (px(w_mm, dpi).round().max(1.0) as u32, px(h_mm, dpi).round().max(1.0) as u32);
    let disc = &doc.disc;
    let outer = disc.outer_mm.clamp(DISC_OUTER_RANGE.0, DISC_OUTER_RANGE.1);
    let inner = disc.inner_mm.clamp(DISC_INNER_RANGE.0, DISC_INNER_RANGE.1);
    let (cx, cy) = (pw as f32 / 2.0, ph as f32 / 2.0);
    let (r_out, r_in) = (px(outer / 2.0, dpi), px(inner / 2.0, dpi));

    let mut canvas = RgbImage::from_pixel(pw, ph, Rgb(parse_color(&disc.background)));
    let mut cells = Vec::new();

    if let Some(photo) = &disc.photo {
        let d_mm = outer;
        let cell = pixel_box((w_mm - d_mm) / 2.0, (h_mm - d_mm) / 2.0, d_mm, d_mm, dpi);
        match src(&photo.path) {
            Ok(s) => {
                let placed = draw_photo(&mut canvas, &s, photo, cell, false, opts);
                cells.push(CellInfo {
                    x: cell.0 as f32 / pw as f32,
                    y: cell.1 as f32 / ph as f32,
                    w: cell.2 as f32 / pw as f32,
                    h: cell.3 as f32 / ph as f32,
                    target: CellTarget::Disc,
                    crop_w: placed.crop_w,
                    crop_h: placed.crop_h,
                    cx: placed.cx,
                    cy: placed.cy,
                    ppi: placed.ppi,
                });
            }
            Err(e) if !opts.preview => return Err(e),
            Err(_) => {}
        }
    }

    for t in disc.texts.iter().filter(|t| !t.text.trim().is_empty()) {
        let Some(font) = fonts.get(t.font, t.bold) else {
            if opts.preview {
                continue;
            }
            return Err("No usable font found on this system".into());
        };
        let em = px(t.size_pt.clamp(4.0, 96.0) * 25.4 / 72.0, dpi);
        let ring = |p: f32| r_in + p.clamp(0.0, 1.0) * (r_out - r_in);
        let path = match t.style {
            TextStyle::ArcTop => TextPath::ArcTop { cx, cy, r: ring(t.position) },
            TextStyle::ArcBottom => TextPath::ArcBottom { cx, cy, r: ring(t.position) },
            TextStyle::Straight => TextPath::Straight { cx, cy: cy + t.position.clamp(-1.0, 1.0) * r_out },
        };
        draw_text(&mut canvas, &font, &t.text, em, parse_color(&t.color), path);
    }

    // Keep only the printable ring; everything else gets no ink.
    let (r_disc, r_hole) = (px(DISC_DIAMETER_MM / 2.0, dpi), px(DISC_HOLE_MM / 2.0, dpi));
    for (x, y, p) in canvas.enumerate_pixels_mut() {
        let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
        let keep = (r_out - d + 0.5).clamp(0.0, 1.0) * (d - r_in + 0.5).clamp(0.0, 1.0);
        if keep >= 1.0 {
            continue;
        }
        let under = if !opts.preview {
            [255, 255, 255]
        } else if d <= r_disc && d >= r_hole {
            DISC_SILVER
        } else {
            TRAY
        };
        for k in 0..3 {
            p[k] = (p[k] as f32 * keep + under[k] as f32 * (1.0 - keep)).round() as u8;
        }
    }
    Ok(Rendered { image: canvas, cells })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Disc, Layout, TextItem};
    use std::sync::Arc;

    fn gradient(w: u32, h: u32) -> SourceImage {
        let img = RgbImage::from_fn(w, h, |x, y| Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 160]));
        SourceImage { img: Arc::new(img), orig_w: w, orig_h: h }
    }

    fn photo(path: &str) -> Photo {
        Photo { path: path.into(), ..Default::default() }
    }

    fn opts(dpi: f32) -> RenderOptions {
        RenderOptions { dpi, preview: false, hq: true }
    }

    #[test]
    fn borderless_fills_every_pixel() {
        let doc = Doc { photos: vec![photo("a")], ..Default::default() };
        let mut src = |_: &str| Ok(gradient(600, 400));
        let r = render_page(&doc, 0, &opts(72.0), &mut src, &mut Fonts::default()).unwrap();
        // 4x6 at 72 dpi = 288 × 432; landscape photo auto-rotated to fill it.
        assert_eq!(r.image.dimensions(), (288, 432));
        assert!(r.image.pixels().all(|p| p.0 != [255, 255, 255]));
        assert_eq!(r.cells.len(), 1);
        assert!((r.cells[0].ppi - 600.0 / 6.0).abs() < 2.0, "ppi {}", r.cells[0].ppi);
    }

    #[test]
    fn bordered_keeps_white_edges() {
        let doc = Doc { layout: Layout::Four, photos: vec![photo("a")], ..Default::default() };
        let mut src = |_: &str| Ok(gradient(400, 300));
        let r = render_page(&doc, 0, &opts(100.0), &mut src, &mut Fonts::default()).unwrap();
        assert_eq!(r.image.get_pixel(2, 2).0, [255, 255, 255]);
        assert_eq!(r.cells.len(), 1);
    }

    #[test]
    fn missing_photo_fails_print_but_not_preview() {
        let doc = Doc { photos: vec![photo("gone.jpg")], ..Default::default() };
        let mut src = |_: &str| Err::<SourceImage, _>("missing".to_string());
        assert!(render_page(&doc, 0, &opts(50.0), &mut src, &mut Fonts::default()).is_err());
        let preview = RenderOptions { dpi: 50.0, preview: true, hq: false };
        assert!(render_page(&doc, 0, &preview, &mut src, &mut Fonts::default()).is_ok());
    }

    #[test]
    fn rotation_mapping_matches_full_rotation() {
        // Cropping in rotated space must equal rotating first and cropping after.
        let img = gradient(64, 48).img;
        for rot in [0, 90, 180, 270] {
            let rotated = match rot {
                90 => imageops::rotate90(&*img),
                180 => imageops::rotate180(&*img),
                270 => imageops::rotate270(&*img),
                _ => (*img).clone(),
            };
            let crop = (8.0, 4.0, 20.0, 16.0);
            let a = resize_rotated(&img, rot, crop, 20, 16, false);
            let b = resize_region(&rotated, crop, 20, 16, false);
            let diff: u32 = a.pixels().zip(b.pixels()).map(|(p, q)| (p[0] as i32 - q[0] as i32).unsigned_abs() + (p[1] as i32 - q[1] as i32).unsigned_abs()).max().unwrap();
            assert!(diff <= 6, "rotation {rot}: max diff {diff}");
        }
    }

    #[test]
    fn disc_is_white_outside_ring() {
        let doc = Doc {
            mode: Mode::Disc,
            disc: Disc {
                background: "#3355aa".into(),
                texts: vec![TextItem { text: "Summer 2026".into(), ..Default::default() }],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut src = |_: &str| Ok(gradient(10, 10));
        let r = render_page(&doc, 0, &opts(100.0), &mut src, &mut Fonts::default()).unwrap();
        let (w, h) = r.image.dimensions();
        assert_eq!(r.image.get_pixel(0, 0).0, [255, 255, 255], "corner");
        assert_eq!(r.image.get_pixel(w / 2, h / 2).0, [255, 255, 255], "hub");
        // Between hub and edge: background colour.
        let ring_x = w / 2 + px(35.0, 100.0) as u32;
        assert_eq!(r.image.get_pixel(ring_x, h / 2).0, [0x33, 0x55, 0xaa]);
    }
}
