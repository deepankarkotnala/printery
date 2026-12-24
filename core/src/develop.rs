//! The photo editor's engine. It works on light itself, in ProPhoto RGB with 32-bit floating
//! point numbers, and goes from the stored photo to the finished colour in one step, so no
//! amount of editing costs precision.
//!
//! Everything is relative to the photo, never to pixels: the preview and the print look alike.

use crate::color::{self, by_rows, from_oklab, inverse, keep_hue, light, luminance, mul, oklab, rounded, store, times, Light, Matrix, Rgb16, Table, WORKING_TO_XYZ};
use crate::imaging::{resize_region, SourceImage};
use crate::model::{Adjust, Grading, Mix, Tone};
use std::sync::OnceLock;

/// Brightness is mostly handled in stops below white. This much light is as good as black.
const FLOOR: f32 = 0.001;

fn stops(light: f32) -> f32 {
    (light.max(0.0) + FLOOR).log2()
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A smooth curve through points that never overshoots them (monotone cubic). Level outside.
pub struct Spline {
    points: Vec<[f32; 2]>,
    slopes: Vec<f32>,
}

impl Spline {
    pub fn new(points: &[[f32; 2]]) -> Self {
        let mut points = points.to_vec();
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        points.dedup_by(|b, a| b[0] - a[0] < 1e-5);
        let steep: Vec<f32> = points.windows(2).map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0])).collect();
        let n = points.len();
        let slopes = (0..n)
            .map(|i| match (i.checked_sub(1).map(|k| steep[k]), steep.get(i).copied()) {
                (Some(a), Some(b)) if a * b > 0.0 => {
                    let (before, after) = (points[i][0] - points[i - 1][0], points[i + 1][0] - points[i][0]);
                    let (p, q) = (2.0 * after + before, after + 2.0 * before);
                    (p + q) / (p / a + q / b)
                }
                (Some(_), Some(_)) => 0.0,
                (a, b) => a.or(b).unwrap_or(0.0),
            })
            .collect();
        Spline { points, slopes }
    }

    pub fn at(&self, x: f32) -> f32 {
        let p = &self.points;
        let (Some(first), Some(last)) = (p.first(), p.last()) else { return x };
        if x <= first[0] {
            return first[1];
        }
        if x >= last[0] {
            return last[1];
        }
        let i = p.partition_point(|q| q[0] <= x) - 1;
        let h = p[i + 1][0] - p[i][0];
        let t = (x - p[i][0]) / h;
        let (t2, t3) = (t * t, t * t * t);
        p[i][1] * (2.0 * t3 - 3.0 * t2 + 1.0) + self.slopes[i] * h * (t3 - 2.0 * t2 + t) + p[i + 1][1] * (3.0 * t2 - 2.0 * t3) + self.slopes[i + 1] * h * (t3 - t2)
    }
}

/// What a photo's edits come down to, ready to be applied to millions of pixels.
pub struct Recipe {
    /// White balance and exposure, and the latter in stops.
    balance: Matrix,
    exposure: f32,
    /// Highlights and shadows: stops to add, by how bright the surroundings are.
    relight: Option<Vec<f32>>,
    clarity: f32,
    texture: f32,
    dehaze: f32,
    tone: Option<Table>,
    channels: Option<[Table; 3]>,
    colour: Option<Colour>,
    vignette: f32,
    grain: f32,
}

/// Brightness range the `relight` list covers, in stops, and its entries per stop.
const RELIGHT: (f32, f32, f32) = (-11.0, 5.0, 16.0);

impl Recipe {
    /// None if the photo keeps its colours.
    pub fn new(a: &Adjust) -> Option<Self> {
        let part = |v: f32| v.clamp(-100.0, 100.0) / 100.0;
        let exposure = a.exposure.clamp(-5.0, 5.0);
        let warm = white_balance(part(a.temperature), part(a.tint));
        let recipe = Recipe {
            balance: warm.map(|row| row.map(|v| v * exposure.exp2())),
            exposure,
            relight: relight(part(a.highlights), part(a.shadows)),
            clarity: part(a.clarity),
            texture: part(a.texture),
            dehaze: part(a.dehaze),
            tone: tone_table(a, exposure),
            channels: channel_tables(a),
            colour: Colour::new(a),
            vignette: part(a.vignette),
            grain: part(a.grain).max(0.0),
        };
        let idle = recipe.balance == color::IDENTITY
            && recipe.relight.is_none()
            && recipe.tone.is_none()
            && recipe.channels.is_none()
            && recipe.colour.is_none()
            && [recipe.clarity, recipe.texture, recipe.dehaze, recipe.vignette, recipe.grain] == [0.0; 5];
        (!idle).then_some(recipe)
    }

    /// One pixel. `at` is its position in the photo, `frame` in the print, both from 0 to 1.
    #[inline]
    fn apply(&self, px: Light, at: (f32, f32), frame: (f32, f32), maps: Option<&Maps>, grain: f32) -> Light {
        let mut c = px;
        if let Some(maps) = maps {
            let own = stops(luminance(c));
            if self.dehaze != 0.0 {
                c = self.clear(c, maps.haze.at(at, own).clamp(0.0, 1.0), maps.air);
            }
            let change = self.by_surroundings(at, own, maps).exp2();
            c = c.map(|v| v * change);
        }
        c = mul(&self.balance, c);

        if let Some(table) = &self.tone {
            c = keep_hue(c, table);
        }
        if let Some([r, g, b]) = &self.channels {
            c = [r.at(c[0]), g.at(c[1]), b.at(c[2])];
        }
        if let Some(colour) = &self.colour {
            c = colour.apply(c);
        }

        if self.vignette != 0.0 {
            let (x, y) = (frame.0 * 2.0 - 1.0, frame.1 * 2.0 - 1.0);
            let far = smooth(0.35, 1.4, x.hypot(y));
            c = if self.vignette < 0.0 {
                c.map(|v| v * (self.vignette * 2.6 * far).exp2())
            } else {
                c.map(|v| v + (1.0 - v) * self.vignette * 0.95 * far)
            };
        }
        if grain != 0.0 {
            let l = luminance(c).clamp(0.0, 1.0).cbrt();
            c = c.map(|v| v * (grain * 1.2 * (l * (1.0 - l)).sqrt()).exp2());
        }
        c
    }

