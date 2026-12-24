//! Spot removal: covers part of a photo with another part. Only the texture is taken from there.
//! Colour and brightness come from the surroundings of the spot itself, so the patch blends in
//! even where the light changes.

use crate::color::Rgb16;
use crate::imaging::SourceImage;
use crate::model::Spot;
use std::collections::HashMap;
use std::sync::Arc;

/// In radii: how far the patch reaches, soft edge included, and the ring it's matched to.
const SOFT: f32 = 0.8;
const EDGE: f32 = 1.1;
const RING: f32 = 1.7;
/// Colour matching works in squares this much smaller than the radius.
const DETAIL: f32 = 8.0;

/// The photo with its spots removed; the same one if there aren't any.
pub fn healed(photo: SourceImage, spots: &[Spot]) -> SourceImage {
    if spots.is_empty() {
        return photo;
    }
    let (w, h) = (photo.orig_w, photo.orig_h);
    // Only copies the photo if someone else still needs the original.
    let mut img = Arc::unwrap_or_clone(photo.img);
    spots.iter().for_each(|s| heal(&mut img, s));
    SourceImage::new(img, w, h)
}

/// A spot in pixels.
struct Shape {
    line: Vec<(f32, f32)>,
    radius: f32,
    from: (i64, i64),
}

impl Shape {
    fn new(spot: &Spot, img: &Rgb16) -> Option<Self> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let radius = spot.radius * w.max(h);
        let line: Vec<(f32, f32)> = spot.points.iter().map(|p| (p[0] * w, p[1] * h)).collect();
        let sound = radius > 0.0 && radius <= w.max(h) && line.iter().all(|p| p.0.is_finite() && p.1.is_finite());
        let from = ((spot.from[0] * w).round() as i64, (spot.from[1] * h).round() as i64);
        (sound && !line.is_empty() && from != (0, 0)).then_some(Shape { line, radius: radius.max(1.0), from })
    }

    /// Distance to the middle of the stroke, in radii.
    fn far(&self, x: f32, y: f32) -> f32 {
        let to = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx * dx + dy * dy;
            let t = if len > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
            (x - a.0 - dx * t).hypot(y - a.1 - dy * t)
        };
        let first = to(self.line[0], self.line[0]);
        self.line.windows(2).map(|w| to(w[0], w[1])).fold(first, f32::min) / self.radius
    }

    /// Calls `each` for every square of side `size` whose middle is within `reach` radii.
    fn squares(&self, size: f32, reach: f32, mut each: impl FnMut((i32, i32), f32)) {
        let grow = reach * self.radius;
        let mut rows: HashMap<i32, (i32, i32)> = HashMap::new();
        let ends = self.line.iter().zip(self.line.iter().skip(1).chain(self.line.last()));
        for (a, b) in ends {
            // Short steps, so that a long diagonal stroke doesn't cover its whole bounding box.
            let steps = ((b.0 - a.0).hypot(b.1 - a.1) / self.radius).ceil().max(1.0) as i32;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                let at = |v: f32| (v / size).floor() as i32;
                for row in at(y - grow)..=at(y + grow) {
                    let span = rows.entry(row).or_insert((i32::MAX, i32::MIN));
                    *span = (span.0.min(at(x - grow)), span.1.max(at(x + grow)));
                }
            }
        }
        for (row, (from, to)) in rows {
            for col in from..=to {
                let far = self.far((col as f32 + 0.5) * size, (row as f32 + 0.5) * size);
                if far <= reach {
                    each((col, row), far);
                }
            }
        }
    }
}

