//! Text for disc labels: straight or curved along the ring, using system fonts.

use crate::model::FontFamily;
use ab_glyph::{point, Font, FontVec, GlyphId, OutlineCurve, Point};
use ab_glyph_rasterizer::Rasterizer;
use image::RgbImage;
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

/// Per family: (regular, bold) font files to try, in order. `.ttc` collections are
/// searched for the face whose weight is closest to what's asked for.
fn candidates(family: FontFamily) -> &'static [(&'static str, &'static str)] {
    match family {
        FontFamily::Sans => &[
            ("/System/Library/Fonts/Avenir Next.ttc", "/System/Library/Fonts/Avenir Next.ttc"),
            ("/System/Library/Fonts/HelveticaNeue.ttc", "/System/Library/Fonts/HelveticaNeue.ttc"),
            ("/System/Library/Fonts/Supplemental/Arial.ttf", "/System/Library/Fonts/Supplemental/Arial Bold.ttf"),
            ("C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/segoeuib.ttf"),
            ("C:/Windows/Fonts/arial.ttf", "C:/Windows/Fonts/arialbd.ttf"),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
        ],
        FontFamily::Serif => &[
            ("/System/Library/Fonts/Supplemental/Georgia.ttf", "/System/Library/Fonts/Supplemental/Georgia Bold.ttf"),
            ("/System/Library/Fonts/Times.ttc", "/System/Library/Fonts/Times.ttc"),
            ("C:/Windows/Fonts/georgia.ttf", "C:/Windows/Fonts/georgiab.ttf"),
            ("C:/Windows/Fonts/times.ttf", "C:/Windows/Fonts/timesbd.ttf"),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf"),
        ],
        FontFamily::Rounded => &[
            ("/System/Library/Fonts/Supplemental/Arial Rounded Bold.ttf", "/System/Library/Fonts/Supplemental/Arial Rounded Bold.ttf"),
            ("/System/Library/Fonts/SFNSRounded.ttf", "/System/Library/Fonts/SFNSRounded.ttf"),
            ("C:/Windows/Fonts/BRLNSR.TTF", "C:/Windows/Fonts/BRLNSB.TTF"),
        ],
        FontFamily::Script => &[
            ("/System/Library/Fonts/Supplemental/SnellRoundhand.ttc", "/System/Library/Fonts/Supplemental/SnellRoundhand.ttc"),
            ("/System/Library/Fonts/Supplemental/Brush Script.ttf", "/System/Library/Fonts/Supplemental/Brush Script.ttf"),
            ("C:/Windows/Fonts/segoesc.ttf", "C:/Windows/Fonts/segoescb.ttf"),
            ("C:/Windows/Fonts/Gabriola.ttf", "C:/Windows/Fonts/Gabriola.ttf"),
        ],
    }
}

fn load_face(path: &str, bold: bool) -> Option<FontVec> {
    let data = std::fs::read(path).ok()?;
    let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
    let target = if bold { 700 } else { 400 };
    let best = (0..count)
        .filter_map(|i| ttf_parser::Face::parse(&data, i).ok().map(|f| (i, f)))
        .min_by_key(|(_, f)| {
            let mut score = (f.weight().to_number() as i32 - target).abs();
            if f.is_italic() || f.is_oblique() {
                score += 1000;
            }
            if f.width() != ttf_parser::Width::Normal {
                score += 500;
            }
            score
        })
        .map(|(i, _)| i)?;
    FontVec::try_from_vec_and_index(data, best).ok()
}

/// Loads each (family, bold) once.
#[derive(Default)]
pub struct Fonts {
    cache: HashMap<(FontFamily, bool), Option<Arc<FontVec>>>,
}