    /// Stops to add to a pixel of brightness `own` because of what's around it.
    fn by_surroundings(&self, at: (f32, f32), own: f32, maps: &Maps) -> f32 {
        let mut change = 0.0;
        if self.relight.is_some() || self.clarity != 0.0 {
            let around = maps.tone.at(at, own) + self.exposure;
            if let Some(list) = &self.relight {
                let x = (around.clamp(RELIGHT.0, RELIGHT.1 - 0.1) - RELIGHT.0) * RELIGHT.2;
                let i = x as usize;
                change += list[i] + (list[i + 1] - list[i]) * (x - i as f32);
            }
            if self.clarity != 0.0 {
                let detail = own - maps.areas.at(at, own);
                // Mostly in the midtones: black and white have no contrast to give.
                change += self.clarity * 0.6 * detail / (1.0 + 0.4 * detail.abs()) * (-((around + 2.5) / 3.2).powi(2)).exp();
            }
        }
        if let Some(fine) = maps.fine.get().filter(|_| self.texture != 0.0) {
            let detail = own - fine.at(at, own);
            change += self.texture * 0.9 * detail / (1.0 + detail.abs());
        }
        change
    }

    /// What this recipe needs to know about the photo as a whole.
    pub fn maps<'a>(&self, photo: &'a SourceImage) -> Option<&'a Maps> {
        if self.relight.is_none() && [self.clarity, self.texture, self.dehaze] == [0.0; 3] {
            return None;
        }
        let maps = photo.maps();
        if self.texture != 0.0 {
            maps.fine.get_or_init(|| Maps::fine(&photo.img));
        }
        Some(maps)
    }

    /// Takes away the veil between the camera and the scene, or adds one.
    fn clear(&self, c: Light, haze: f32, air: Light) -> Light {
        if self.dehaze > 0.0 {
            let through = (1.0 - 0.85 * self.dehaze * haze).max(0.12);
            std::array::from_fn(|k| ((c[k] - air[k]) / through + air[k]).max(0.0))
        } else {
            let veil = -self.dehaze * 0.6 * (0.35 + 0.65 * haze);
            std::array::from_fn(|k| c[k] * (1.0 - veil) + air[k] * veil)
        }
    }

    /// Edits part of a photo in place. `place` says which part.
    pub fn develop(&self, pixels: &mut Rgb16, maps: Option<&Maps>, place: &Place) {
        let w = pixels.width() as usize;
        self.develop_lines(pixels, w, maps, place);
    }

    /// The same for some lines of `w` pixels each.
    pub fn develop_lines(&self, lines: &mut [u16], w: usize, maps: Option<&Maps>, place: &Place) {
        for (y, row) in lines.chunks_mut(w * 3).enumerate() {
            for (x, p) in row.chunks_mut(3).enumerate() {
                let (at, frame) = place.at(x as f32 + 0.5, y as f32 + 0.5);
                let grain = if self.grain > 0.0 { self.grain * place.grain(at) } else { 0.0 };
                p.copy_from_slice(&store(self.apply(light(p), at, frame, maps, grain)));
            }
        }
    }
}

/// Where the pixels of a piece belong.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// Position in the upright photo: of the piece's corner, per pixel to the right, per pixel down.
    pub photo: [(f32, f32); 3],
    /// Position in the print: of the corner, and per pixel in both directions.
    pub frame: [(f32, f32); 2],
    /// Width / height of the upright photo.
    pub aspect: f32,
}

impl Place {
    fn at(&self, x: f32, y: f32) -> ((f32, f32), (f32, f32)) {
        let [o, r, d] = self.photo;
        let [f, s] = self.frame;
        ((o.0 + r.0 * x + d.0 * y, o.1 + r.1 * x + d.1 * y), (f.0 + s.0 * x, f.1 + s.1 * y))
    }

    /// Film grain, -1 to 1, about 1100 grains along the photo's longer side. Pixels larger than
    /// a grain see several, which mostly cancel out.
    fn grain(&self, (u, v): (f32, f32)) -> f32 {
        const GRAINS: f32 = 1100.0;
        let (u, v) = if self.aspect >= 1.0 { (u, v / self.aspect) } else { (u * self.aspect, v) };
        let step = self.photo[1].0.abs() * self.aspect.min(1.0) + self.photo[1].1.abs() / self.aspect.max(1.0);
        let seen = |per_side: f32| (1.0 / (step * per_side * 1.5)).min(1.0);
        noise(u * GRAINS, v * GRAINS) * 0.65 * seen(GRAINS) + noise(u * GRAINS * 2.0 + 17.3, v * GRAINS * 2.0 + 5.1) * 0.35 * seen(GRAINS * 2.0)
    }
}

/// Smooth random bumps, one per unit, always the same ones.
fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let bump = |dx: i32, dy: i32| {
        let mut h = (ix as i32 + dx).wrapping_mul(0x1b87_3593) ^ (iy as i32 + dy).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ (h >> 15)).wrapping_mul(0x297a_2d39);
        h = (h ^ (h >> 13)).wrapping_mul(0x1656_67b1);
        ((h ^ (h >> 16)) & 0xffff) as f32 / 32767.5 - 1.0
    };
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (ease(x - ix), ease(y - iy));
    let top = bump(0, 0) + (bump(1, 0) - bump(0, 0)) * tx;
    let bottom = bump(0, 1) + (bump(1, 1) - bump(0, 1)) * tx;
    // Averaging four bumps makes them smaller.
    (top + (bottom - top) * ty) * 1.6
}

// ------------------------------------------------------------- white balance

/// The change of light that turns neutral into a warmer or cooler, greener or pinker white.
/// Both from -1 to 1. Brightness stays.
fn white_balance(warmer: f32, pinker: f32) -> Matrix {
    if warmer == 0.0 && pinker == 0.0 {
        return color::IDENTITY;
    }
    rounded(&{
        let (warmer, pinker) = (warmer as f64, pinker as f64);
        // Colour of a glowing body, in the diagram where equal steps look about equal (CIE 1960).
        let glow = |kelvin: f64| {
            let t = kelvin;
            (
                (0.860_117_757 + 1.541_182_54e-4 * t + 1.286_412_12e-7 * t * t) / (1.0 + 8.424_202_35e-4 * t + 7.081_451_63e-7 * t * t),
                (0.317_398_726 + 4.228_062_45e-5 * t + 4.204_816_91e-8 * t * t) / (1.0 - 2.897_418_16e-5 * t + 1.614_560_53e-7 * t * t),
            )
        };
        const NEUTRAL: f64 = 5003.0;
        // Equal steps of 1 / temperature look equal.
        let t = 1e6 / (1e6 / NEUTRAL + warmer * 90.0);
        let (from, to, next) = (glow(NEUTRAL), glow(t), glow(t * 1.01));
        // Green lies on one side of the line from warm to cool, magenta on the other.
        let (dx, dy) = (next.0 - to.0, next.1 - to.1);
        let len = dx.hypot(dy);
        let (u, v) = (to.0 - from.0 - dy / len * pinker * 0.03, to.1 - from.1 + dx / len * pinker * 0.03);
        let white = [0.964_2, 1.0, 0.824_9];
        let sum = white[0] + 15.0 * white[1] + 3.0 * white[2];
        let (u, v) = (4.0 * white[0] / sum + u, 6.0 * white[1] / sum + v);
        let target = [1.5 * u / v, 1.0, (4.0 - u - 10.0 * v) / (2.0 * v)];

        // Adapt the way the eye does, cone by cone (Bradford).
        const CONES: [[f64; 3]; 3] = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
        let see = |w: [f64; 3]| CONES.map(|row| (0..3).map(|k| row[k] * w[k]).sum::<f64>());
        let (old, new) = (see(white), see(target));
        let scaled: [[f64; 3]; 3] = std::array::from_fn(|r| CONES[r].map(|v| v * new[r] / old[r]));
        times(&inverse(&WORKING_TO_XYZ), &times(&times(&inverse(&CONES), &scaled), &WORKING_TO_XYZ))
    })
}