fn pixel(img: &Rgb16, x: i64, y: i64) -> [f32; 3] {
    let p = img.get_pixel(x.clamp(0, img.width() as i64 - 1) as u32, y.clamp(0, img.height() as i64 - 1) as u32);
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

fn heal(img: &mut Rgb16, spot: &Spot) {
    let Some(shape) = Shape::new(spot, img) else { return };
    let size = (shape.radius / DETAIL).max(1.0);
    let match_up = Matching::new(img, &shape, size);
    let mut patch: Vec<(u32, u32, [u16; 3])> = Vec::new();
    shape.squares(1.0, EDGE, |(x, y), far| {
        if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
            return;
        }
        let texture = pixel(img, x as i64 + shape.from.0, y as i64 + shape.from.1);
        let shift = match_up.at((x as f32 + 0.5) / size - 0.5, (y as f32 + 0.5) / size - 0.5);
        let old = pixel(img, x as i64, y as i64);
        let t = ((far - SOFT) / (EDGE - SOFT)).clamp(0.0, 1.0);
        let cover = 1.0 - t * t * (3.0 - 2.0 * t);
        let new = std::array::from_fn(|k| (old[k] + (texture[k] + shift[k] - old[k]) * cover).round().clamp(0.0, 65535.0) as u16);
        patch.push((x as u32, y as u32, new));
    });
    for (x, y, p) in patch {
        img.get_pixel_mut(x, y).0 = p;
    }
}

/// The difference between the spot's place and the part that covers it. It's known in a ring
/// around the spot; inside, it's spread evenly from there (Poisson image editing).
struct Matching {
    index: HashMap<(i32, i32), usize>,
    shift: Vec<[f32; 3]>,
}

impl Matching {
    fn new(img: &Rgb16, shape: &Shape, size: f32) -> Self {
        let (w, h) = (img.width() as i64, img.height() as i64);
        let inside = |x: i64, y: i64| x >= 0 && y >= 0 && x < w && y < h;
        let (mut index, mut shift, mut known) = (HashMap::new(), Vec::new(), Vec::new());
        shape.squares(size, RING, |(col, row), far| {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            if far >= EDGE {
                for y in (row as f32 * size) as i64..=((row + 1) as f32 * size - 0.5) as i64 {
                    for x in (col as f32 * size) as i64..=((col + 1) as f32 * size - 0.5) as i64 {
                        let (sx, sy) = (x + shape.from.0, y + shape.from.1);
                        if inside(x, y) && inside(sx, sy) {
                            let (here, there) = (pixel(img, x, y), pixel(img, sx, sy));
                            (0..3).for_each(|k| sum[k] += here[k] - there[k]);
                            n += 1.0;
                        }
                    }
                }
                if n == 0.0 {
                    return; // beyond the photo's edge
                }
            }
            index.insert((col, row), shift.len());
            shift.push(sum.map(|v| if n > 0.0 { v / n } else { 0.0 }));
            known.push(n > 0.0);
        });

        let near: Vec<Vec<usize>> = {
            let mut near = vec![Vec::new(); shift.len()];
            for (&(x, y), &i) in &index {
                near[i] = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().filter_map(|c| index.get(c).copied()).collect();
            }
            near
        };
        // Where the ring just touches something else, like a frame next to the spot, its colour
        // would bleed into the patch.
        let edge: Vec<usize> = (0..shift.len()).filter(|&i| known[i]).collect();
        let typical: [f32; 3] = std::array::from_fn(|k| share(&mut edge.iter().map(|&i| shift[i][k]).collect::<Vec<f32>>(), 0.5));
        let off: Vec<f32> = edge.iter().map(|&i| apart(shift[i], typical).sqrt()).collect();
        let limit = (4.0 * share(&mut off.clone(), 0.5)).max(600.0);
        if off.iter().filter(|v| **v > limit).count() * 3 < edge.len() {
            edge.iter().zip(&off).filter(|(_, v)| **v > limit).for_each(|(&i, _)| known[i] = false);
        }
        // Grain and noise in the ring aren't differences in light.
        for _ in 0..3 {
            let before = shift.clone();
            for i in (0..shift.len()).filter(|&i| known[i]) {
                let around: Vec<usize> = near[i].iter().copied().filter(|&j| known[j]).chain([i, i]).collect();
                shift[i] = std::array::from_fn(|k| around.iter().map(|&j| before[j][k]).sum::<f32>() / around.len() as f32);
            }
        }
        let mean: [f32; 3] = {
            let n = known.iter().filter(|k| **k).count().max(1) as f32;
            std::array::from_fn(|k| (0..shift.len()).filter(|&i| known[i]).map(|i| shift[i][k]).sum::<f32>() / n)
        };
        let open: Vec<usize> = (0..shift.len()).filter(|&i| !known[i] && !near[i].is_empty()).collect();
        open.iter().for_each(|&i| shift[i] = mean);
        for _ in 0..90 {
            for &i in &open {
                for k in 0..3 {
                    let around = near[i].iter().map(|&j| shift[j][k]).sum::<f32>() / near[i].len() as f32;
                    shift[i][k] += (around - shift[i][k]) * 1.7;
                }
            }
        }
        Matching { index, shift }
    }

