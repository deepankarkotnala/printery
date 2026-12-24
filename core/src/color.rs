//! Colour. Photos are kept and edited in ProPhoto RGB, the space Lightroom works in. It holds
//! every colour a camera file can contain, so nothing is lost before the very last step, which
//! turns the finished page into what it's for: the screen, the printer, or ink on a given paper.

use crate::paper_profile::PaperProfile;
use image::{DynamicImage, ImageBuffer, Rgb, RgbImage};
use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
use std::sync::{Arc, LazyLock, Mutex};

/// ProPhoto RGB with 16 bits per channel: 256 times finer than a JPEG.
pub type Rgb16 = ImageBuffer<Rgb<u16>, Vec<u16>>;
/// ProPhoto RGB in proportion to light, 1 = white paper. May be out of range in between steps.
pub type Light = [f32; 3];
pub type Matrix = [[f32; 3]; 3];

/// The curve ProPhoto RGB numbers are stored with, as rounded in ICC profiles.
const GAMMA: f64 = 461.0 / 256.0;
/// How much each channel adds to the brightness.
const LUMINANCE: [f32; 3] = [0.288_040_2, 0.711_874_1, 0.000_085_7];

static DECODED: LazyLock<Vec<f32>> = LazyLock::new(|| (0..=u16::MAX).map(|v| (v as f64 / 65535.0).powf(GAMMA) as f32).collect());
static ENCODED: LazyLock<Table> = LazyLock::new(|| Table::new(|x| x.powf(1.0 / GAMMA)));

pub fn light(p: &[u16]) -> Light {
    [DECODED[p[0] as usize], DECODED[p[1] as usize], DECODED[p[2] as usize]]
}

pub fn store(c: Light) -> [u16; 3] {
    fit(c, &IDENTITY).map(|v| (ENCODED.at(v) * 65535.0 + 0.5) as u16)
}

pub fn luminance(c: Light) -> f32 {
    c[0] * LUMINANCE[0] + c[1] * LUMINANCE[1] + c[2] * LUMINANCE[2]
}

/// A curve as a table for fast lookup, with the same relative precision in the shadows as in
/// the highlights. Covers 0 to 32, with straight lines in between.
pub struct Table {
    zero: f32,
    values: Vec<f32>,
}

impl Table {
    /// 128 entries every time the light doubles.
    const SHIFT: u32 = 23 - 7;
    const LOW: f32 = 1.0 / 65536.0;
    const HIGH: f32 = 32.0;

    pub fn new(f: impl Fn(f64) -> f64) -> Self {
        let entries = Self::LOW.to_bits() >> Self::SHIFT..=(Self::HIGH.to_bits() >> Self::SHIFT) + 1;
        Table { zero: f(0.0) as f32, values: entries.map(|i| f(f32::from_bits(i << Self::SHIFT) as f64) as f32).collect() }
    }

    #[inline]
    pub fn at(&self, x: f32) -> f32 {
        if x < Self::LOW {
            return self.zero + (self.values[0] - self.zero) * (x.max(0.0) / Self::LOW);
        }
        let bits = x.min(Self::HIGH).to_bits();
        let i = ((bits >> Self::SHIFT) - (Self::LOW.to_bits() >> Self::SHIFT)) as usize;
        let t = (bits & ((1 << Self::SHIFT) - 1)) as f32 / (1 << Self::SHIFT) as f32;
        self.values[i] + (self.values[i + 1] - self.values[i]) * t
    }
}

// ---------------------------------------------------------------- matrices

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
type Exact = [[f64; 3]; 3];