/// The `temperature` and `tint` that make a colour neutral, for the white balance dropper.
pub fn neutralise(c: Light) -> (f32, f32) {
    let y = luminance(c).max(1e-4);
    let c = c.map(|v| (v / y).max(1e-3));
    // How far from grey the colour is with a given setting.
    let miss = |t: [f32; 2]| {
        let [_, a, b] = oklab(mul(&white_balance(t[0], t[1]), c));
        [a, b]
    };
    let mut t = [0.0f32; 2];
    for _ in 0..12 {
        let m = miss(t);
        let step = 0.01;
        let (p, q) = (miss([t[0] + step, t[1]]), miss([t[0], t[1] + step]));
        let j = [[(p[0] - m[0]) / step, (q[0] - m[0]) / step], [(p[1] - m[1]) / step, (q[1] - m[1]) / step]];
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if det.abs() < 1e-9 {
            break;
        }
        t[0] = (t[0] - (j[1][1] * m[0] - j[0][1] * m[1]) / det).clamp(-1.0, 1.0);
        t[1] = (t[1] - (j[0][0] * m[1] - j[1][0] * m[0]) / det).clamp(-1.0, 1.0);
    }
    (t[0] * 100.0, t[1] * 100.0)
}

// --------------------------------------------------------------------- tone

/// Stops to add for `highlights` and `shadows` (-1 to 1), from dark to bright surroundings.
fn relight(highlights: f32, shadows: f32) -> Option<Vec<f32>> {
    if highlights == 0.0 && shadows == 0.0 {
        return None;
    }
    // Stops below white, and how much each slider does there. Black and white hold still.
    const EFFECT: [(f32, f32, f32); 11] = [
        (-10.0, 0.20, 0.0),
        (-7.5, 0.75, 0.0),
        (-6.0, 1.0, 0.0),
        (-4.5, 1.0, 0.01),
        (-3.0, 0.55, 0.05),
        (-2.0, 0.20, 0.25),
        (-1.2, 0.05, 0.74),
        (-0.7, 0.0, 1.0),
        (-0.3, 0.0, 0.78),
        (0.0, 0.0, 0.35),
        (1.5, 0.0, 0.30),
    ];
    let by_shadows = shadows * 1.45;
    let by_highlights = highlights * if highlights < 0.0 { 1.0 } else { 0.6 };
    let points: Vec<[f32; 2]> = EFFECT.iter().map(|&(x, s, h)| [x, x + s * by_shadows + h * by_highlights]).collect();
    let curve = Spline::new(&points);
    let n = ((RELIGHT.1 - RELIGHT.0) * RELIGHT.2) as usize;
    Some((0..=n).map(|i| RELIGHT.0 + i as f32 / RELIGHT.2).map(|x| {
        let inside = x.clamp(EFFECT[0].0, EFFECT[10].0);
        curve.at(inside) - inside
    }).collect())
}

