//! Turns a [`Doc`] page into pixels. The preview and the print use this same
//! code path (only the DPI differs), so what you see is what prints.

use crate::imaging::{apply_adjust, apply_detail, blur_mm, resize_region, SourceImage};
use crate::layout::{self, Rect};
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

/// Where something goes on the canvas, in pixels. May reach past its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PixelBox {
    x: i64,
    y: i64,
    w: u32,
    h: u32,
}

impl PixelBox {
    /// For a rectangle in mm; neighbours share edges exactly.
    fn new(r: &Rect, dpi: f32) -> Self {
        let at = |mm: f32| px(mm, dpi).round() as i64;
        let (x, y) = (at(r.x), at(r.y));
        PixelBox { x, y, w: (at(r.x + r.w) - x).max(1) as u32, h: (at(r.y + r.h) - y).max(1) as u32 }
    }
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
    /// Index into the document's placements on a free-form sheet.
    pub item: Option<usize>,
    /// Size the photo itself is printed at, in mm.
    pub size_mm: [f32; 2],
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

fn render_photos(doc: &Doc, page: usize, opts: &RenderOptions, src: &mut Source) -> Result<Rendered, String> {
    let pl = layout::photo_page(doc, page)?;
    let (pw, ph) = (px(pl.w_mm, opts.dpi).round() as u32, px(pl.h_mm, opts.dpi).round() as u32);
    let mut canvas = RgbImage::from_pixel(pw.max(1), ph.max(1), WHITE);
    let mut cells = Vec::with_capacity(pl.cells.len());
    for cell in pl.cells {
        let photo = layout::shown(doc, &cell);
        let target = PixelBox::new(&cell.rect, opts.dpi);
        let auto_rotate = doc.auto_rotate && cell.item.is_none();
        let placed = match src(&photo.path) {
            Ok(s) => draw_photo(&mut canvas, &s, &photo, target, cell.tilt, auto_rotate, opts),
            Err(_) if opts.preview => {
                fill_rect(&mut canvas, target, [235, 235, 240]);
                Placed::default()
            }
            Err(e) => return Err(e),
        };
        let r = cell.rect;
        cells.push(CellInfo {
            x: r.x / pl.w_mm,
            y: r.y / pl.h_mm,
            w: r.w / pl.w_mm,
            h: r.h / pl.h_mm,
            target: CellTarget::Photo(cell.photo),
            item: cell.item,
            size_mm: placed.size_mm,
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
    size_mm: [f32; 2],
    crop_w: f32,
    crop_h: f32,
    cx: f32,
    cy: f32,
    ppi: f32,
}

/// Draws `photo` into the pixel box `cell`, which is then turned by `tilt` degrees.
fn draw_photo(canvas: &mut RgbImage, s: &SourceImage, photo: &Photo, cell: PixelBox, tilt: f32, auto_rotate: bool, opts: &RenderOptions) -> Placed {
    let img = &*s.img;
    let (iw, ih) = (img.width() as f64, img.height() as f64);
    let (cell_w, cell_h) = (cell.w as f64, cell.h as f64);
    let rot = layout::final_rotation(photo.rotation, auto_rotate, (iw, ih), (cell_w, cell_h));
    let (rw, rh) = if rot % 180 == 0 { (iw, ih) } else { (ih, iw) };
    let proxy_scale = s.orig_w.max(s.orig_h) as f64 / iw.max(ih);

    let (target, (x, y, w, h)) = match photo.fit {
        Fit::Fill => {
            let aspect = cell_w / cell_h;
            let (mut w, mut h) = if rw / rh > aspect { (rh * aspect, rh) } else { (rw, rw / aspect) };
            let zoom = (photo.zoom as f64).clamp(1.0, 5.0);
            w /= zoom;
            h /= zoom;
            let x = (photo.cx.clamp(0.0, 1.0) as f64 * rw - w / 2.0).clamp(0.0, rw - w);
            let y = (photo.cy.clamp(0.0, 1.0) as f64 * rh - h / 2.0).clamp(0.0, rh - h);
            (cell, (x, y, w, h))
        }
        Fit::Fit => {
            let scale = (cell_w / rw).min(cell_h / rh);
            let side = |len: f64, max: u32| ((len * scale).round() as u32).clamp(1, max);
            let (dw, dh) = (side(rw, cell.w), side(rh, cell.h));
            let at = PixelBox { x: cell.x + ((cell.w - dw) / 2) as i64, y: cell.y + ((cell.h - dh) / 2) as i64, w: dw, h: dh };
            (at, (0.0, 0.0, rw, rh))
        }
    };
    paste(canvas, photo, img, rot, (x, y, w, h), Tilted::new(target, tilt), opts);

    let mm = |pixels: u32| pixels as f32 / opts.dpi * 25.4;
    Placed {
        size_mm: [mm(target.w), mm(target.h)],
        crop_w: (w / rw) as f32,
        crop_h: (h / rh) as f32,
        cx: ((x + w / 2.0) / rw) as f32,
        cy: ((y + h / 2.0) / rh) as f32,
        ppi: (w * proxy_scale / (target.w as f64 / opts.dpi as f64)) as f32,
    }
}

/// A box turned clockwise around its centre.
#[derive(Clone, Copy)]
struct Tilted {
    at: PixelBox,
    sin: f64,
    cos: f64,
}

impl Tilted {
    fn new(at: PixelBox, degrees: f32) -> Self {
        let (sin, cos) = (degrees as f64).to_radians().sin_cos();
        Tilted { at, sin, cos }
    }

    fn is_straight(&self) -> bool {
        self.sin == 0.0
    }

    fn half(&self) -> (f64, f64) {
        (self.at.w as f64 / 2.0, self.at.h as f64 / 2.0)
    }

    fn centre(&self) -> (f64, f64) {
        (self.at.x as f64 + self.half().0, self.at.y as f64 + self.half().1)
    }

    /// Canvas position → position in the straightened box, from its top left corner.
    fn inside(&self, x: f64, y: f64) -> (f64, f64) {
        let ((cx, cy), (hw, hh)) = (self.centre(), self.half());
        let (dx, dy) = (x - cx, y - cy);
        (dx * self.cos + dy * self.sin + hw, dy * self.cos - dx * self.sin + hh)
    }

    /// Canvas columns and rows the turned box touches.
    fn covers(&self, (cw, ch): (u32, u32)) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
        let ((cx, cy), (hw, hh)) = (self.centre(), self.half());
        let (rx, ry) = (hw * self.cos.abs() + hh * self.sin.abs(), hw * self.sin.abs() + hh * self.cos.abs());
        let range = |c: f64, r: f64, max: u32| (c - r).floor().clamp(0.0, max as f64) as u32..(c + r).ceil().clamp(0.0, max as f64) as u32;
        (range(cx, rx, cw), range(cy, ry, ch))
    }
}

/// Scales `crop` (in the coordinates of the photo turned by `rot`) onto `target`, with the
/// photo's adjustments. Works only on the part that can show up on the canvas: a frame can
/// be larger than the page or hang over its edge.
fn paste(canvas: &mut RgbImage, photo: &Photo, img: &RgbImage, rot: i32, crop: (f64, f64, f64, f64), target: Tilted, opts: &RenderOptions) {
    let (w, h) = (target.at.w, target.at.h);
    let (cw, ch) = (canvas.width() as f64, canvas.height() as f64);
    let corners = [(0.0, 0.0), (cw, 0.0), (0.0, ch), (cw, ch)].map(|(x, y)| target.inside(x, y));
    // Blurring needs to see what lies just outside.
    let px_per_mm = px(1.0, opts.dpi);
    let reach = (blur_mm(&photo.adjust) * px_per_mm * 3.0) as f64;
    let span = |at: [f64; 4], len: u32| {
        let (lo, hi) = at.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        ((lo - reach).floor().clamp(0.0, len as f64) as u32, (hi + reach).ceil().clamp(0.0, len as f64) as u32)
    };
    let ((x0, x1), (y0, y1)) = (span(corners.map(|c| c.0), w), span(corners.map(|c| c.1), h));
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let (sx, sy) = (crop.2 / w as f64, crop.3 / h as f64);
    let part = (crop.0 + x0 as f64 * sx, crop.1 + y0 as f64 * sy, (x1 - x0) as f64 * sx, (y1 - y0) as f64 * sy);
    let mut pixels = resize_rotated(img, rot, part, x1 - x0, y1 - y0, opts.hq);
    apply_adjust(&mut pixels, &photo.adjust);
    apply_detail(&mut pixels, &photo.adjust, px_per_mm);

    let opacity = 1.0 - photo.adjust.transparency.clamp(0.0, 100.0) / 100.0;
    if target.is_straight() && opacity >= 1.0 {
        imageops::replace(canvas, &pixels, target.at.x + x0 as i64, target.at.y + y0 as i64);
    } else {
        blend(canvas, &pixels, (x0, y0), target, opacity);
    }
}

/// Lays `pixels` — the part of the straightened `target` starting at `origin` — over the
/// canvas, with smooth edges.
fn blend(canvas: &mut RgbImage, pixels: &RgbImage, origin: (u32, u32), target: Tilted, opacity: f32) {
    let (cols, rows) = target.covers(canvas.dimensions());
    if cols.is_empty() || rows.is_empty() {
        return;
    }
    let (w, h) = (target.at.w as f32, target.at.h as f32);
    let (pw, ph) = pixels.dimensions();
    let src = pixels.as_raw();
    let draw_row = |y: u32, row: &mut [u8]| {
        for x in cols.clone() {
            // This pixel's centre, seen from the straightened box.
            let (u, v) = target.inside(x as f64 + 0.5, y as f64 + 0.5);
            let (u, v) = (u as f32, v as f32);
            let cover = (u.min(w - u) + 0.5).clamp(0.0, 1.0) * (v.min(h - v) + 0.5).clamp(0.0, 1.0) * opacity;
            if cover <= 0.0 {
                continue;
            }
            // Between the four nearest pixels.
            let along = |t: f32, start: u32, len: u32| {
                let t = (t - start as f32 - 0.5).clamp(0.0, (len - 1) as f32);
                (t as usize, (t as usize + 1).min(len as usize - 1), t.fract())
            };
            let ((l, r, fx), (t, b, fy)) = (along(u, origin.0, pw), along(v, origin.1, ph));
            let out = &mut row[x as usize * 3..x as usize * 3 + 3];
            for k in 0..3 {
                let at = |cx: usize, cy: usize| src[(cy * pw as usize + cx) * 3 + k] as f32;
                let top = at(l, t) + (at(r, t) - at(l, t)) * fx;
                let bottom = at(l, b) + (at(r, b) - at(l, b)) * fx;
                let value = top + (bottom - top) * fy;
                out[k] = (out[k] as f32 + (value - out[k] as f32) * cover).round() as u8;
            }
        }
    };

    // A full page at print resolution has some 50 million pixels: share them out.
    let stride = canvas.width() as usize * 3;
    let area = &mut canvas.as_flat_samples_mut().samples[rows.start as usize * stride..rows.end as usize * stride];
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let share = rows.len().div_ceil(workers);
    std::thread::scope(|s| {
        for (i, lines) in area.chunks_mut(share * stride).enumerate() {
            let (draw_row, first) = (&draw_row, rows.start as usize + i * share);
            s.spawn(move || lines.chunks_mut(stride).enumerate().for_each(|(j, row)| draw_row((first + j) as u32, row)));
        }
    });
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

fn fill_rect(canvas: &mut RgbImage, r: PixelBox, color: [u8; 3]) {
    let (cw, ch) = canvas.dimensions();
    for y in r.y.max(0)..(r.y + r.h as i64).min(ch as i64) {
        for x in r.x.max(0)..(r.x + r.w as i64).min(cw as i64) {
            canvas.put_pixel(x as u32, y as u32, Rgb(color));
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
        let r = Rect { x: (w_mm - outer) / 2.0, y: (h_mm - outer) / 2.0, w: outer, h: outer };
        match src(&photo.path) {
            Ok(s) => {
                let placed = draw_photo(&mut canvas, &s, photo, PixelBox::new(&r, dpi), 0.0, false, opts);
                cells.push(CellInfo {
                    x: r.x / w_mm,
                    y: r.y / h_mm,
                    w: r.w / w_mm,
                    h: r.h / h_mm,
                    target: CellTarget::Disc,
                    item: None,
                    size_mm: placed.size_mm,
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
    use crate::model::{Disc, Layout, Placement, TextItem};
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

    /// Columns and rows that carry ink, as (first, last + 1).
    fn ink(img: &RgbImage) -> ((u32, u32), (u32, u32)) {
        let inked: Vec<(u32, u32)> = img.enumerate_pixels().filter(|(_, _, p)| p[2] < 250).map(|(x, y, _)| (x, y)).collect();
        let span = |v: Vec<u32>| (*v.iter().min().unwrap(), v.iter().max().unwrap() + 1);
        (span(inked.iter().map(|p| p.0).collect()), span(inked.iter().map(|p| p.1).collect()))
    }

    fn free(placements: Vec<Placement>) -> Doc {
        Doc { layout: Layout::Free, photos: vec![photo("a")], placements, ..Default::default() }
    }

    #[test]
    fn free_prints_have_the_exact_size_and_place() {
        let mut src = |_: &str| Ok(gradient(400, 300));
        // 254 dpi: ten pixels per millimetre. Shapes on purpose unlike the photo's.
        for (x, y, w, h) in [(10.0, 20.0, 35.0, 45.0), (3.0, 3.0, 50.8, 50.8), (20.5, 60.2, 70.0, 12.3)] {
            let doc = free(vec![Placement { x, y, w, h, ..Default::default() }]);
            let r = render_page(&doc, 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
            let px = |mm: f32| (mm * 10.0).round() as u32;
            assert_eq!(ink(&r.image), ((px(x), px(x + w)), (px(y), px(y + h))));
            let [sw, sh] = r.cells[0].size_mm;
            assert!((sw - w).abs() < 0.06 && (sh - h).abs() < 0.06);
            assert_eq!(r.cells[0].item, Some(0));
        }
    }

    #[test]
    fn prints_over_the_edge_are_cut_not_squeezed() {
        let mut src = |_: &str| Ok(gradient(1000, 1000));
        let p = Placement { x: -50.0, y: -20.0, w: 100.0, h: 100.0, ..Default::default() };
        let r = render_page(&free(vec![p]), 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        assert_eq!(ink(&r.image), ((0, 500), (0, 800)));
        // The paper's corner shows the photo's middle column and the row a fifth of the way down.
        let corner = r.image.get_pixel(0, 0);
        assert!((corner[0] as i32 - 127).abs() <= 2 && (corner[1] as i32 - 51).abs() <= 2, "{corner:?}");
        // Far bigger than the page: must not try to scale the whole thing.
        let huge = Placement { x: -900.0, y: -900.0, w: 2000.0, h: 2000.0, ..Default::default() };
        assert!(render_page(&free(vec![huge]), 0, &opts(720.0), &mut src, &mut Fonts::default()).is_ok());
    }

    #[test]
    fn tilted_prints_turn_around_their_centre() {
        let mut src = |_: &str| Ok(gradient(600, 300));
        let p = Placement { x: 20.0, y: 40.0, w: 60.0, h: 30.0, tilt: 30.0, ..Default::default() };
        let r = render_page(&free(vec![p.clone()]), 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        // Same box as the layout reckons with.
        let b = p.bounds();
        let ((x0, x1), (y0, y1)) = ink(&r.image);
        for (px, mm) in [(x0, b.x), (x1, b.x + b.w), (y0, b.y), (y1, b.y + b.h)] {
            assert!((px as f32 - mm * 10.0).abs() <= 2.0, "{px} px, expected {mm} mm");
        }
        // Along the frame's own long axis, 20 mm to either side of the centre (50, 55) mm: clockwise means down on the right.
        let at = |mm: f32| {
            let (sin, cos) = 30f32.to_radians().sin_cos();
            r.image.get_pixel(((50.0 + mm * cos) * 10.0) as u32, ((55.0 + mm * sin) * 10.0) as u32).0
        };
        for (mm, red) in [(-20.0, 43), (0.0, 127), (20.0, 212)] {
            assert!((at(mm)[0] as i32 - red).abs() <= 3 && (at(mm)[1] as i32 - 127).abs() <= 3, "{mm} mm: {:?}", at(mm));
        }
        assert_eq!(r.image.get_pixel(b.x as u32 * 10 + 20, b.y as u32 * 10 + 20).0, [255; 3], "corner of the box stays white");
    }

    #[test]
    fn see_through_prints_mix_with_what_is_below() {
        let mut d = free(vec![Placement { x: 10.0, y: 10.0, w: 40.0, h: 40.0, ..Default::default() }, Placement { photo: 1, x: 30.0, y: 10.0, w: 40.0, h: 40.0, ..Default::default() }]);
        d.photos.push(photo("b"));
        d.photos[1].adjust.transparency = 75.0;
        let flat = |c: u8| SourceImage { img: Arc::new(RgbImage::from_pixel(50, 50, Rgb([c; 3]))), orig_w: 50, orig_h: 50 };
        let mut src = |p: &str| Ok(if p == "a" { flat(100) } else { flat(0) });
        let r = render_page(&d, 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        let at = |x: u32| r.image.get_pixel(x * 10 + 5, 300)[0];
        assert_eq!((at(20), at(40), at(60)), (100, 75, 191), "alone, overlapping, over white paper");
    }

    #[test]
    fn each_print_has_its_own_turn_and_crop() {
        let mut src = |_: &str| Ok(gradient(400, 400));
        let at = |x, rotation, zoom, cx| Placement { x, y: 10.0, w: 20.0, h: 20.0, rotation, zoom, cx, ..Default::default() };
        let doc = free(vec![at(5.0, 0, 1.0, 0.5), at(30.0, 180, 1.0, 0.5), at(55.0, 0, 4.0, 1.0)]);
        let r = render_page(&doc, 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        let red = |mm: u32| r.image.get_pixel(mm * 10, 200)[0];
        assert!(red(6) < 30 && red(24) > 220, "upright: dark to bright");
        assert!(red(31) > 220 && red(49) < 30, "turned half round");
        assert!(red(56) > 180, "zoomed into the right side");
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
        let preview = RenderOptions { preview: true, hq: false, ..opts(50.0) };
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