#[inline]
pub fn mul(m: &Matrix, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

pub(crate) fn times(a: &Exact, b: &Exact) -> Exact {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

pub(crate) fn inverse(m: &Exact) -> Exact {
    let minor = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    std::array::from_fn(|r| std::array::from_fn(|c| minor(c, r) / det))
}

pub(crate) fn rounded(m: &Exact) -> Matrix {
    m.map(|row| row.map(|v| v as f32))
}

/// Linear RGB → XYZ under D50, the way ICC profiles describe a space.
fn to_xyz(p: &ColorProfile) -> Exact {
    let (r, g, b) = (p.red_colorant, p.green_colorant, p.blue_colorant);
    [[r.x, g.x, b.x], [r.y, g.y, b.y], [r.z, g.z, b.z]]
}

pub(crate) static WORKING_TO_XYZ: LazyLock<Exact> = LazyLock::new(|| to_xyz(&ColorProfile::new_pro_photo_rgb()));

// ------------------------------------------------------------------- Oklab

/// Oklab splits a colour into lightness, and hue and vividness as the eye judges them.
struct Oklab {
    to_cones: Matrix,
    from_cones: Matrix,
    to_lab: Matrix,
    from_lab: Matrix,
}

static OKLAB: LazyLock<Oklab> = LazyLock::new(|| {
    const D50_TO_D65: Exact = [
        [0.955_473_4, -0.023_098_5, 0.063_259_3],
        [-0.028_369_7, 1.009_995_4, 0.021_041_4],
        [0.012_314_0, -0.020_507_7, 1.330_365_9],
    ];
    const CONES: Exact = [
        [0.818_933_010_1, 0.361_866_742_4, -0.128_859_713_7],
        [0.032_984_543_6, 0.929_311_871_5, 0.036_145_638_7],
        [0.048_200_301_8, 0.264_366_269_1, 0.633_851_707_0],
    ];
    const LAB: Exact = [
        [0.210_454_255_3, 0.793_617_785_0, -0.004_072_046_8],
        [1.977_998_495_1, -2.428_592_205_0, 0.450_593_709_9],
        [0.025_904_037_1, 0.782_771_766_2, -0.808_675_766_0],
    ];
    // Rounding in the published numbers must not tint greys: white is exactly (1, 1, 1) in both.
    let even = |m: Exact| m.map(|row| row.map(|v| v / row.iter().sum::<f64>()));
    let cones = even(times(&CONES, &times(&D50_TO_D65, &WORKING_TO_XYZ)));
    let mut lab = LAB;
    let sum: f64 = lab[0].iter().sum();
    lab[0] = lab[0].map(|v| v / sum);
    for row in &mut lab[1..] {
        let rest: f64 = row.iter().sum::<f64>() / 3.0;
        *row = row.map(|v| v - rest);
    }
    Oklab { to_cones: rounded(&cones), from_cones: rounded(&inverse(&cones)), to_lab: rounded(&lab), from_lab: rounded(&inverse(&lab)) }
});

/// Lightness (0 to 1), and the two axes from green to red and from blue to yellow.
pub fn oklab(c: Light) -> [f32; 3] {
    mul(&OKLAB.to_lab, mul(&OKLAB.to_cones, c).map(f32::cbrt))
}

pub fn from_oklab(lab: [f32; 3]) -> Light {
    mul(&OKLAB.from_cones, mul(&OKLAB.from_lab, lab).map(|v| v * v * v))
}

/// The colour in the space `to` leads to, in proportion to light. What that space can show comes
/// out exact. Colours beyond it lose vividness until they fit, but keep their hue and lightness.
pub fn fit(c: Light, to: &Matrix) -> [f32; 3] {
    // Rounding errors aren't worth the detour.
    let inside = |v: &[f32; 3], slack: f32| v.iter().all(|x| (-slack..=1.0 + slack).contains(x));
    let direct = mul(to, c);
    if inside(&direct, 1e-4) {
        return direct.map(|v| v.clamp(0.0, 1.0));
    }
    let [l, a, b] = oklab(c);
    if l.is_nan() || l <= 0.0 {
        return [0.0; 3];
    }
    if l >= 1.0 {
        return [1.0; 3];
    }
    let (mut fits, mut too_much) = (0.0, 1.0);
    for _ in 0..12 {
        let k = (fits + too_much) / 2.0;
        if inside(&mul(to, from_oklab([l, a * k, b * k])), 0.0) {
            fits = k;
        } else {
            too_much = k;
        }
    }
    mul(to, from_oklab([l, a * fits, b * fits])).map(|v| v.clamp(0.0, 1.0))
}

/// Applies a tone curve to the strongest and the weakest channel and keeps the third in
/// proportion, so colours get brighter or darker but don't change their hue.
#[inline]
pub fn keep_hue(c: Light, curve: &Table) -> Light {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let (high, low) = (curve.at(max), curve.at(min));
    if max - min < 1e-7 {
        return [high; 3];
    }
    let k = (high - low) / (max - min);
    c.map(|v| low + (v - min) * k)
}

// ------------------------------------------------------------------ spaces

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Srgb,
    /// What Mac screens show.
    DisplayP3,
    /// What Epson's driver takes for photo papers.
    AdobeRgb,
}

struct SpaceData {
    from_working: Matrix,
    curve: Table,
    icc: Vec<u8>,
}

static SPACES: LazyLock<[SpaceData; 3]> = LazyLock::new(|| {
    let srgb = |x: f64| if x <= 0.003_130_8 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
    let make = |p: ColorProfile, curve: Table, files: &[&str]| SpaceData {
        from_working: rounded(&times(&inverse(&to_xyz(&p)), &WORKING_TO_XYZ)),
        curve,
        // The system's own file if there is one, so that nothing gets converted twice.
        icc: files.iter().find_map(|f| std::fs::read(f).ok()).unwrap_or_else(|| p.encode().unwrap_or_default()),
    };
    [
        make(ColorProfile::new_srgb(), Table::new(srgb), &["/System/Library/ColorSync/Profiles/sRGB Profile.icc", "C:/Windows/System32/spool/drivers/color/sRGB Color Space Profile.icm"]),
        make(ColorProfile::new_display_p3(), Table::new(srgb), &["/System/Library/ColorSync/Profiles/Display P3.icc"]),
        make(ColorProfile::new_adobe_rgb(), Table::new(|x| x.powf(256.0 / 563.0)), &["/System/Library/ColorSync/Profiles/AdobeRGB1998.icc"]),
    ]
});

impl Space {
    fn data(self) -> &'static SpaceData {
        &SPACES[self as usize]
    }

    /// The profile to embed in files with colours of this space.
    pub fn icc(self) -> &'static [u8] {
        &self.data().icc
    }

    /// The usual 0 to 255 numbers, with fractions.
    pub fn numbers(self, c: Light) -> [f32; 3] {
        let d = self.data();
        fit(c, &d.from_working).map(|v| d.curve.at(v) * 255.0)
    }
}