/// Light → a scale from 0 to 1 whose steps look even, and back. It's the one curves are drawn on.
pub(crate) fn to_scale(x: f32) -> f32 {
    if x <= 0.003_130_8 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

pub(crate) fn from_scale(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// What more exposure does to light, after it was multiplied: like on film, white stays white and
/// what comes close to it does so gradually.
pub(crate) fn roll_off(x: f32, exposure: f32) -> f32 {
    const KNEE: f32 = 2.2;
    if exposure <= 0.0 {
        return x;
    }
    let gain = exposure.exp2();
    x / (1.0 + (gain.powf(KNEE) - 1.0) * (x / gain).powf(KNEE)).powf(1.0 / KNEE)
}

/// Everything that depends only on how bright a pixel is, as one curve from light to light.
fn tone_table(a: &Adjust, exposure: f32) -> Option<Table> {
    let part = |v: f32| v.clamp(-100.0, 100.0) / 100.0;
    let (contrast, whites, blacks, fade) = (part(a.contrast), part(a.whites), part(a.blacks), part(a.fade).max(0.0));
    let moves_whites = exposure > 0.0 || a.highlights > 0.0;
    if contrast == 0.0 && whites == 0.0 && blacks == 0.0 && fade == 0.0 && !moves_whites && a.curves.rgb.is_empty() {
        return None;
    }
    let curve = Spline::new(&a.curves.rgb);
    Some(Table::new(|x| {
        let mut v = to_scale(roll_off(x as f32, exposure));
        v += 0.14 * whites * ((v - 0.4) / 0.6).clamp(0.0, 1.2).powi(2);
        v += 0.12 * blacks * (1.0 - v).clamp(0.0, 1.0).powi(5);
        v = v.clamp(0.0, 1.0);
        let u = v - 0.5;
        v += 0.85 * contrast * (0.5 * u - 2.0 * u * u * u);
        v = curve.at(v).clamp(0.0, 1.0);
        v = 0.18 * fade + v * (1.0 - 0.23 * fade);
        from_scale(v) as f64
    }))
}

fn channel_tables(a: &Adjust) -> Option<[Table; 3]> {
    let lists = [&a.curves.red, &a.curves.green, &a.curves.blue];
    if lists.iter().all(|l| l.is_empty()) {
        return None;
    }
    Some(lists.map(|points| {
        let curve = Spline::new(points);
        Table::new(|x| from_scale(curve.at(to_scale(x.min(1.0) as f32)).clamp(0.0, 1.0)) as f64)
    }))
}

// ------------------------------------------------------------------- colour

/// The mixer's eight colours, in degrees around the Oklch wheel.
const HUES: [f32; 8] = [25.0, 55.0, 100.0, 142.0, 195.0, 255.0, 300.0, 345.0];

struct Colour {
    saturation: f32,
    vibrance: f32,
    /// For every degree: hue shift, saturation factor, brightness in stops.
    mixer: Option<Vec<[f32; 3]>>,
    grey: bool,
    sepia: bool,
    grading: Option<Grading>,
}

impl Colour {
    fn new(a: &Adjust) -> Option<Self> {
        let part = |v: f32| v.clamp(-100.0, 100.0) / 100.0;
        let mixed = a.mixer.iter().any(|m| *m != Mix::default());
        let tinted = [a.grading.shadows, a.grading.midtones, a.grading.highlights].iter().any(|t| t.saturation != 0.0 || t.luminance != 0.0);
        let c = Colour {
            saturation: part(a.saturation),
            vibrance: part(a.vibrance),
            mixer: mixed.then(|| mixer_by_degree(&a.mixer)),
            grey: a.grayscale || a.sepia,
            sepia: a.sepia,
            grading: tinted.then_some(a.grading),
        };
        (c.saturation != 0.0 || c.vibrance != 0.0 || c.mixer.is_some() || c.grey || c.grading.is_some()).then_some(c)
    }

    fn apply(&self, c: Light) -> Light {
        let [mut l, mut a, mut b] = oklab(c);
        let vivid = a.hypot(b);
        let mut factor = 1.0;
        if self.mixer.is_some() || self.vibrance != 0.0 {
            let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
            if let Some(by_degree) = &self.mixer {
                let i = hue as usize % 360;
                let t = hue.fract();
                let at = |k: usize| by_degree[i][k] + (by_degree[i + 1][k] - by_degree[i][k]) * t;
                // Greys have no hue to go by.
                let much = smooth(0.004, 0.05, vivid);
                let (sin, cos) = (at(0) * much).to_radians().sin_cos();
                (a, b) = (a * cos - b * sin, a * sin + b * cos);
                factor *= 1.0 + (at(1) - 1.0) * much;
                // Brightness changes all three alike in light, so by the cube root here.
                let k = (at(2) * much / 3.0).exp2();
                (l, a, b) = (l * k, a * k, b * k);
            }
            if self.vibrance != 0.0 {
                let muted = 1.0 / (1.0 + (vivid / 0.12).powi(2));
                let skin = 1.0 - 0.4 * smooth(25.0, 45.0, hue) * (1.0 - smooth(70.0, 90.0, hue));
                factor *= 1.0 + if self.vibrance > 0.0 { self.vibrance * 0.9 * muted * skin } else { self.vibrance * (0.35 + 0.45 * muted) };
            }
        }
        factor *= 1.0 + self.saturation;
        if self.grey {
            factor = 0.0;
        }
        (a, b) = (a * factor, b * factor);

        if self.sepia {
            let (sin, cos) = 72f32.to_radians().sin_cos();
            let much = 0.052 * (4.0 * l * (1.0 - l)).max(0.0).sqrt();
            (a, b) = (much * cos, much * sin);
        }
        if let Some(g) = &self.grading {
            let level = l + g.balance.clamp(-100.0, 100.0) / 100.0 * 0.2;
            let dark = 1.0 - smooth(0.15, 0.65, level);
            let bright = smooth(0.55, 0.95, level);
            let mut tint = |t: &Tone, much: f32| {
                let (sin, cos) = t.hue.to_radians().sin_cos();
                let s = t.saturation.clamp(0.0, 100.0) / 100.0 * 0.14 * much;
                a += s * cos;
                b += s * sin;
                l += t.luminance.clamp(-100.0, 100.0) / 100.0 * 0.12 * much;
            };
            tint(&g.shadows, dark);
            tint(&g.highlights, bright);
            tint(&g.midtones, (1.0 - dark - bright).max(0.0));
        }
        from_oklab([l, a, b])
    }
}

fn mixer_by_degree(mixer: &[Mix; 8]) -> Vec<[f32; 3]> {
    let part = |v: f32| v.clamp(-100.0, 100.0) / 100.0;
    let gap = |i: usize| (HUES[(i + 1) % 8] - HUES[i]).rem_euclid(360.0);
    // At full strength a colour nearly becomes its neighbour.
    let each: Vec<[f32; 3]> = mixer
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let (hue, lum) = (part(m.hue), part(m.luminance));
            [hue * 0.9 * if hue > 0.0 { gap(i) } else { gap((i + 7) % 8) }, 1.0 + part(m.saturation), lum * if lum > 0.0 { 1.0 } else { 1.3 }]
        })
        .collect();
    (0..=360)
        .map(|degree| {
            let h = degree as f32 % 360.0;
            let i = (0..8).find(|&i| (h - HUES[i]).rem_euclid(360.0) < gap(i)).unwrap_or(0);
            let t = smooth(0.0, 1.0, (h - HUES[i]).rem_euclid(360.0) / gap(i));
            std::array::from_fn(|k| each[i][k] + (each[(i + 1) % 8][k] - each[i][k]) * t)
        })
        .collect()
}

// -------------------------------------------------------------- surroundings

/// What a photo looks like around each spot. Highlights, shadows, clarity and dehaze need it to
/// treat areas instead of pixels: a dark eyelash in a bright face isn't a shadow.
///
/// Worked out on a small version of the photo and combined with each pixel's own brightness
/// (a guided filter), which keeps sharp edges sharp at any size.
pub struct Maps {
    tone: Grid,
    areas: Grid,
    haze: Grid,
    /// The colour of the haze.
    air: Light,
    /// Only made when something needs it.
    fine: OnceLock<Grid>,
}

/// For every spot, a line that turns a pixel's own brightness into the value for its surroundings.
struct Grid {
    w: usize,
    h: usize,
    lines: Vec<[f32; 2]>,
}

