//! A printer maker's measured colour profile (ICC) for one kind of paper: which numbers the
//! printer needs for a colour, and what colour comes out for given numbers.

use crate::color::{inverse, mul, rounded, Light, Matrix, WORKING_TO_XYZ};
use std::path::Path;
use std::sync::LazyLock;

/// The white of the profiles' own colour space (D50).
const WHITE: [f32; 3] = [0.964_2, 1.0, 0.824_9];

static TO_XYZ: LazyLock<Matrix> = LazyLock::new(|| rounded(&WORKING_TO_XYZ));
static FROM_XYZ: LazyLock<Matrix> = LazyLock::new(|| rounded(&inverse(&WORKING_TO_XYZ)));

pub struct PaperProfile {
    to_ink: Lut,
    from_ink: Lut,
    /// How much light the darkest ink still reflects, compared with the paper.
    black: f32,
}

impl PaperProfile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&bytes).ok_or_else(|| format!("{}: not a measured printer profile", path.display()))
    }

    fn parse(b: &[u8]) -> Option<Self> {
        if b.get(12..24)? != b"prtrRGB Lab " {
            return None;
        }
        let word = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let tag = |name: &[u8; 4]| {
            (0..word(128)? as usize).map(|i| 132 + 12 * i).find(|at| b.get(*at..at + 4) == Some(name)).and_then(|at| {
                let (start, len) = (word(at + 4)? as usize, word(at + 8)? as usize);
                b.get(start..start.checked_add(len)?)
            })
        };
        // Table 1 of each direction is the one that aims for the same colours as the original.
        let (mut to_ink, mut from_ink) = (Lut::parse(tag(b"B2A1")?)?, Lut::parse(tag(b"A2B1")?)?);
        // Bare paper is lightness 100 by definition. Profiles differ in how they write that number,
        // and reading it wrong would put ink on white.
        let hundred = from_ink.at([1.0; 3])[0];
        (to_ink.lab.0, from_ink.lab.0) = (hundred / 100.0, hundred / 100.0);
        let black = to_light(from_ink.ink_to_lab([0.0; 3])[0].max(0.0));
        // No ink is perfectly black: such a profile wasn't measured.
        (black > 0.0005).then_some(PaperProfile { to_ink, from_ink, black })
    }

    /// The numbers (0 to 1) that make the printer produce this colour, or the closest it can.
    /// White is the bare paper. What's darker than the ink can get is compressed, not cut off,
    /// so shadows keep their detail.
    pub fn ink(&self, c: Light) -> [f32; 3] {
        if c.iter().all(|v| *v >= 0.9999) {
            return [1.0; 3];
        }
        let xyz = mul(&TO_XYZ, c);
        let f: [f32; 3] = std::array::from_fn(|k| from_light(xyz[k] / WHITE[k] * (1.0 - self.black) + self.black));
        self.to_ink.lab_to_ink([f[1] * 116.0 - 16.0, (f[0] - f[1]) * 500.0, (f[1] - f[2]) * 200.0])
    }

    /// What these numbers look like on the paper, whose own white counts as white. That's how the
    /// eye sees a print, and it's right on a screen that is as bright as the paper.
    pub fn look(&self, ink: [f32; 3]) -> Light {
        let [l, a, b] = self.from_ink.ink_to_lab(ink);
        let y = (l + 16.0) / 116.0;
        let f = [y + a / 500.0, y, y - b / 200.0];
        mul(&FROM_XYZ, std::array::from_fn(|k| to_light(f[k] * 116.0 - 16.0) * WHITE[k]))
    }
}

/// CIE lightness (0 to 100) → light (0 to 1).
fn to_light(l: f32) -> f32 {
    if l > 8.0 { ((l + 16.0) / 116.0).powi(3) } else { l / 903.296_3 }
}

/// Light → the cube root scale CIE Lab is built on.
fn from_light(y: f32) -> f32 {
    if y > 0.008_856_452 { y.cbrt() } else { (903.296_3 * y + 16.0) / 116.0 }
}

/// A colour table: a curve per channel, a cube of measured colours, and a curve per result.
/// Leads from Lab to device numbers (0 to 1) or back.
struct Lut {
    /// How lightness, and the two colour axes, are written as 0 to 1.
    lab: (f32, f32),
    grid: usize,
    input: [Vec<f32>; 3],
    cube: Vec<[f32; 3]>,
    output: [Vec<f32>; 3],
}