/// An sRGB colour as used in documents and on the web.
pub fn from_srgb(c: [u8; 3]) -> Light {
    static MATRIX: LazyLock<Matrix> = LazyLock::new(|| rounded(&times(&inverse(&WORKING_TO_XYZ), &to_xyz(&ColorProfile::new_srgb()))));
    mul(&MATRIX, c.map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }))
}

// ----------------------------------------------------------------- reading

/// What a photo's numbers mean.
pub enum Meaning<'a> {
    Icc(&'a [u8]),
    AdobeRgb,
    Srgb,
}

/// Converts a decoded photo, making it smaller by a whole factor on the way. Transparent
/// parts become white paper.
pub fn to_working(img: &DynamicImage, meaning: Meaning, shrink: u32) -> Rgb16 {
    let grey = !img.color().has_color();
    let profile = match meaning {
        // Only a profile of the right kind can describe these pixels.
        Meaning::Icc(icc) => ColorProfile::new_from_slice(icc).ok().filter(|p| p.color_space == if grey { DataColorSpace::Gray } else { DataColorSpace::Rgb }),
        Meaning::AdobeRgb => Some(ColorProfile::new_adobe_rgb()),
        Meaning::Srgb => None,
    };
    let options = TransformOptions { rendering_intent: RenderingIntent::RelativeColorimetric, allow_use_cicp_transfer: false, prefer_fixed_point: false, ..Default::default() };
    let transform = |p: &ColorProfile| {
        let layout = if p.color_space == DataColorSpace::Gray { Layout::Gray } else { Layout::Rgb };
        p.create_transform_16bit(layout, &ColorProfile::new_pro_photo_rgb(), Layout::Rgb, options).ok().map(|t| (t, layout))
    };
    let (transform, layout) = profile.as_ref().and_then(transform).or_else(|| transform(&ColorProfile::new_srgb())).expect("sRGB is always known");

    let (w, h) = (img.width() as usize, img.height() as usize);
    let k = (shrink.max(1) as usize).min(w).min(h);
    let (ow, oh) = (w / k, h / k);
    let mut out = Rgb16::new(ow as u32, oh as u32);
    by_rows(&mut out, ow * 3, 16, |first, rows| {
        let mut line = vec![0u16; w * 4];
        let mut packed = vec![0u16; w * if layout == Layout::Gray { 1 } else { 3 }];
        let mut converted = vec![0u16; w * 3];
        for (i, row) in rows.chunks_mut(ow * 3).enumerate() {
            let mut sums = vec![0u32; ow * 3];
            for y in (first + i) * k..(first + i + 1) * k {
                read_line(img, y, &mut line);
                if layout == Layout::Gray {
                    packed.iter_mut().zip(line.chunks(4)).for_each(|(p, c)| *p = c[0]);
                } else {
                    packed.chunks_mut(3).zip(line.chunks(4)).for_each(|(p, c)| p.copy_from_slice(&c[..3]));
                }
                transform.transform(&packed, &mut converted).expect("one line in, one line out");
                for (x, c) in converted.chunks(3).take(ow * k).enumerate() {
                    let alpha = line[x * 4 + 3] as u32;
                    for n in 0..3 {
                        sums[x / k * 3 + n] += (c[n] as u32 * alpha + 65535 * (65535 - alpha) + 32767) / 65535;
                    }
                }
            }
            let n = (k * k) as u32;
            row.iter_mut().zip(&sums).for_each(|(v, s)| *v = ((s + n / 2) / n) as u16);
        }
    });
    out
}