impl Grid {
    #[inline]
    fn at(&self, (u, v): (f32, f32), own: f32) -> f32 {
        let find = |t: f32, n: usize| {
            let t = (t * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = t as usize;
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (find(u, self.w), find(v, self.h));
        let get = |k: usize| {
            let at = |x: usize, y: usize| self.lines[y * self.w + x][k];
            let (top, bottom) = (at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx, at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx);
            top + (bottom - top) * fy
        };
        get(0) * own + get(1)
    }
}

impl Maps {
    pub fn new(img: &Rgb16) -> Self {
        let small = smaller(img, 512);
        let (w, h) = (small.width() as usize, small.height() as usize);
        let px: Vec<Light> = small.as_raw().chunks(3).map(light).collect();
        let own: Vec<f32> = px.iter().map(|c| stops(luminance(*c))).collect();
        let reach = |share: f32| ((w.max(h) as f32 * share).round() as usize).max(1);

        // Haze shows where even the weakest channel is bright, all around.
        let weakest = |scale: Light| -> Vec<f32> {
            let v: Vec<f32> = px.iter().map(|c| (0..3).map(|k| c[k] / scale[k]).fold(f32::MAX, f32::min)).collect();
            lowest_around(&v, w, h, reach(0.007))
        };
        let veil = weakest([1.0; 3]);
        let mut order: Vec<usize> = (0..veil.len()).collect();
        let n = (veil.len() / 500).max(1);
        order.select_nth_unstable_by(n - 1, |a, b| veil[*b].total_cmp(&veil[*a]));
        let air: Light = std::array::from_fn(|k| (order[..n].iter().map(|i| px[*i][k]).sum::<f32>() / n as f32).clamp(0.35, 1.0));

        Maps {
            tone: guided(&own, &own, w, h, reach(0.03), 0.2),
            areas: guided(&own, &own, w, h, reach(0.02), 2.0),
            haze: guided(&own, &weakest(air), w, h, reach(0.025), 0.3),
            air,
            fine: OnceLock::new(),
        }
    }

    fn fine(img: &Rgb16) -> Grid {
        let small = smaller(img, 1536);
        let own: Vec<f32> = small.as_raw().chunks(3).map(|p| stops(luminance(light(p)))).collect();
        guided(&own, &own, small.width() as usize, small.height() as usize, 3, 0.35)
    }
}

fn smaller(img: &Rgb16, longest: u32) -> Rgb16 {
    let (w, h) = img.dimensions();
    let k = longest as f64 / w.max(h) as f64;
    if k >= 1.0 {
        return img.clone();
    }
    let side = |v: u32| ((v as f64 * k).round() as u32).max(1);
    resize_region(img, (0.0, 0.0, w as f64, h as f64), side(w), side(h), true)
}

/// The guided filter (He, Sun and Tang): smooths `value` within `reach`, except where `guide`
/// changes by clearly more than the square root of `flat`.
fn guided(guide: &[f32], value: &[f32], w: usize, h: usize, reach: usize, flat: f32) -> Grid {
    let mean = |v: Vec<f32>| average_around(&v, w, h, reach);
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).collect::<Vec<f32>>();
    let (g, v) = (mean(guide.to_vec()), mean(value.to_vec()));
    let (gg, gv) = (mean(product(guide, guide)), mean(product(guide, value)));
    let slope: Vec<f32> = (0..g.len()).map(|i| (gv[i] - g[i] * v[i]) / ((gg[i] - g[i] * g[i]).max(0.0) + flat)).collect();
    let base: Vec<f32> = (0..g.len()).map(|i| v[i] - slope[i] * g[i]).collect();
    let (slope, base) = (mean(slope), mean(base));
    Grid { w, h, lines: slope.into_iter().zip(base).map(|(a, b)| [a, b]).collect() }
}

/// Mean over a square, cut off at the edges.
fn average_around(v: &[f32], w: usize, h: usize, reach: usize) -> Vec<f32> {
    let pass = |v: &[f32], w: usize, h: usize| {
        // Also swaps rows and columns, so that a second pass does the other direction.
        let mut out = vec![0.0; v.len()];
        for y in 0..h {
            let row = &v[y * w..(y + 1) * w];
            let mut sum: f64 = row[..reach.min(w)].iter().map(|x| *x as f64).sum();
            for x in 0..w {
                if x + reach < w {
                    sum += row[x + reach] as f64;
                }
                if x > reach {
                    sum -= row[x - reach - 1] as f64;
                }
                let n = (x + reach + 1).min(w) - x.saturating_sub(reach);
                out[x * h + y] = (sum / n as f64) as f32;
            }
        }
        out
    };
    pass(&pass(v, w, h), h, w)
}

fn lowest_around(v: &[f32], w: usize, h: usize, reach: usize) -> Vec<f32> {
    let pass = |v: &[f32], w: usize, h: usize| {
        let mut out = vec![0.0; v.len()];
        for y in 0..h {
            let row = &v[y * w..(y + 1) * w];
            for x in 0..w {
                out[x * h + y] = row[x.saturating_sub(reach)..(x + reach + 1).min(w)].iter().copied().fold(f32::MAX, f32::min);
            }
        }
        out
    };
    pass(&pass(v, w, h), h, w)
}

// ------------------------------------------------------------------- detail

/// Radius of the sharpening halo: about what the eye resolves on a print.
const SHARPEN_MM: f32 = 0.12;

fn blur_mm(a: &Adjust) -> f32 {
    a.blur.clamp(0.0, 100.0) / 100.0 * 2.0
}

/// How far around a pixel [`detail`] looks, in mm.
pub fn detail_reach_mm(a: &Adjust) -> f32 {
    3.0 * blur_mm(a) + if a.sharpness > 0.0 { 3.0 * SHARPEN_MM } else { 0.0 }
}

/// Sharpness and blur, in place. They're defined on paper, in millimetres, so the preview and
/// the print look alike whatever their resolution.
pub fn detail(pixels: &mut Rgb16, a: &Adjust, px_per_mm: f32) {
    let (w, h) = (pixels.width() as usize, pixels.height() as usize);
    if a.sharpness > 0.0 {
        // Only the lightness: sharpening colours gives edges a coloured fringe.
        let own: Vec<f32> = pixels.as_raw().chunks(3).map(|p| luminance(light(p)).cbrt()).collect();
        let soft = gauss(own.clone(), w, h, 1, (SHARPEN_MM * px_per_mm).max(0.6));
        let amount = a.sharpness.min(100.0) / 100.0 * 1.6;
        for (p, (l, s)) in pixels.as_mut().chunks_mut(3).zip(own.iter().zip(&soft)) {
            let edge = l - s;
            // Leaves alone what is more likely noise than detail.
            let more = edge * amount * edge.abs() / (edge.abs() + 0.004);
            let k = ((l + more).max(0.0) / l.max(1e-3)).powi(3);
            p.copy_from_slice(&store(light(p).map(|v| v * k)));
        }
    }
    let sigma = blur_mm(a) * px_per_mm;
    if sigma > 0.1 {
        let soft = gauss(pixels.as_raw().chunks(3).flat_map(light).collect(), w, h, 3, sigma);
        for (p, s) in pixels.as_mut().chunks_mut(3).zip(soft.chunks(3)) {
            p.copy_from_slice(&store([s[0], s[1], s[2]]));
        }
    }
}

/// [`detail`] for a whole picture, on all processor cores.
pub fn detail_everywhere(img: Rgb16, a: &Adjust, px_per_mm: f32) -> Rgb16 {
    let reach = (detail_reach_mm(a) * px_per_mm).ceil() as usize;
    if reach == 0 {
        return img;
    }
    let (w, h) = img.dimensions();
    let stride = w as usize * 3;
    let mut out = Rgb16::new(w, h);
    by_rows(&mut out, stride, 64.max(2 * reach), |first, lines| {
        let (top, bottom) = (first.saturating_sub(reach), (first + lines.len() / stride + reach).min(h as usize));
        let part = img.as_raw()[top * stride..bottom * stride].to_vec();
        let mut part = Rgb16::from_raw(w, (bottom - top) as u32, part).expect("whole lines");
        detail(&mut part, a, px_per_mm);
        lines.copy_from_slice(&part.as_raw()[(first - top) * stride..][..lines.len()]);
    });
    out
}

/// Only what differs from its surroundings (`sigma` pixels wide), white on black.
pub fn structure(img: &Rgb16, sigma: f32) -> Rgb16 {
    let (w, h) = img.dimensions();
    let own: Vec<f32> = img.as_raw().chunks(3).map(|p| luminance(light(p)).cbrt()).collect();
    let soft = gauss(own.clone(), w as usize, h as usize, 1, sigma.max(0.8));
    let px = own.iter().zip(&soft).flat_map(|(l, s)| store([smooth(0.008, 0.08, (l - s).abs()); 3])).collect();
    Rgb16::from_raw(w, h, px).expect("same size")
}

/// Gaussian blur of `n` interleaved channels. The edges continue outwards.
fn gauss(v: Vec<f32>, w: usize, h: usize, n: usize, sigma: f32) -> Vec<f32> {
    // Every pass also swaps rows and columns, so that the second one does the other direction.
    let pass = |v: &[f32], w: usize, h: usize| {
        let mut out = vec![0.0; v.len()];
        let (mut line, mut work) = (vec![0.0; w], vec![0.0; w]);
        for y in 0..h {
            for k in 0..n {
                line.iter_mut().zip(v[(y * w * n + k)..].iter().step_by(n)).for_each(|(l, p)| *l = *p);
                blur_line(&mut line, &mut work, sigma);
                line.iter().zip(out[(y * n + k)..].iter_mut().step_by(h * n)).for_each(|(l, o)| *o = *l);
            }
        }
        out
    };
    pass(&pass(&v, w, h), h, w)
}

fn blur_line(line: &mut [f32], work: &mut [f32], sigma: f32) {
    let last = line.len() as i64 - 1;
    let at = |p: &[f32], i: i64| p[i.clamp(0, last) as usize];
    if sigma < 2.5 {
        let reach = (sigma * 3.0).ceil() as i64;
        let weight: Vec<f32> = (0..=reach).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
        let sum = 2.0 * weight.iter().sum::<f32>() - weight[0];
        work.copy_from_slice(line);
        for x in 0..=last {
            let near = work[x as usize] * weight[0];
            let far: f32 = (1..=reach).map(|i| weight[i as usize] * (at(work, x - i) + at(work, x + i))).sum();
            line[x as usize] = (near + far) / sum;
        }
        return;
    }
    // Three running averages come very close, at the same cost for any radius. Their ends count
    // partly, so that the width is exact.
    let spread = sigma * sigma / 3.0;
    let r = ((12.0 * spread + 1.0).sqrt() / 2.0 - 0.5).floor();
    let part = (2.0 * r + 1.0) * (r * (r + 1.0) - 3.0 * spread) / (6.0 * (spread - (r + 1.0) * (r + 1.0)));
    let total = 2.0 * r + 1.0 + 2.0 * part;
    let r = r as i64;
    for _ in 0..3 {
        work.copy_from_slice(line);
        let mut sum: f64 = (-r..=r).map(|i| at(work, i) as f64).sum();
        for x in 0..=last {
            line[x as usize] = (sum as f32 + part * (at(work, x - r - 1) + at(work, x + r + 1))) / total;
            sum += at(work, x + r + 1) as f64 - at(work, x - r) as f64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{from_srgb, Space};
    use crate::model::{Curves, Spot};
    use image::Rgb;

    const HERE: Place = Place { photo: [(0.5, 0.5), (0.0, 0.0), (0.0, 0.0)], frame: [(0.5, 0.5), (0.0, 0.0)], aspect: 1.5 };

    /// What a plain sRGB colour becomes, as sRGB numbers.
    fn edit(c: [u8; 3], a: &Adjust) -> [f32; 3] {
        let mut px = Rgb16::from_pixel(1, 1, Rgb(store(from_srgb(c))));
        if let Some(r) = Recipe::new(a) {
            let photo = SourceImage::new(Rgb16::from_pixel(64, 48, *px.get_pixel(0, 0)), 64, 48);
            r.develop(&mut px, r.maps(&photo), &HERE);
        }
        Space::Srgb.numbers(light(&px.get_pixel(0, 0).0))
    }

    fn hue(c: [f32; 3]) -> f32 {
        let [_, a, b] = oklab(from_srgb(c.map(|v| v.round() as u8)));
        b.atan2(a).to_degrees().rem_euclid(360.0)
    }

    fn near(a: [f32; 3], b: [f32; 3], by: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= by)
    }

    #[test]
    fn nothing_set_changes_nothing() {
        assert!(Recipe::new(&Adjust::default()).is_none());
        // Neither do things that don't concern colours.
        let other = Adjust { sharpness: 50.0, blur: 10.0, transparency: 30.0, spots: vec![Spot::default()], ..Default::default() };
        assert!(Recipe::new(&other).is_none());
        // A curve that is drawn but straight, on every kind of colour.
        let straight = Adjust { curves: Curves { rgb: vec![[0.0, 0.0], [0.4, 0.4], [1.0, 1.0]], ..Default::default() }, ..Default::default() };
        for c in [[0, 0, 0], [255, 255, 255], [90, 90, 90], [230, 40, 60], [10, 90, 200], [250, 220, 180]] {
            assert!(near(edit(c, &straight), c.map(|v| v as f32), 0.35), "{c:?} became {:?}", edit(c, &straight));
        }
    }

    #[test]
    fn exposure_is_in_stops() {
        let light_of = |c: [f32; 3]| from_scale(c[1] / 255.0);
        // Half the light, exactly. More light is exact in the shadows and gentle near white.
        let less = edit([118; 3], &Adjust { exposure: -1.0, ..Default::default() });
        assert!((light_of(less) / light_of([118.0; 3]) - 0.5).abs() < 0.005, "{less:?}");
        let more = edit([50; 3], &Adjust { exposure: 1.0, ..Default::default() });
        assert!((light_of(more) / light_of([50.0; 3]) - 2.0).abs() < 0.03, "{more:?}");
        let white = |e| edit([255; 3], &Adjust { exposure: e, ..Default::default() });
        assert!(near(white(2.0), [255.0; 3], 0.6));
        let steps: Vec<f32> = (0..=255).step_by(5).map(|v| edit([v as u8; 3], &Adjust { exposure: 2.0, ..Default::default() })[0]).collect();
        assert!(steps.windows(2).all(|w| w[1] > w[0]), "nothing clips: {steps:?}");
    }

    #[test]
    fn tone_controls_do_what_they_say_and_never_reverse() {
        let run = |a: Adjust| (0..=255).step_by(3).map(|v| edit([v as u8; 3], &a)[0]).collect::<Vec<f32>>();
        let rising = |v: &[f32]| v.windows(2).all(|w| w[1] >= w[0] - 0.02);
        let base = run(Adjust::default());
        let at = |v: &[f32], x: usize| v[x / 3];
        for (name, a, dark, middle, bright) in [
            ("contrast", Adjust { contrast: 60.0, ..Default::default() }, -1, 0, 1),
            ("less contrast", Adjust { contrast: -60.0, ..Default::default() }, 1, 0, -1),
            ("shadows", Adjust { shadows: 80.0, ..Default::default() }, 1, 1, 0),
            ("highlights", Adjust { highlights: -80.0, ..Default::default() }, 0, 0, -1),
            ("whites", Adjust { whites: 60.0, ..Default::default() }, 0, 0, 1),
            ("blacks", Adjust { blacks: -60.0, ..Default::default() }, -1, 0, 0),
        ] {
            let v = run(a);
            assert!(rising(&v), "{name}: {v:?}");
            for (x, way) in [(45, dark), (126, middle), (210, bright)] {
                let d = at(&v, x) - at(&base, x);
                assert!(if way == 0 { d.abs() < 7.0 } else { d * way as f32 > 4.0 }, "{name} at {x}: {d}");
            }
        }
        let all = Adjust { exposure: 1.5, contrast: 100.0, highlights: -100.0, shadows: 100.0, whites: 50.0, blacks: -50.0, ..Default::default() };
        assert!(rising(&run(all)));
        // Black and white hold still while highlights and shadows are at work.
        let flat = run(Adjust { highlights: -100.0, shadows: 100.0, ..Default::default() });
        assert!(flat[0] < 1.0 && flat[85] > 215.0, "{} {}", flat[0], flat[85]);
    }

    #[test]
    fn curves_go_through_their_points() {
        let a = Adjust { curves: Curves { rgb: vec![[0.0, 0.1], [0.25, 0.2], [0.75, 0.85], [1.0, 0.95]], ..Default::default() }, ..Default::default() };
        for (x, y) in [(0.0, 0.1), (0.25, 0.2), (0.75, 0.85), (1.0, 0.95)] {
            let v = (x * 255.0f32).round();
            let (got, exact) = (edit([v as u8; 3], &a)[0], y * 255.0 + (v / 255.0 - x) * 255.0);
            assert!((got - exact).abs() < 1.0, "{x}: {got} instead of {exact}");
        }
        // A curve for one channel leaves the others alone (in the working space, so not to the digit here).
        let red = Adjust { curves: Curves { red: vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]], ..Default::default() }, ..Default::default() };
        let c = edit([128; 3], &red);
        assert!(c[0] > 160.0 && c[2] < 140.0, "{c:?}");
        // No overshoot between points far apart in height.
        let s = Spline::new(&[[0.0, 0.0], [0.5, 0.0], [0.52, 1.0], [1.0, 1.0]]);
        assert!((0..=200).map(|i| s.at(i as f32 / 200.0)).all(|y| (0.0..=1.0).contains(&y)));
        assert_eq!((Spline::new(&[]).at(0.3), Spline::new(&[[0.5, 0.6]]).at(0.1)), (0.3, 0.6));
    }