impl Lut {
    fn parse(t: &[u8]) -> Option<Self> {
        let grid = *t.get(10)? as usize;
        if t.get(8..10)? != [3, 3] || grid < 2 {
            return None;
        }
        let half = |at: usize| Some(u16::from_be_bytes(t.get(at..at + 2)?.try_into().ok()?) as usize);
        // The same layout with 8 and 16 bits, but only the latter says how long its curves are.
        let (start, n, m, size, axis) = match t.get(..4)? {
            b"mft2" => (52, half(48)?, half(50)?, 2, 256.0 / 65535.0),
            b"mft1" => (48, 256, 256, 1, 1.0 / 255.0),
            _ => return None,
        };
        let count = 3 * n + 3 * grid.pow(3) + 3 * m;
        let data = t.get(start..start + count * size)?;
        if n < 2 || m < 2 {
            return None;
        }
        let v: Vec<f32> = match size {
            2 => data.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]]) as f32 / 65535.0).collect(),
            _ => data.iter().map(|c| *c as f32 / 255.0).collect(),
        };
        let (curves, rest) = v.split_at(3 * n);
        let (cube, ends) = rest.split_at(3 * grid.pow(3));
        Some(Lut {
            lab: (0.01, axis),
            grid,
            input: std::array::from_fn(|k| curves[k * n..(k + 1) * n].to_vec()),
            cube: cube.chunks(3).map(|c| [c[0], c[1], c[2]]).collect(),
            output: std::array::from_fn(|k| ends[k * m..(k + 1) * m].to_vec()),
        })
    }

    fn lab_to_ink(&self, [l, a, b]: [f32; 3]) -> [f32; 3] {
        self.at([l * self.lab.0, (a + 128.0) * self.lab.1, (b + 128.0) * self.lab.1])
    }

    fn ink_to_lab(&self, ink: [f32; 3]) -> [f32; 3] {
        let [l, a, b] = self.at(ink);
        [l / self.lab.0, a / self.lab.1 - 128.0, b / self.lab.1 - 128.0]
    }

    /// Looks up 0 to 1 values, between the entries too.
    fn at(&self, v: [f32; 3]) -> [f32; 3] {
        let find = |x: f32, len: usize| {
            let x = x.clamp(0.0, 1.0) * (len - 1) as f32;
            let i = (x as usize).min(len - 2);
            (i, x - i as f32)
        };
        let curve = |c: &[f32], x: f32| {
            let (i, t) = find(x, c.len());
            c[i] + (c[i + 1] - c[i]) * t
        };
        let g = self.grid;
        let [(x, fx), (y, fy), (z, fz)] = std::array::from_fn(|k| find(curve(&self.input[k], v[k]), g));
        let mut out = [0.0; 3];
        for corner in 0..8 {
            let (i, j, k) = (corner >> 2, corner >> 1 & 1, corner & 1);
            let part = |on: usize, f: f32| if on == 1 { f } else { 1.0 - f };
            let weight = part(i, fx) * part(j, fy) * part(k, fz);
            let c = &self.cube[((x + i) * g + y + j) * g + z + k];
            for n in 0..3 {
                out[n] += c[n] * weight;
            }
        }
        std::array::from_fn(|k| curve(&self.output[k], out[k]))
    }
}

#[cfg(any(test, feature = "test-printer"))]
pub(crate) mod tests {
    use super::*;

    /// A made-up paper: ink down to L* 5, and device numbers equal to L* / 100 on greys.
    pub(crate) fn sample() -> PaperProfile {
        let ramp = vec![0.0, 1.0];
        let curves = || std::array::from_fn(|_| ramp.clone());
        let corner = |f: &dyn Fn(usize, usize, usize) -> [f32; 3]| (0..8).map(|c| f(c >> 2, c >> 1 & 1, c & 1)).collect();
        let lab = (0.01, 1.0 / 256.0);
        let chroma = 0.2;
        let from_ink = Lut { lab, grid: 2, input: curves(), output: curves(), cube: corner(&|r, g, b| {
            [0.05 + 0.95 * (r + g + b) as f32 / 3.0, 0.5 + (r as f32 - g as f32) * chroma, 0.5 + (g as f32 - b as f32) * chroma]
        }) };
        // Invert the two colour differences above, keeping the mean at L* / 100.
        let to_ink = Lut { lab, grid: 2, input: curves(), output: curves(), cube: corner(&|l, a, b| {
            let rg = (a as f32 - 0.5) / chroma;
            let gb = (b as f32 - 0.5) / chroma;
            let g = l as f32 + (gb - rg) / 3.0;
            [g + rg, g, g - gb]
        }) };
        PaperProfile { to_ink, from_ink, black: to_light(5.0) }
    }

    #[test]
    fn sample_paper_keeps_colours_distinct_in_a_proof() {
        let p = sample();
        let [r, g, b] = p.look(p.ink([0.6, 0.1, 0.1]));
        assert!(r > g + 0.1 && r > b + 0.1, "{r} {g} {b}");
    }

    #[test]
    fn white_stays_bare_paper_and_black_is_the_darkest_ink() {
        let p = sample();
        assert_eq!(p.ink([1.0; 3]), [1.0; 3]);
        let white = p.look([1.0; 3]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 0.002), "{white:?}");
        // Black asks for L* 5, the darkest there is, and nothing darker than that is lost.
        let (black, dark) = (p.ink([0.0; 3])[0], p.ink([0.001; 3])[0]);
        assert!((black - 0.05).abs() < 0.001 && dark > black, "{black} {dark}");
    }

    #[test]
    fn reads_both_kinds_of_tables_and_rejects_others() {
        // Two-entry curves and a 2 × 2 × 2 cube that hands its input through.
        let numbers: Vec<u16> = [0, 65535].repeat(3).into_iter()
            .chain((0..8u16).flat_map(|c| [c >> 2, c >> 1 & 1, c & 1].map(|on| on * 65535)))
            .chain([0, 65535].repeat(3)).collect();
        let mut t = b"mft2\0\0\0\0\x03\x03\x02\0".to_vec();
        t.extend([0; 36]);
        t.extend([0, 2, 0, 2]);
        t.extend(numbers.iter().flat_map(|v| v.to_be_bytes()));
        let lut = Lut::parse(&t).unwrap();
        for v in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.25, 0.5, 0.9]] {
            assert!(lut.at(v).iter().zip(v).all(|(a, b)| (a - b).abs() < 1e-5));
        }
        assert!(Lut::parse(&t[..60]).is_none(), "cut short");
        assert!(PaperProfile::parse(&t).is_none());
        assert!(PaperProfile::parse(b"").is_none());
    }
}
