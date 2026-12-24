//! Turns a [`Doc`] page into pixels. The preview and the print use this same
//! code path (only the DPI differs), so what you see is what prints.

use crate::color::{by_rows, from_srgb, store, Rgb16};
use crate::develop::{detail, detail_reach_mm, Maps, Place, Recipe};
use crate::imaging::{resize_region, SourceImage};
use crate::layout::{self, Rect};
use crate::model::{parse_color, Doc, Fit, Mode, Photo, TextStyle, DISC_INNER_RANGE, DISC_OUTER_RANGE};
use crate::paper::DISC_MM;
use crate::text::{draw_text, Fonts, TextPath};
use image::{imageops, GenericImageView, Rgb};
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
    /// How far the photo is turned clockwise: 0, 90, 180 or 270.
    pub turn: i32,
    /// Pixels per inch the original photo delivers in this cell.
    pub ppi: f32,
}

pub struct Rendered {
    pub image: Rgb16,
    pub cells: Vec<CellInfo>,
}

/// Finds the picture for a photo, with its spots already removed.
pub type Source<'a> = dyn FnMut(&Photo) -> Result<SourceImage, String> + 'a;

const WHITE: Rgb<u16> = Rgb([65535; 3]);
const TRAY: [u8; 3] = [214, 217, 224];
const DISC_SILVER: [u8; 3] = [238, 240, 244];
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
    let mut canvas = Rgb16::from_pixel(pw.max(1), ph.max(1), WHITE);
    let mut cells = Vec::with_capacity(pl.cells.len());
    for cell in pl.cells {
        let photo = layout::shown(doc, &cell);
        let target = PixelBox::new(&cell.rect, opts.dpi);
        let auto_rotate = doc.auto_rotate && cell.item.is_none();
        let placed = match src(&photo) {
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
            turn: placed.turn,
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
    turn: i32,
    ppi: f32,
}

/// How a photo lies in its frame.
struct Framing {
    /// Quarter turns, in degrees.
    rot: i32,
    /// The part of the frame that the photo covers.
    target: PixelBox,
    /// The part of the turned photo that shows: x, y, width, height.
    crop: (f64, f64, f64, f64),
}

fn frame(photo: &Photo, (iw, ih): (f64, f64), cell: PixelBox, auto_rotate: bool) -> Framing {
    let (cell_w, cell_h) = (cell.w as f64, cell.h as f64);
    let rot = layout::final_rotation(photo.rotation, auto_rotate, (iw, ih), (cell_w, cell_h));
    let (rw, rh) = if rot % 180 == 0 { (iw, ih) } else { (ih, iw) };
    let (target, crop) = match photo.fit {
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
    Framing { rot, target, crop }
}

/// How many pixels per inch every print on every sheet gets from its photo, as (index of the
/// photo, resolution). `sizes` has the photos' widths and heights in pixels.
pub fn resolutions(doc: &Doc, sizes: &[[u32; 2]]) -> Result<Vec<(usize, f32)>, String> {
    const DPI: f32 = 300.0; // only for rounding
    let mut out = Vec::new();
    for page in 0..layout::page_count(doc) {
        for cell in layout::photo_page(doc, page)?.cells {
            let Some(&[w, h]) = sizes.get(cell.photo).filter(|s| s[0] > 0 && s[1] > 0) else { continue };
            let auto_rotate = doc.auto_rotate && cell.item.is_none();
            let f = frame(&layout::shown(doc, &cell), (w as f64, h as f64), PixelBox::new(&cell.rect, DPI), auto_rotate);
            out.push((cell.photo, (f.crop.2 / f.target.w as f64) as f32 * DPI));
        }
    }
    Ok(out)
}

/// Draws `photo` into the pixel box `cell`, which is then turned by `tilt` degrees.
fn draw_photo(canvas: &mut Rgb16, s: &SourceImage, photo: &Photo, cell: PixelBox, tilt: f32, auto_rotate: bool, opts: &RenderOptions) -> Placed {
    let (iw, ih) = (s.img.width() as f64, s.img.height() as f64);
    let Framing { rot, target, crop: (x, y, w, h) } = frame(photo, (iw, ih), cell, auto_rotate);
    let (rw, rh) = if rot % 180 == 0 { (iw, ih) } else { (ih, iw) };
    let proxy_scale = s.orig_w.max(s.orig_h) as f64 / iw.max(ih);
    let recipe = Recipe::new(&photo.adjust);
    let piece = Piece {
        photo,
        source: s,
        maps: recipe.as_ref().and_then(|r| r.maps(s)),
        recipe,
        rot,
        crop: (x, y, w, h),
        size: (target.w, target.h),
        px_per_mm: px(1.0, opts.dpi),
        hq: opts.hq,
    };
    piece.paste(canvas, Tilted::new(target, tilt));

    let mm = |pixels: u32| pixels as f32 / opts.dpi * 25.4;
    Placed {
        size_mm: [mm(target.w), mm(target.h)],
        crop_w: (w / rw) as f32,
        crop_h: (h / rh) as f32,
        cx: ((x + w / 2.0) / rw) as f32,
        cy: ((y + h / 2.0) / rh) as f32,
        turn: rot,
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

/// An sRGB colour as the page stores it.
fn ink(c: [u8; 3]) -> [u16; 3] {
    store(from_srgb(c))
}

/// A photo in its frame, before the frame is tilted. Works in parts, so that a full page at
/// print resolution (some 50 million pixels) never has to exist twice.
struct Piece<'a> {
    photo: &'a Photo,
    source: &'a SourceImage,
    recipe: Option<Recipe>,
    maps: Option<&'a Maps>,
    /// Quarter turns, in degrees.
    rot: i32,
    /// What the frame shows, in pixels of the turned photo: x, y, width, height.
    crop: (f64, f64, f64, f64),
    /// The frame in pixels of the page.
    size: (u32, u32),
    px_per_mm: f32,
    hq: bool,
}

impl Piece<'_> {
    /// The finished pixels of part of the frame.
    fn part(&self, x: u32, y: u32, w: u32, h: u32) -> Rgb16 {
        // Sharpening and blurring need to see what lies just outside.
        let reach = (detail_reach_mm(&self.photo.adjust) * self.px_per_mm).ceil() as u32;
        let (left, top) = (x.saturating_sub(reach), y.saturating_sub(reach));
        let (right, bottom) = ((x + w + reach).min(self.size.0), (y + h + reach).min(self.size.1));
        let (sx, sy) = (self.crop.2 / self.size.0 as f64, self.crop.3 / self.size.1 as f64);
        let from = (self.crop.0 + left as f64 * sx, self.crop.1 + top as f64 * sy, (right - left) as f64 * sx, (bottom - top) as f64 * sy);
        let mut pixels = resize_rotated(&self.source.img, self.rot, from, right - left, bottom - top, self.hq);
        if let Some(recipe) = &self.recipe {
            recipe.develop(&mut pixels, self.maps, &self.place((left, top), (from.0, from.1), (sx, sy)));
        }
        if reach == 0 {
            return pixels;
        }
        detail(&mut pixels, &self.photo.adjust, self.px_per_mm);
        pixels.view(x - left, y - top, w, h).to_image()
    }

    /// Where a part lies in the photo and in the frame. `at` is its corner in the frame, `from`
    /// the same in the turned photo, `step` the size of a page pixel there.
    fn place(&self, at: (u32, u32), from: (f64, f64), step: (f64, f64)) -> Place {
        let (w, h) = (self.source.img.width() as f64, self.source.img.height() as f64);
        let f = |x: f64, y: f64| ((x / w) as f32, (y / h) as f32);
        let photo = match self.rot {
            90 => [f(from.1, h - from.0), f(0.0, -step.0), f(step.1, 0.0)],
            180 => [f(w - from.0, h - from.1), f(-step.0, 0.0), f(0.0, -step.1)],
            270 => [f(w - from.1, from.0), f(0.0, step.0), f(-step.1, 0.0)],
            _ => [f(from.0, from.1), f(step.0, 0.0), f(0.0, step.1)],
        };
        let (fw, fh) = (self.size.0 as f32, self.size.1 as f32);
        Place { photo, frame: [(at.0 as f32 / fw, at.1 as f32 / fh), (1.0 / fw, 1.0 / fh)], aspect: (w / h) as f32 }
    }

    /// Draws the part of the frame that shows up on the canvas: it can be larger than the page
    /// or hang over its edge.
    fn paste(&self, canvas: &mut Rgb16, target: Tilted) {
        let (cw, ch) = (canvas.width() as f64, canvas.height() as f64);
        let corners = [(0.0, 0.0), (cw, 0.0), (0.0, ch), (cw, ch)].map(|(x, y)| target.inside(x, y));
        let span = |at: [f64; 4], len: u32| {
            let (lo, hi) = at.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
            (lo.floor().clamp(0.0, len as f64) as u32, hi.ceil().clamp(0.0, len as f64) as u32)
        };
        let ((x0, x1), (y0, y1)) = (span(corners.map(|c| c.0), self.size.0), span(corners.map(|c| c.1), self.size.1));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // Large enough that looking beyond their edges doesn't take most of the time.
        let rows = 64.max(2 * (detail_reach_mm(&self.photo.adjust) * self.px_per_mm) as usize);
        let width = (x1 - x0) as usize * 3;
        let fill = |area: &mut [u16], stride: usize, skip: usize| {
            by_rows(area, stride, rows, |first, lines| {
                let part = self.part(x0, y0 + first as u32, x1 - x0, (lines.len() / stride) as u32);
                for (line, from) in lines.chunks_mut(stride).zip(part.as_raw().chunks(width)) {
                    line[skip..skip + width].copy_from_slice(from);
                }
            });
        };

        let opacity = 1.0 - self.photo.adjust.transparency.clamp(0.0, 100.0) / 100.0;
        if target.is_straight() && opacity >= 1.0 {
            let stride = canvas.width() as usize * 3;
            let top = (target.at.y + y0 as i64) as usize;
            let left = (target.at.x + x0 as i64) as usize * 3;
            fill(&mut canvas.as_mut()[top * stride..(top + (y1 - y0) as usize) * stride], stride, left);
        } else {
            let mut pixels = Rgb16::new(x1 - x0, y1 - y0);
            fill(&mut pixels, width, 0);
            blend(canvas, &pixels, (x0, y0), target, opacity);
        }
    }
}

/// Lays `pixels` — the part of the straightened `target` starting at `origin` — over the
/// canvas, with smooth edges.
fn blend(canvas: &mut Rgb16, pixels: &Rgb16, origin: (u32, u32), target: Tilted, opacity: f32) {
    let (cols, rows) = target.covers(canvas.dimensions());
    if cols.is_empty() || rows.is_empty() {
        return;
    }
    let (w, h) = (target.at.w as f32, target.at.h as f32);
    let (pw, ph) = pixels.dimensions();
    let src = pixels.as_raw();
    let draw_row = |y: u32, row: &mut [u16]| {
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
                out[k] = (out[k] as f32 + (value - out[k] as f32) * cover).round() as u16;
            }
        }
    };
    let stride = canvas.width() as usize * 3;
    let area = &mut canvas.as_mut()[rows.start as usize * stride..rows.end as usize * stride];
    by_rows(area, stride, 64, |first, lines| {
        lines.chunks_mut(stride).enumerate().for_each(|(i, row)| draw_row(rows.start + (first + i) as u32, row));
    });
}