    #[test]
    fn hues_survive_light_and_contrast() {
        for c in [[200, 90, 60], [70, 120, 190], [90, 150, 70], [225, 180, 150]] {
            let before = hue(c.map(|v| v as f32));
            for a in [Adjust { exposure: 0.8, ..Default::default() }, Adjust { exposure: -1.0, ..Default::default() }, Adjust { contrast: 50.0, ..Default::default() }, Adjust { saturation: 40.0, ..Default::default() }, Adjust { vibrance: 60.0, ..Default::default() }] {
                let after = hue(edit(c, &a));
                let off = (after - before + 180.0).rem_euclid(360.0) - 180.0;
                assert!(off.abs() < 6.0, "{c:?}: {before} became {after}");
            }
        }
    }

    #[test]
    fn colour_controls() {
        let vivid = |c: [f32; 3]| { let [_, a, b] = oklab(from_srgb(c.map(|v| v.round() as u8))); a.hypot(b) };
        let set = |f: fn(&mut Adjust)| { let mut a = Adjust::default(); f(&mut a); a };
        // Without saturation it's the same as black and white: truly grey.
        for a in [set(|a| a.saturation = -100.0), set(|a| a.grayscale = true)] {
            let c = edit([200, 90, 60], &a);
            assert!((c[0] - c[1]).abs() < 0.2 && (c[1] - c[2]).abs() < 0.2, "{c:?}");
        }
        let brown = edit([128; 3], &set(|a| a.sepia = true));
        assert!(brown[0] > brown[1] + 8.0 && brown[1] > brown[2] + 8.0, "{brown:?}");
        // Vibrance helps muted colours more than vivid ones; greys stay grey.
        let gain = |c: [u8; 3]| vivid(edit(c, &set(|a| a.vibrance = 60.0))) / vivid(c.map(|v| v as f32));
        assert!(gain([100, 120, 140]) > 1.35 && gain([20, 90, 230]) < 1.2, "{} {}", gain([100, 120, 140]), gain([20, 90, 230]));
        assert!(near(edit([128; 3], &set(|a| { a.vibrance = 100.0; a.saturation = 100.0; })), [128.0; 3], 0.5));
        // Warmer is yellower, cooler bluer, and the brightness of grey stays.
        let (warm, cool) = (edit([128; 3], &set(|a| a.temperature = 40.0)), edit([128; 3], &set(|a| a.temperature = -40.0)));
        assert!(warm[0] > 135.0 && warm[2] < 115.0 && cool[0] < 121.0 && cool[2] > 136.0, "{warm:?} {cool:?}");
        let pink = edit([128; 3], &set(|a| a.tint = 50.0));
        assert!(pink[1] < 126.0 && pink[0] > 128.0 && pink[2] > 128.0, "{pink:?}");
    }