    /// Between the four nearest squares.
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (col, row) = (x.floor(), y.floor());
        let (mut sum, mut total) = ([0.0; 3], 1e-6);
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let part = |on: i32, t: f32| if on == 1 { t } else { 1.0 - t };
            if let Some(&i) = self.index.get(&(col as i32 + dx, row as i32 + dy)) {
                let weight = part(dx, x - col) * part(dy, y - row);
                (0..3).for_each(|k| sum[k] += self.shift[i][k] * weight);
                total += weight;
            }
        }
        sum.map(|v| v / total)
    }
}

/// The best place nearby to cover a spot from: of the same material, continuing what's around the
/// spot, and without anything in it that draws attention. As in [`Spot::from`].
pub fn find_source(img: &Rgb16, spot: &Spot, others: &[Spot]) -> [f32; 2] {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let anywhere = |s: &Spot| Shape::new(&Spot { from: [1.0, 1.0], ..s.clone() }, img);
    let Some(shape) = anywhere(spot) else { return [0.0; 2] };
    let taken: Vec<Shape> = others.iter().filter_map(anywhere).collect();
    let on_photo = |p: (f32, f32)| p.0 >= 0.0 && p.1 >= 0.0 && p.0 < w && p.1 < h;

    // Small squares in the ring and inside. A hundred of each are enough to judge by.
    let (mut ring, mut inner) = (Vec::new(), Vec::new());
    let size = (shape.radius / 4.0).max(1.0);
    shape.squares(size, RING, |(col, row), far| {
        let p = ((col as f32 + 0.5) * size, (row as f32 + 0.5) * size);
        if far >= EDGE { ring.push(p) } else { inner.push(p) }
    });
    let thin = |v: Vec<(f32, f32)>| {
        let k = v.len().div_ceil(100).max(1);
        v.into_iter().step_by(k).collect::<Vec<_>>()
    };
    let (ring, inner) = (thin(ring), thin(inner));
    let look = |p: (f32, f32)| Square::new(img, p, size);
    let here: Vec<Option<Square>> = ring.iter().map(|p| on_photo(*p).then(|| look(*p))).collect();
    let mine = Material::new(here.iter().flatten());

    let cost = |dx: f32, dy: f32| -> Option<f32> {
        let shifted = |p: &(f32, f32)| (p.0 + dx, p.1 + dy);
        let free = |p: (f32, f32)| on_photo(p) && taken.iter().all(|t| t.far(p.0, p.1) > 1.0) && shape.far(p.0, p.1) > 1.0;
        if !inner.iter().map(shifted).all(free) {
            return None;
        }
        let inside: Vec<Square> = inner.iter().map(|p| look(shifted(p))).collect();
        let cover = Material::new(inside.iter());
        let same_material = 0.25 * apart(mine.color, cover.color) + 2.0 * (mine.rough - cover.rough).powi(2);
        // Even a small part that differs from the rest would show.
        let mut odd: Vec<f32> = inside.iter().map(|s| (apart(s.color, cover.color) - s.grain()).max(0.0) + (s.rough - 1.5 * cover.rough).max(0.0).powi(2)).collect();
        let stands_out = share(&mut odd, 0.93);

        // How well the surroundings go on across the edge, apart from an even difference in
        // light. What's special about the spot's own surroundings can't be matched by anything.
        let pairs: Vec<(&Square, Square)> = here.iter().zip(&ring).filter_map(|(a, p)| {
            let p = shifted(p);
            a.as_ref().filter(|_| on_photo(p)).map(|a| (a, look(p)))
        }).collect();
        if pairs.len() * 2 < ring.len() {
            return None;
        }
        let theirs = Material::new(pairs.iter().map(|(_, b)| b));
        let mut gaps: Vec<f32> = pairs.iter().map(|(a, b)| {
            let lifted = std::array::from_fn(|k| b.color[k] + mine.color[k] - theirs.color[k]);
            (apart(a.color, lifted) - a.grain() - b.grain()).max(0.0)
        }).collect();
        gaps.sort_unstable_by(f32::total_cmp);
        let most = &gaps[..(gaps.len() * 3).div_ceil(4)];
        let goes_on = most.iter().sum::<f32>() / most.len().max(1) as f32;

        Some((same_material + stands_out + 0.7 * goes_on).sqrt() * (1.0 + 0.03 * dx.hypot(dy) / shape.radius))
    };

    let mut best: Option<(f32, f32, f32)> = None;
    let mut attempt = |dx: f32, dy: f32| {
        if let Some(c) = cost(dx, dy).filter(|c| best.is_none_or(|b| *c < b.0)) {
            best = Some((c, dx, dy));
        }
    };
    let length = shape.line.windows(2).map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1)).sum::<f32>() / shape.radius;
    for far in [2.15, 2.5, 3.0, 3.6, 4.4, 5.4, 7.0, 9.0, 12.0, 2.3 + length] {
        for i in 0..32 {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 32.0).sin_cos();
            attempt(far * shape.radius * cos, far * shape.radius * sin);
        }
    }
    match best {
        Some((_, dx, dy)) => [dx / w, dy / h],
        // Nowhere to go without overlapping, as with a spot that fills a tiny photo.
        None => [if shape.line[0].0 < w / 2.0 { 1.0 } else { -1.0 } * 2.4 * shape.radius / w, 0.0],
    }
}