/// One line as red, green, blue and opacity with 16 bits each.
fn read_line(img: &DynamicImage, y: usize, line: &mut [u16]) {
    fn fill<T: Copy, const N: usize>(line: &mut [u16], raw: &[T], w: usize, y: usize, wide: impl Fn(T) -> u16) {
        for (out, p) in line.chunks_mut(4).zip(raw[y * w * N..].chunks(N)) {
            let v = |k: usize| wide(p[k]);
            let (rgb, a) = match N {
                1 => ([v(0); 3], 65535),
                2 => ([v(0); 3], v(1)),
                3 => ([v(0), v(1), v(2)], 65535),
                _ => ([v(0), v(1), v(2)], v(3)),
            };
            out.copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
    }
    let w = img.width() as usize;
    let wide = |v: u8| v as u16 * 257;
    match img {
        DynamicImage::ImageLuma8(b) => fill::<_, 1>(line, b.as_raw(), w, y, wide),
        DynamicImage::ImageLumaA8(b) => fill::<_, 2>(line, b.as_raw(), w, y, wide),
        DynamicImage::ImageRgb8(b) => fill::<_, 3>(line, b.as_raw(), w, y, wide),
        DynamicImage::ImageRgba8(b) => fill::<_, 4>(line, b.as_raw(), w, y, wide),
        DynamicImage::ImageLuma16(b) => fill::<_, 1>(line, b.as_raw(), w, y, |v| v),
        DynamicImage::ImageLumaA16(b) => fill::<_, 2>(line, b.as_raw(), w, y, |v| v),
        DynamicImage::ImageRgb16(b) => fill::<_, 3>(line, b.as_raw(), w, y, |v| v),
        DynamicImage::ImageRgba16(b) => fill::<_, 4>(line, b.as_raw(), w, y, |v| v),
        DynamicImage::ImageRgb32F(b) => fill::<_, 3>(line, b.as_raw(), w, y, |v| (v.clamp(0.0, 1.0) * 65535.0) as u16),
        DynamicImage::ImageRgba32F(b) => fill::<_, 4>(line, b.as_raw(), w, y, |v| (v.clamp(0.0, 1.0) * 65535.0) as u16),
        other => fill::<_, 4>(line, other.to_rgba16().as_raw(), w, y, |v| v),
    }
}

// ----------------------------------------------------------------- writing

/// What a finished page is for.
#[derive(Clone)]
pub enum Output {
    /// Something that knows this space: a screen, a file, or Epson's driver with its own colours.
    Space(Space),
    /// The printer with its colour adjustment off: the numbers that put these colours on this paper.
    Ink(Arc<PaperProfile>),
    /// The screen, showing what those numbers look like on that paper.
    Proof(Arc<PaperProfile>),
}

impl Output {
    /// The space the numbers are in, or for ink the one they have to pass through unchanged.
    pub fn space(&self) -> Space {
        match self {
            Output::Space(s) => *s,
            Output::Ink(_) => Space::AdobeRgb,
            Output::Proof(_) => Space::DisplayP3,
        }
    }

    /// 0 to 255, with fractions.
    pub fn numbers(&self, c: Light) -> [f32; 3] {
        match self {
            Output::Space(s) => s.numbers(c),
            Output::Ink(paper) => paper.ink(c).map(|v| v * 255.0),
            Output::Proof(paper) => Space::DisplayP3.numbers(paper.look(paper.ink(c))),
        }
    }

    /// `lighter` (-100 to 100) lifts or lowers the tones between black and white.
    pub fn finish(&self, page: &Rgb16, lighter: f32) -> RgbImage {
        let w = page.width() as usize;
        let mut out = RgbImage::new(page.width(), page.height());
        let bend = 1.0 + lighter.abs().min(100.0) as f64 / 200.0;
        let lift = (lighter != 0.0).then(|| Table::new(|x| x.powf(if lighter > 0.0 { 1.0 / bend } else { bend })));
        by_rows(&mut out, w * 3, 16, |first, rows| {
            // Plain areas are common, white paper above all.
            let mut last = ([65535u16; 3], self.numbers([1.0; 3]));
            for (i, row) in rows.chunks_mut(w * 3).enumerate() {
                let y = first + i;
                for (x, (o, p)) in row.chunks_mut(3).zip(page.as_raw()[y * w * 3..].chunks(3)).enumerate() {
                    if p != last.0 {
                        let c = light(p);
                        let c = lift.as_ref().map_or(c, |table| keep_hue(c, table));
                        last = ([p[0], p[1], p[2]], self.numbers(c));
                    }
                    write(o, last.1, x, y);
                }
            }
        });
        out
    }
}

/// Rounds 0 to 255 numbers with a fine, even pattern, so that smooth gradients stay smooth.
/// All channels round alike, which keeps greys grey. Numbers that are as good as whole stay
/// clean, above all white: it mustn't get a single drop of ink.
#[inline]
pub fn write(out: &mut [u8], v: [f32; 3], x: usize, y: usize) {
    let t = (52.982_918 * (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract()).fract();
    let t = 0.05 + t * 0.9;
    for k in 0..3 {
        out[k] = (v[k] + t) as u8;
    }
}

/// Shares out the rows of a picture among the processor's cores, `rows` at a time.
/// `work` gets the number of its first row.
pub fn by_rows<T: Send>(data: &mut [T], stride: usize, rows: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    if data.is_empty() || stride == 0 {
        return;
    }
    let parts = data.len().div_ceil(stride * rows);
    if parts == 1 {
        return work(0, data);
    }
    let queue = Mutex::new(data.chunks_mut(stride * rows).enumerate());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(parts);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                let Some((i, part)) = next else { break };
                work(i * rows, part);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], by: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= by)
    }

    #[test]
    fn tables_follow_their_curve() {
        let t = Table::new(|x| x.powf(1.0 / 2.4));
        for x in [0.0f32, 1e-6, 1e-4, 0.003, 0.18, 0.5, 0.999, 1.0, 7.3] {
            let exact = x.powf(1.0 / 2.4);
            assert!((t.at(x) - exact).abs() < 2e-5 + if x < 1.0 / 65536.0 { 0.01 } else { 0.0 }, "{x}: {} instead of {exact}", t.at(x));
        }
        assert_eq!(t.at(-1.0), 0.0);
    }

    #[test]
    fn storing_loses_nothing() {
        for c in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.18, 0.18, 0.18], [0.9, 0.02, 0.4], [0.001, 0.002, 0.0015]] {
            assert!(close(light(&store(c)), c, 2e-5), "{c:?}");
        }
    }

    #[test]
    fn srgb_survives_the_round_trip() {
        for c in [[0u8, 0, 0], [255, 255, 255], [118, 118, 118], [255, 0, 0], [0, 255, 0], [0, 0, 255], [12, 200, 97], [3, 2, 1]] {
            let stored = light(&store(from_srgb(c)));
            assert!(close(Space::Srgb.numbers(stored), c.map(|v| v as f32), 0.06), "{c:?} became {:?}", Space::Srgb.numbers(stored));
        }
    }

    #[test]
    fn greys_stay_grey_everywhere() {
        for v in [0.0, 0.002, 0.18, 0.6, 1.0] {
            let [l, a, b] = oklab([v; 3]);
            assert!(a.abs() < 1e-4 && b.abs() < 1e-4 && (l - v.cbrt()).abs() < 1e-4, "{v}: {l} {a} {b}");
            assert!(close(from_oklab([l, 0.0, 0.0]), [v; 3], 1e-4));
            for s in [Space::Srgb, Space::DisplayP3, Space::AdobeRgb] {
                let [r, g, b] = s.numbers([v; 3]);
                assert!((r - g).abs() < 0.03 && (g - b).abs() < 0.03, "{s:?} {v}: {r} {g} {b}");
            }
        }
    }

    #[test]
    fn colours_that_do_not_fit_keep_hue_and_lightness() {
        // The most vivid green a P3 screen has isn't in sRGB.
        let p3 = rounded(&times(&inverse(&WORKING_TO_XYZ), &to_xyz(&ColorProfile::new_display_p3())));
        let green = mul(&p3, [0.0, 1.0, 0.0]);
        let to = &Space::Srgb.data().from_working;
        let back = rounded(&times(&inverse(&WORKING_TO_XYZ), &to_xyz(&ColorProfile::new_srgb())));
        let fitted = oklab(mul(&back, fit(green, to)));
        let wanted = oklab(green);
        let hue = |c: [f32; 3]| c[2].atan2(c[1]);
        assert!((fitted[0] - wanted[0]).abs() < 0.002 && (hue(fitted) - hue(wanted)).abs() < 0.01, "{fitted:?} for {wanted:?}");
        assert!(fitted[1].hypot(fitted[2]) < wanted[1].hypot(wanted[2]));
        assert_eq!((fit([2.0; 3], &IDENTITY), fit([-1.0; 3], &IDENTITY)), ([1.0; 3], [0.0; 3]));
    }

    #[test]
    fn rounding_keeps_whole_numbers_and_averages_out() {
        let mut out = [0u8; 3];
        let mut sum = 0.0;
        for i in 0..10_000 {
            write(&mut out, [118.0, 0.0, 255.0], i % 100, i / 100);
            assert_eq!(out, [118, 0, 255]);
            write(&mut out, [77.25; 3], i % 100, i / 100);
            sum += out[0] as f32;
        }
        assert!((sum / 10_000.0 - 77.25).abs() < 0.04, "{}", sum / 10_000.0);
    }

    #[test]
    fn photos_come_in_with_their_own_meaning() {
        let px = |img: DynamicImage, meaning: Meaning| light(&to_working(&img, meaning, 1).get_pixel(0, 0).0);
        let rgb = |c: [u8; 3]| DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 2, Rgb(c)));
        assert!(close(px(rgb([200, 100, 50]), Meaning::Srgb), from_srgb([200, 100, 50]), 1e-3));
        // The same numbers mean a stronger red in Adobe RGB.
        let adobe = px(rgb([200, 60, 50]), Meaning::AdobeRgb);
        assert!(close(Space::AdobeRgb.numbers(adobe), [200.0, 60.0, 50.0], 0.2), "{:?}", Space::AdobeRgb.numbers(adobe));
        let icc = Space::DisplayP3.icc();
        let p3 = px(rgb([250, 80, 30]), Meaning::Icc(icc));
        assert!(close(Space::DisplayP3.numbers(p3), [250.0, 80.0, 30.0], 0.2), "{:?}", Space::DisplayP3.numbers(p3));
        // Transparent means paper, and 16 bits stay 16 bits.
        let clear = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0])));
        assert_eq!(px(clear, Meaning::Srgb), [1.0; 3]);
        let fine = |v: u16| DynamicImage::ImageLuma16(ImageBuffer::from_pixel(2, 2, image::Luma([v])));
        assert!(px(fine(30_000), Meaning::Srgb)[1] < px(fine(30_020), Meaning::Srgb)[1]);
    }

    #[test]
    fn shrinking_averages_blocks() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(9, 6, |x, _| Rgb([if x % 2 == 0 { 100 } else { 200 }; 3])));
        let small = to_working(&img, Meaning::Srgb, 2);
        assert_eq!(small.dimensions(), (4, 3));
        let p = small.get_pixel(1, 1).0;
        let (dark, bright) = (store(from_srgb([100; 3]))[0], store(from_srgb([200; 3]))[0]);
        assert!((p[0] as i32 - (dark as i32 + bright as i32) / 2).abs() < 40, "{p:?}");
    }
}