    #[test]
    fn the_mixer_only_touches_its_colour() {
        let mut a = Adjust::default();
        a.mixer[5] = Mix { luminance: -80.0, saturation: 40.0, hue: 0.0 }; // blue
        let (sky, skin, leaf) = ([90, 140, 220], [225, 180, 150], [90, 140, 60]);
        assert!(edit(sky, &a)[1] < 120.0, "{:?}", edit(sky, &a));
        for c in [skin, leaf, [128; 3]] {
            assert!(near(edit(c, &a), c.map(|v| v as f32), 1.0), "{c:?} became {:?}", edit(c, &a));
        }
        let mut a = Adjust::default();
        a.mixer[3].hue = 100.0; // green towards aqua
        let h = hue(edit([60, 170, 70], &a));
        assert!((175.0..205.0).contains(&h), "{h}");
    }

    #[test]
    fn fade_and_grading_tint_the_right_areas() {
        let faded = Adjust { fade: 100.0, ..Default::default() };
        let (black, white) = (edit([0; 3], &faded)[0], edit([255; 3], &faded)[0]);
        assert!((40.0..52.0).contains(&black) && (236.0..248.0).contains(&white), "{black} {white}");
        let mut teal = Adjust::default();
        teal.grading.shadows = Tone { hue: 200.0, saturation: 60.0, luminance: 0.0 };
        let (dark, bright) = (edit([50; 3], &teal), edit([235; 3], &teal));
        assert!(dark[2] > dark[0] + 12.0 && near(bright, [235.0; 3], 1.0), "{dark:?} {bright:?}");
    }