impl Fonts {
    pub fn get(&mut self, family: FontFamily, bold: bool) -> Option<Arc<FontVec>> {
        self.cache
            .entry((family, bold))
            .or_insert_with(|| {
                let find = |fam| {
                    candidates(fam).iter().find_map(|(reg, b)| load_face(if bold { b } else { reg }, bold))
                };
                find(family).or_else(|| find(FontFamily::Sans)).map(Arc::new)
            })
            .clone()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TextPath {
    /// Centred horizontally on `cx`, vertically on `cy`.
    Straight { cx: f32, cy: f32 },
    /// Reads left→right over the top of a circle; `r` is the radius of the text's middle.
    ArcTop { cx: f32, cy: f32, r: f32 },
    /// Reads left→right along the bottom, upright.
    ArcBottom { cx: f32, cy: f32, r: f32 },
}

/// Draws `text` at `em_px` pixels per em.
pub fn draw_text(canvas: &mut RgbImage, font: &FontVec, text: &str, em_px: f32, color: [u8; 3], path: TextPath) {
    let scale = em_px / font.units_per_em().unwrap_or(1000.0);
    let half_cap = 0.35 * em_px;

    let mut glyphs: Vec<(GlyphId, f32, f32)> = Vec::new();
    let mut pen = 0.0;
    let mut prev: Option<GlyphId> = None;
    for ch in text.chars().filter(|c| !c.is_control()) {
        let id = font.glyph_id(ch);
        if let Some(p) = prev {
            pen += font.kern_unscaled(p, id) * scale;
        }
        let adv = font.h_advance_unscaled(id) * scale;
        glyphs.push((id, pen, adv));
        pen += adv;
        prev = Some(id);
    }
    let total = pen;

    for (id, x0, adv) in glyphs {
        let Some(outline) = font.outline(id) else { continue };
        let mid = x0 + adv / 2.0;
        // Position of this glyph's baseline centre, and its rotation.
        let (ox, oy, theta) = match path {
            TextPath::Straight { cx, cy } => (cx - total / 2.0 + mid, cy + half_cap, 0.0),
            TextPath::ArcTop { cx, cy, r } => {
                let rb = (r - half_cap).max(1.0);
                let phi = -FRAC_PI_2 + (mid - total / 2.0) / rb;
                (cx + rb * phi.cos(), cy + rb * phi.sin(), phi + FRAC_PI_2)
            }
            TextPath::ArcBottom { cx, cy, r } => {
                let rb = r + half_cap;
                let phi = FRAC_PI_2 - (mid - total / 2.0) / rb;
                (cx + rb * phi.cos(), cy + rb * phi.sin(), phi - FRAC_PI_2)
            }
        };
        let (sin, cos) = theta.sin_cos();
        let tf = |p: Point| {
            let lx = p.x * scale - adv / 2.0;
            let ly = -p.y * scale;
            point(ox + lx * cos - ly * sin, oy + lx * sin + ly * cos)
        };
        fill_outline(canvas, &outline.curves, tf, color);
    }
}

fn fill_outline(canvas: &mut RgbImage, curves: &[OutlineCurve], tf: impl Fn(Point) -> Point, color: [u8; 3]) {
    let curves: Vec<OutlineCurve> = curves
        .iter()
        .map(|c| match *c {
            OutlineCurve::Line(a, b) => OutlineCurve::Line(tf(a), tf(b)),
            OutlineCurve::Quad(a, b, c) => OutlineCurve::Quad(tf(a), tf(b), tf(c)),
            OutlineCurve::Cubic(a, b, c, d) => OutlineCurve::Cubic(tf(a), tf(b), tf(c), tf(d)),
        })
        .collect();
    let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut grow = |p: &Point| {
        minx = minx.min(p.x);
        miny = miny.min(p.y);
        maxx = maxx.max(p.x);
        maxy = maxy.max(p.y);
    };
    for c in &curves {
        match c {
            OutlineCurve::Line(a, b) => [a, b].into_iter().for_each(&mut grow),
            OutlineCurve::Quad(a, b, c) => [a, b, c].into_iter().for_each(&mut grow),
            OutlineCurve::Cubic(a, b, c, d) => [a, b, c, d].into_iter().for_each(&mut grow),
        }
    }
    if curves.is_empty() || !minx.is_finite() {
        return;
    }
    let (x0, y0) = (minx.floor() as i32 - 1, miny.floor() as i32 - 1);
    let (w, h) = ((maxx.ceil() as i32 - x0 + 2) as usize, (maxy.ceil() as i32 - y0 + 2) as usize);
    if w > 16_000 || h > 16_000 {
        return;
    }
    let off = |p: Point| point(p.x - x0 as f32, p.y - y0 as f32);
    let mut r = Rasterizer::new(w, h);
    for c in &curves {
        match *c {
            OutlineCurve::Line(a, b) => r.draw_line(off(a), off(b)),
            OutlineCurve::Quad(a, b, c) => r.draw_quad(off(a), off(b), off(c)),
            OutlineCurve::Cubic(a, b, c, d) => r.draw_cubic(off(a), off(b), off(c), off(d)),
        }
    }
    let (cw, ch) = canvas.dimensions();
    r.for_each_pixel_2d(|x, y, a| {
        let (px, py) = (x0 + x as i32, y0 + y as i32);
        let a = a.clamp(0.0, 1.0);
        if a <= 0.0 || px < 0 || py < 0 || px as u32 >= cw || py as u32 >= ch {
            return;
        }
        let p = canvas.get_pixel_mut(px as u32, py as u32);
        for k in 0..3 {
            p[k] = (p[k] as f32 * (1.0 - a) + color[k] as f32 * a).round() as u8;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_ink_when_a_font_exists() {
        let mut fonts = Fonts::default();
        let Some(font) = fonts.get(FontFamily::Sans, true) else {
            eprintln!("no system font found; skipping");
            return;
        };
        let mut img = RgbImage::from_pixel(400, 400, image::Rgb([255, 255, 255]));
        draw_text(&mut img, &font, "HELLO", 40.0, [0, 0, 0], TextPath::ArcTop { cx: 200.0, cy: 200.0, r: 150.0 });
        let dark_top = img.enumerate_pixels().filter(|(_, y, p)| *y < 120 && p[0] < 128).count();
        let dark_bottom = img.enumerate_pixels().filter(|(_, y, p)| *y > 280 && p[0] < 128).count();
        assert!(dark_top > 200, "arc-top text lands at the top ({dark_top})");
        assert_eq!(dark_bottom, 0);
    }
}