/// Resizes the crop `(x, y, w, h)` — given in the *rotated* photo's coordinates — to
/// `out_w × out_h`, rotating only the small result instead of the whole photo.
fn resize_rotated(img: &Rgb16, rot: i32, crop: (f64, f64, f64, f64), out_w: u32, out_h: u32, hq: bool) -> Rgb16 {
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

fn fill_rect(canvas: &mut Rgb16, r: PixelBox, color: [u8; 3]) {
    let color = ink(color);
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

    let mut canvas = Rgb16::from_pixel(pw, ph, Rgb(ink(parse_color(&disc.background))));
    let mut cells = Vec::new();

    if let Some(photo) = &disc.photo {
        let r = Rect { x: (w_mm - outer) / 2.0, y: (h_mm - outer) / 2.0, w: outer, h: outer };
        match src(photo) {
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
                    turn: placed.turn,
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
        draw_text(&mut canvas, &font, &t.text, em, ink(parse_color(&t.color)), path);
    }

    // Keep only the printable ring; everything else gets no ink.
    let (r_disc, r_hole) = (px(DISC_MM / 2.0, dpi), px(DISC_HOLE_MM / 2.0, dpi));
    let (silver, tray) = (ink(DISC_SILVER), ink(TRAY));
    for (x, y, p) in canvas.enumerate_pixels_mut() {
        let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
        let keep = (r_out - d + 0.5).clamp(0.0, 1.0) * (d - r_in + 0.5).clamp(0.0, 1.0);
        if keep >= 1.0 {
            continue;
        }
        let under = if !opts.preview {
            WHITE.0
        } else if d <= r_disc && d >= r_hole {
            silver
        } else {
            tray
        };
        for k in 0..3 {
            p[k] = (p[k] as f32 * keep + under[k] as f32 * (1.0 - keep)).round() as u16;
        }
    }
    Ok(Rendered { image: canvas, cells })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{light, oklab, Output, Space};
    use crate::model::{Adjust, Disc, Layout, Placement, Tone, TextItem};
    use image::RgbImage;

    fn gradient(w: u32, h: u32) -> SourceImage {
        SourceImage::new(Rgb16::from_fn(w, h, |x, y| Rgb(super::ink([(x * 255 / w) as u8, (y * 255 / h) as u8, 160]))), w, h)
    }

    /// The page as sRGB numbers.
    fn seen(r: &Rendered) -> RgbImage {
        Output::Space(Space::Srgb).finish(&r.image, 0.0)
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
        let mut src = |_: &Photo| Ok(gradient(400, 300));
        // 254 dpi: ten pixels per millimetre. Shapes on purpose unlike the photo's.
        for (x, y, w, h) in [(10.0, 20.0, 35.0, 45.0), (3.0, 3.0, 50.8, 50.8), (20.5, 60.2, 70.0, 12.3)] {
            let doc = free(vec![Placement { x, y, w, h, ..Default::default() }]);
            let r = render_page(&doc, 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
            let px = |mm: f32| (mm * 10.0).round() as u32;
            assert_eq!(ink(&seen(&r)), ((px(x), px(x + w)), (px(y), px(y + h))));
            let [sw, sh] = r.cells[0].size_mm;
            assert!((sw - w).abs() < 0.06 && (sh - h).abs() < 0.06);
            assert_eq!(r.cells[0].item, Some(0));
        }
    }

    #[test]
    fn prints_over_the_edge_are_cut_not_squeezed() {
        let mut src = |_: &Photo| Ok(gradient(1000, 1000));
        let p = Placement { x: -50.0, y: -20.0, w: 100.0, h: 100.0, ..Default::default() };
        let r = render_page(&free(vec![p]), 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        assert_eq!(ink(&seen(&r)), ((0, 500), (0, 800)));
        // The paper's corner shows the photo's middle column and the row a fifth of the way down.
        let corner = seen(&r).get_pixel(0, 0).0;
        assert!((corner[0] as i32 - 127).abs() <= 2 && (corner[1] as i32 - 51).abs() <= 2, "{corner:?}");
        // Far bigger than the page: must not try to scale the whole thing.
        let huge = Placement { x: -900.0, y: -900.0, w: 2000.0, h: 2000.0, ..Default::default() };
        assert!(render_page(&free(vec![huge]), 0, &opts(720.0), &mut src, &mut Fonts::default()).is_ok());
    }

    #[test]
    fn tilted_prints_turn_around_their_centre() {
        let mut src = |_: &Photo| Ok(gradient(600, 300));
        let p = Placement { x: 20.0, y: 40.0, w: 60.0, h: 30.0, tilt: 30.0, ..Default::default() };
        let r = render_page(&free(vec![p.clone()]), 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        // Same box as the layout reckons with.
        let b = p.bounds();
        let ((x0, x1), (y0, y1)) = ink(&seen(&r));
        for (px, mm) in [(x0, b.x), (x1, b.x + b.w), (y0, b.y), (y1, b.y + b.h)] {
            assert!((px as f32 - mm * 10.0).abs() <= 2.0, "{px} px, expected {mm} mm");
        }
        // Along the frame's own long axis, 20 mm to either side of the centre (50, 55) mm: clockwise means down on the right.
        let at = |mm: f32| {
            let (sin, cos) = 30f32.to_radians().sin_cos();
            seen(&r).get_pixel(((50.0 + mm * cos) * 10.0) as u32, ((55.0 + mm * sin) * 10.0) as u32).0
        };
        for (mm, red) in [(-20.0, 43), (0.0, 127), (20.0, 212)] {
            assert!((at(mm)[0] as i32 - red).abs() <= 3 && (at(mm)[1] as i32 - 127).abs() <= 3, "{mm} mm: {:?}", at(mm));
        }
        assert_eq!(seen(&r).get_pixel(b.x as u32 * 10 + 20, b.y as u32 * 10 + 20).0, [255; 3], "corner of the box stays white");
    }

    #[test]
    fn see_through_prints_mix_with_what_is_below() {
        let mut d = free(vec![Placement { x: 10.0, y: 10.0, w: 40.0, h: 40.0, ..Default::default() }, Placement { photo: 1, x: 30.0, y: 10.0, w: 40.0, h: 40.0, ..Default::default() }]);
        d.photos.push(photo("b"));
        d.photos[1].adjust.transparency = 75.0;
        let flat = |c: u8| SourceImage::new(Rgb16::from_pixel(50, 50, Rgb(super::ink([c; 3]))), 50, 50);
        let mut src = |p: &Photo| Ok(if p.path == "a" { flat(100) } else { flat(0) });
        let r = render_page(&d, 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        let image = seen(&r);
        let at = |x: u32| image.get_pixel(x * 10 + 5, 300)[0] as i32;
        let near = |a: i32, b: i32| (a - b).abs() <= 1;
        assert!(near(at(20), 100) && near(at(40), 79) && near(at(60), 202), "alone {}, overlapping {}, over white paper {}", at(20), at(40), at(60));
    }

    #[test]
    fn each_print_has_its_own_turn_and_crop() {
        let mut src = |_: &Photo| Ok(gradient(400, 400));
        let at = |x, rotation, zoom, cx| Placement { x, y: 10.0, w: 20.0, h: 20.0, rotation, zoom, cx, ..Default::default() };
        let doc = free(vec![at(5.0, 0, 1.0, 0.5), at(30.0, 180, 1.0, 0.5), at(55.0, 0, 4.0, 1.0)]);
        let r = render_page(&doc, 0, &opts(254.0), &mut src, &mut Fonts::default()).unwrap();
        let red = |mm: u32| seen(&r).get_pixel(mm * 10, 200)[0];
        assert!(red(6) < 30 && red(24) > 220, "upright: dark to bright");
        assert!(red(31) > 220 && red(49) < 30, "turned half round");
        assert!(red(56) > 180, "zoomed into the right side");
    }

    #[test]
    fn borderless_fills_every_pixel() {
        let doc = Doc { photos: vec![photo("a")], ..Default::default() };
        let mut src = |_: &Photo| Ok(gradient(600, 400));
        let r = render_page(&doc, 0, &opts(72.0), &mut src, &mut Fonts::default()).unwrap();
        // 4x6 at 72 dpi = 288 × 432; landscape photo auto-rotated to fill it.
        assert_eq!(r.image.dimensions(), (288, 432));
        assert!(seen(&r).pixels().all(|p| p.0 != [255, 255, 255]));
        assert_eq!(r.cells.len(), 1);
        assert!((r.cells[0].ppi - 600.0 / 6.0).abs() < 2.0, "ppi {}", r.cells[0].ppi);
    }

    #[test]
    fn bordered_keeps_white_edges() {
        let doc = Doc { layout: Layout::Four, photos: vec![photo("a")], ..Default::default() };
        let mut src = |_: &Photo| Ok(gradient(400, 300));
        let r = render_page(&doc, 0, &opts(100.0), &mut src, &mut Fonts::default()).unwrap();
        assert_eq!(seen(&r).get_pixel(2, 2).0, [255, 255, 255]);
        assert_eq!(r.cells.len(), 1);
    }

    #[test]
    fn missing_photo_fails_print_but_not_preview() {
        let doc = Doc { photos: vec![photo("gone.jpg")], ..Default::default() };
        let mut src = |_: &Photo| Err::<SourceImage, _>("missing".to_string());
        assert!(render_page(&doc, 0, &opts(50.0), &mut src, &mut Fonts::default()).is_err());
        let preview = RenderOptions { preview: true, hq: false, ..opts(50.0) };
        assert!(render_page(&doc, 0, &preview, &mut src, &mut Fonts::default()).is_ok());
    }

    #[test]
    fn rotation_mapping_matches_full_rotation() {
        // Cropping in rotated space must equal rotating first and cropping after.
        let img = gradient(64, 48).img;
        let small = |v: u16| v as i32 / 257;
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
            let diff: u32 = a.pixels().zip(b.pixels()).map(|(p, q)| small(p[0]).abs_diff(small(q[0])) + small(p[1]).abs_diff(small(q[1]))).max().unwrap();
            assert!(diff <= 6, "rotation {rot}: max diff {diff}");
        }
    }

    #[test]
    fn resolution_of_every_print() {
        // 600 × 900 pixels on 100 × 150 mm, once whole and once cropped to a quarter.
        let at = |page, zoom| Placement { page, w: 100.0, h: 150.0, zoom, ..Default::default() };
        let d = free(vec![at(0, 1.0), at(1, 2.0)]);
        let found = resolutions(&d, &[[600, 900]]).unwrap();
        assert_eq!(found.len(), 2);
        assert!((found[0].1 - 152.4).abs() < 0.3 && (found[1].1 - 76.2).abs() < 0.3, "{found:?}");
        // The same number as the page itself comes up with.
        let mut src = |_: &Photo| Ok(gradient(600, 900));
        let page = render_page(&d, 0, &opts(300.0), &mut src, &mut Fonts::default()).unwrap();
        assert!((page.cells[0].ppi - found[0].1).abs() < 0.3);
        assert!(resolutions(&d, &[[0, 0]]).unwrap().is_empty(), "nothing to say about a photo that can't be opened");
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
        let mut src = |_: &Photo| Ok(gradient(10, 10));
        let r = render_page(&doc, 0, &opts(100.0), &mut src, &mut Fonts::default()).unwrap();
        let (w, h) = r.image.dimensions();
        assert_eq!(seen(&r).get_pixel(0, 0).0, [255, 255, 255], "corner");
        assert_eq!(seen(&r).get_pixel(w / 2, h / 2).0, [255, 255, 255], "hub");
        // Between hub and edge: background colour.
        let ring_x = w / 2 + px(35.0, 100.0) as u32;
        let ring = seen(&r).get_pixel(ring_x, h / 2).0;
        assert!(ring.iter().zip([0x33u8, 0x55, 0xaa]).all(|(a, b)| a.abs_diff(b) <= 1), "{ring:?}");
    }

    /// A busy picture, so that anything out of place shows.
    fn busy(w: u32, h: u32) -> SourceImage {
        let wave = |v: f32| (127.0 + 90.0 * v.sin()) as u8;
        SourceImage::new(Rgb16::from_fn(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            Rgb(super::ink([wave(u * 23.0), wave(v * 17.0 + u * 5.0), wave((u + v) * 11.0)]))
        }), w, h)
    }

    #[test]
    fn edits_look_the_same_in_the_preview_and_in_print() {
        let mut a = Adjust { exposure: 0.4, contrast: 20.0, highlights: -60.0, shadows: 50.0, clarity: 40.0, dehaze: 20.0, vignette: -50.0, saturation: 15.0, temperature: 12.0, ..Default::default() };
        a.grading.shadows = Tone { hue: 210.0, saturation: 30.0, luminance: 5.0 };
        let mut d = free(vec![Placement { x: 10.0, y: 10.0, w: 60.0, h: 80.0, rotation: 90, zoom: 1.4, cx: 0.4, ..Default::default() }]);
        d.photos[0].adjust = a;
        let mut src = |_: &Photo| Ok(busy(900, 600));
        let mut page = |dpi| render_page(&d, 0, &opts(dpi), &mut src, &mut Fonts::default()).unwrap().image;
        let (small, large) = (page(101.6), page(406.4));
        let shrunk = imageops::resize(&large, small.width(), small.height(), imageops::FilterType::Triangle);
        // Away from the frame's edge, where the two can't have the same pixels. As the eye judges
        // it: 0.02 is about the smallest difference one can see.
        let (mut sum, mut worst, mut n) = (0.0, 0.0f32, 0);
        for y in 45..355 {
            for x in 45..275 {
                let [a, b] = [&small, &shrunk].map(|page| oklab(light(&page.get_pixel(x, y).0)));
                let off = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
                (sum, worst, n) = (sum + off, worst.max(off), n + 1);
            }
        }
        assert!(sum / (n as f32) < 0.004 && worst < 0.025, "off by {} on average, {worst} at worst", sum / n as f32);
    }

    #[test]
    fn parts_of_a_photo_join_without_a_trace() {
        // The same print in one go and in slices; blur and grain depend on what's around.
        let mut p = photo("a");
        p.adjust = Adjust { shadows: 60.0, sharpness: 80.0, blur: 15.0, grain: 40.0, vignette: 40.0, texture: 50.0, ..Default::default() };
        let source = busy(700, 500);
        let recipe = Recipe::new(&p.adjust);
        for rot in [0, 90, 180, 270] {
            let maps = recipe.as_ref().and_then(|r| r.maps(&source));
            let turned = if rot % 180 == 0 { (700.0, 500.0) } else { (500.0, 700.0) };
            let piece = Piece { photo: &p, source: &source, recipe: Recipe::new(&p.adjust), maps, rot, crop: (30.0, 20.0, turned.0 - 60.0, turned.1 - 50.0), size: (300, 260), px_per_mm: 6.0, hq: true };
            let whole = piece.part(0, 0, 300, 260);
            for (x, y, w, h) in [(0, 0, 300, 50), (40, 100, 200, 60), (100, 210, 200, 50)] {
                let part = piece.part(x, y, w, h);
                let worst = part.enumerate_pixels().map(|(i, j, p)| (0..3).map(|k| p[k].abs_diff(whole.get_pixel(x + i, y + j)[k])).max().unwrap()).max().unwrap();
                assert!(worst < 80, "turned {rot}: part at {x}, {y} is off by {worst} of 65535");
            }
        }
    }
}