    #[test]
    fn the_dropper_finds_the_setting_that_makes_a_colour_grey() {
        for c in [[200, 180, 150], [120, 130, 150], [180, 190, 170]] {
            let (temperature, tint) = neutralise(from_srgb(c));
            let out = edit(c, &Adjust { temperature, tint, ..Default::default() });
            assert!((out[0] - out[2]).abs() < 1.0 && (out[0] - out[1]).abs() < 1.0, "{c:?} with {temperature} {tint}: {out:?}");
        }
    }

    /// A photo with a dark left and a bright right half, each with a fine pattern.
    fn halves() -> Rgb16 {
        Rgb16::from_fn(300, 200, |x, _| {
            let base = if x < 150 { 45.0 } else { 200.0 };
            Rgb(store(from_srgb([(base + if x / 2 % 2 == 0 { 6.0 } else { -6.0 }) as u8; 3])))
        })
    }

    fn whole(img: &Rgb16, a: &Adjust) -> Vec<f32> {
        let photo = SourceImage::new(img.clone(), img.width(), img.height());
        let mut px = img.clone();
        let (w, h) = (img.width() as f32, img.height() as f32);
        let place = Place { photo: [(0.0, 0.0), (1.0 / w, 0.0), (0.0, 1.0 / h)], frame: [(0.0, 0.0), (1.0 / w, 1.0 / h)], aspect: w / h };
        if let Some(r) = Recipe::new(a) {
            r.develop(&mut px, r.maps(&photo), &place);
        }
        let y = img.height() / 2;
        (0..img.width()).map(|x| Space::Srgb.numbers(light(&px.get_pixel(x, y).0))[1]).collect()
    }

    #[test]
    fn shadows_brighten_areas_but_keep_their_structure() {
        let (before, after) = (whole(&halves(), &Adjust::default()), whole(&halves(), &Adjust { shadows: 100.0, ..Default::default() }));
        let mean = |v: &[f32], r: std::ops::Range<usize>| v[r.clone()].iter().sum::<f32>() / r.len() as f32;
        let swing = |v: &[f32]| v[60..100].iter().fold(0.0f32, |m, x| m.max(*x)) - v[60..100].iter().fold(255.0f32, |m, x| m.min(*x));
        assert!(mean(&after, 40..120) > mean(&before, 40..120) + 22.0);
        assert!((mean(&after, 200..280) - mean(&before, 200..280)).abs() < 2.0, "the bright half stays");
        assert!(swing(&after) > swing(&before) * 1.15, "{} {}", swing(&before), swing(&after));
    }

    #[test]
    fn clarity_texture_and_dehaze_add_contrast() {
        let swing = |v: &[f32], r: std::ops::Range<usize>| v[r.clone()].iter().fold(0.0f32, |m, x| m.max(*x)) - v[r].iter().fold(255.0f32, |m, x| m.min(*x));
        let plain = whole(&halves(), &Adjust::default());
        let texture = whole(&halves(), &Adjust { texture: 100.0, ..Default::default() });
        assert!(swing(&texture, 60..100) > swing(&plain, 60..100) * 1.3);
        let clarity = whole(&halves(), &Adjust { clarity: 100.0, ..Default::default() });
        assert!(swing(&clarity, 60..100) > swing(&plain, 60..100) * 1.2);
        // A veil over everything: dehaze brings the darkest parts back down.
        let hazy = Rgb16::from_fn(300, 200, |x, y| Rgb(store([0.45 + 0.25 * ((x / 30 + y / 30) % 2) as f32; 3])));
        let (before, after) = (whole(&hazy, &Adjust::default()), whole(&hazy, &Adjust { dehaze: 80.0, ..Default::default() }));
        assert!(swing(&after, 40..260) > swing(&before, 40..260) * 1.5, "{} {}", swing(&before, 40..260), swing(&after, 40..260));
    }

    #[test]
    fn vignette_and_grain() {
        let grey = Rgb16::from_pixel(300, 200, Rgb(store([0.2; 3])));
        let v = whole(&grey, &Adjust { vignette: -80.0, ..Default::default() });
        assert!(v[0] < v[150] - 12.0 && (v[150] - v[149]).abs() < 0.5 && (v[150] - 124.0).abs() < 2.0, "{} {}", v[0], v[150]);
        let g = whole(&grey, &Adjust { grain: 60.0, ..Default::default() });
        let mean = g.iter().sum::<f32>() / g.len() as f32;
        let spread = (g.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / g.len() as f32).sqrt();
        assert!((mean - 124.0).abs() < 4.0 && spread > 1.0 && spread < 12.0, "{mean} {spread}");
    }

    #[test]
    fn detail_changes_edges_and_leaves_flat_areas_alone() {
        let edge = Rgb16::from_fn(80, 20, |x, _| Rgb(store(from_srgb(if x < 40 { [80; 3] } else { [180; 3] }))));
        let run = |a: Adjust, px_per_mm: f32| {
            let mut img = edge.clone();
            detail(&mut img, &a, px_per_mm);
            move |x: u32| Space::Srgb.numbers(light(&img.get_pixel(x, 10).0))[0]
        };
        let sharp = run(Adjust { sharpness: 80.0, ..Default::default() }, 28.0);
        assert!(sharp(39) < 72.0 && sharp(40) > 190.0, "steeper edge: {} {}", sharp(39), sharp(40));
        assert!((sharp(5) - 80.0).abs() < 0.2 && (sharp(75) - 180.0).abs() < 0.2);
        // 100 % is a 2 mm radius on paper: at 3 px/mm that reaches about 6 px to each side.
        let soft = run(Adjust { blur: 100.0, ..Default::default() }, 3.0);
        assert!((90.0..130.0).contains(&soft(35)) && (140.0..176.0).contains(&soft(44)), "{} {}", soft(35), soft(44));
        assert!((soft(5) - 80.0).abs() < 0.5 && (soft(75) - 180.0).abs() < 0.5);
        assert!((run(Adjust::default(), 28.0)(39) - 80.0).abs() < 0.1);
    }

    #[test]
    fn both_ways_of_blurring_agree() {
        // A single bright line: its spread must be the one asked for.
        for sigma in [0.8f32, 2.4, 2.6, 7.3, 21.0] {
            let mut v = vec![0.0; 301];
            v[150] = 1.0;
            blur_line(&mut v, &mut vec![0.0; 301], sigma);
            let sum: f32 = v.iter().sum();
            let spread = v.iter().enumerate().map(|(i, x)| x * (i as f32 - 150.0).powi(2)).sum::<f32>().sqrt();
            assert!((sum - 1.0).abs() < 1e-3 && (spread / sigma - 1.0).abs() < 0.02, "{sigma}: {sum} {spread}");
        }
    }
}