/// A small piece of the photo: its mean colour, and how much it varies around that.
struct Square {
    color: [f32; 3],
    rough: f32,
}

impl Square {
    fn new(img: &Rgb16, (x, y): (f32, f32), size: f32) -> Self {
        let (mut color, mut squares) = ([0.0f32; 3], 0.0f32);
        for i in 0..9 {
            let (dx, dy) = ((i % 3 - 1) as f32 / 3.0 * size, (i / 3 - 1) as f32 / 3.0 * size);
            let c = pixel(img, (x + dx) as i64, (y + dy) as i64);
            (0..3).for_each(|k| color[k] += c[k] / 9.0);
            squares += c.iter().map(|v| v * v / 9.0).sum::<f32>();
        }
        Square { color, rough: (squares - color.iter().map(|v| v * v).sum::<f32>()).max(0.0).sqrt() }
    }

    /// How far off the mean of so few pixels is just by chance.
    fn grain(&self) -> f32 {
        self.rough * self.rough / 9.0
    }
}

/// What most squares have in common; a few that show something else don't matter.
struct Material {
    color: [f32; 3],
    rough: f32,
}

impl Material {
    fn new<'a>(squares: impl Iterator<Item = &'a Square> + Clone) -> Self {
        let middle = |value: &dyn Fn(&Square) -> f32| share(&mut squares.clone().map(value).collect::<Vec<f32>>(), 0.5);
        Material { color: std::array::from_fn(|k| middle(&|s| s.color[k])), rough: middle(&|s| s.rough) }
    }
}

/// The value that this share of all values stays below.
fn share(v: &mut [f32], part: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let i = ((v.len() - 1) as f32 * part).round() as usize;
    *v.select_nth_unstable_by(i, f32::total_cmp).1
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A slope of light with a fine pattern, like skin or sky, `scale` times as large.
    fn scene(scale: f32, blemish: impl Fn(f32, f32) -> bool) -> Rgb16 {
        let side = (240.0 * scale) as u32;
        Rgb16::from_fn(side, side, |x, y| {
            let (u, v) = (x as f32 / scale, y as f32 / scale);
            let grain = if (x + y) % 2 == 0 { 150.0 } else { -150.0 };
            let base = 20000.0 + u * 80.0 + v * 40.0 + grain;
            if blemish(u, v) { Rgb([5000, 3000, 2000]) } else { Rgb([base as u16, (base * 0.8) as u16, (base * 0.7) as u16]) }
        })
    }

    fn worst(a: &Rgb16, b: &Rgb16) -> i32 {
        a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap()
    }

    fn dab(x: f32, y: f32, r: f32) -> Spot {
        Spot { points: vec![[x / 240.0, y / 240.0]], radius: r / 240.0, from: [0.0; 2] }
    }

    #[test]
    fn a_spot_disappears_at_any_size() {
        for scale in [1.0, 3.0] {
            let marked = scene(scale, |u, v| (u - 100.0).hypot(v - 120.0) < 7.0);
            let mut spot = dab(100.0, 120.0, 10.0);
            spot.from = find_source(&marked, &spot, &[]);
            assert!(spot.from != [0.0; 2]);
            let photo = SourceImage::new(marked, 1, 1);
            let clean = healed(photo, &[spot]);
            let off = worst(&clean.img, &scene(scale, |_, _| false));
            assert!(off < 700, "scale {scale}: off by {off} of 65535");
        }
    }

    #[test]
    fn a_stroke_covers_a_scratch() {
        let scratch = |u: f32, v: f32| (u - v).abs() < 3.0 && (40.0..200.0).contains(&u);
        let marked = scene(1.0, scratch);
        let mut spot = Spot { points: (0..=8).map(|i| [(38.0 + i as f32 * 20.5) / 240.0; 2]).collect(), radius: 6.0 / 240.0, from: [0.0; 2] };
        spot.from = find_source(&marked, &spot, &[]);
        let clean = healed(SourceImage::new(marked, 1, 1), &[spot]);
        let off = worst(&clean.img, &scene(1.0, |_, _| false));
        assert!(off < 1200, "off by {off} of 65535");
    }

    #[test]
    fn sources_avoid_other_spots_and_the_edge() {
        let marked = scene(1.0, |u, v| (u - 12.0).hypot(v - 12.0) < 6.0 || (u - 40.0).hypot(v - 12.0) < 8.0);
        let (corner, other) = (dab(12.0, 12.0, 8.0), dab(40.0, 12.0, 10.0));
        let from = find_source(&marked, &corner, std::slice::from_ref(&other));
        let at = (12.0 + from[0] * 240.0, 12.0 + from[1] * 240.0);
        assert!(at.0 > 8.0 && at.1 > 8.0 && (at.0 - 40.0).hypot(at.1 - 12.0) > 15.0, "{at:?}");
        let clean = healed(SourceImage::new(marked, 1, 1), &[Spot { from, ..corner }]);
        let expected = scene(1.0, |u, v| (u - 40.0).hypot(v - 12.0) < 8.0);
        assert!(worst(&clean.img, &expected) < 1200);
    }

    #[test]
    fn covers_come_from_the_same_material() {
        // Speckled stone below, smooth plaster above.
        let speckle = |x: u32, y: u32| ((x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(2_654_435_761) >> 20) as f32 / 4096.0;
        let img = Rgb16::from_fn(300, 300, |x, y| {
            let v = if y < 150 { 30000.0 } else { 26000.0 + 9000.0 * speckle(x, y) };
            Rgb(if (x as f32 - 150.0).hypot(y as f32 - 185.0) < 9.0 { [2000; 3] } else { [v as u16; 3] })
        });
        let spot = Spot { points: vec![[0.5, 185.0 / 300.0]], radius: 12.0 / 300.0, from: [0.0; 2] };
        let from = find_source(&img, &spot, &[]);
        assert!(185.0 + from[1] * 300.0 > 170.0, "{from:?} is up in the plaster");
    }

    #[test]
    fn nonsense_is_ignored() {
        let img = scene(1.0, |_, _| false);
        let photo = SourceImage::new(img.clone(), 1, 1);
        for s in [Spot::default(), Spot { radius: 0.1, ..Default::default() }, dab(10.0, 10.0, 5.0), Spot { points: vec![[f32::NAN, 0.5]], radius: 0.1, from: [0.1, 0.1] }, Spot { points: vec![[0.5, 0.5]], radius: 50.0, from: [0.1, 0.1] }] {
            assert_eq!(worst(&healed(photo.clone(), &[s]).img, &img), 0);
        }
    }
}
