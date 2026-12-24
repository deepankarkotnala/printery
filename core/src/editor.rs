//! The photo editor's view of one photo: any part of it at any size, with a histogram, and the
//! helpers that look at the picture themselves (auto, white balance dropper, spot sources).

use crate::color::{by_rows, light, luminance, Output, Rgb16};
use crate::develop::{self, detail_everywhere, from_scale, to_scale, Place, Recipe};
use crate::heal::{find_source, healed};
use crate::imaging::{encode_jpeg, jpeg_url, resize_region, SourceImage};
use crate::model::{Adjust, Spot};
use image::RgbImage;
use serde::{Deserialize, Serialize};

/// What the editor wants to see. Positions are fractions of the upright photo.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct View {
    /// The visible part: left, top, width, height.
    pub part: [f32; 4],
    /// Size of the picture to make, in pixels.
    pub size: [u32; 2],
    /// The part that gets printed, likewise: what the vignette is centred on.
    pub crop: [f32; 4],
    /// Printed width of the whole photo in mm, for sharpness and blur.
    pub mm: f32,
    #[serde(default)]
    pub show: Show,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    #[default]
    Photo,
    /// The photo without any edits.
    Before,
    /// Marks areas without any detail: red for bare white, blue for solid black.
    Limits,
    /// Fine structures only, white on black: dust and blemishes stand out.
    Structure,
}

/// How often each value from 0 to 255 occurs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Histogram {
    pub red: Vec<u32>,
    pub green: Vec<u32>,
    pub blue: Vec<u32>,
    /// Shares of the picture without any detail.
    pub white: f32,
    pub black: f32,
}

pub struct Editor {
    pub path: String,
    photo: SourceImage,
    /// A smaller one is enough to judge by.
    judge: Option<Rgb16>,
    clean: Option<(Vec<Spot>, SourceImage)>,
    /// The last view before any edits, since most changes don't affect it.
    ready: Option<(Key, Rgb16)>,
    small: Option<(Key, Rgb16)>,
}

/// Which pixels: part, size, and whether spots are removed.
type Key = ([f32; 4], [u32; 2], bool);

/// Longest side for the histogram, and for looking at the photo as a whole.
const GLANCE: f32 = 360.0;
const JUDGE: u32 = 1600;

impl Editor {
    pub fn new(path: &str, photo: SourceImage) -> Self {
        Editor { path: path.into(), photo, judge: None, clean: None, ready: None, small: None }
    }

    /// Swaps the quick first version for the full-size photo.
    pub fn sharpen(&mut self, photo: SourceImage) {
        *self = Editor::new(&self.path, photo);
    }

    /// Whether every pixel of the file is here.
    pub fn is_full_size(&self) -> bool {
        self.photo.img.width() == self.photo.orig_w
    }

    pub fn show(&mut self, a: &Adjust, view: &View, output: &Output) -> Result<(String, Histogram), String> {
        let [w, h] = view.size.map(|v| v.clamp(1, 6000));
        let before = view.show == Show::Before;
        if !before {
            self.remove_spots(&a.spots);
        }
        let aspect = self.photo.img.width() as f32 / self.photo.img.height() as f32;
        let source = match &self.clean {
            Some((_, clean)) if !before => clean,
            _ => &self.photo,
        };
        let recipe = if before { None } else { Recipe::new(a) };
        let maps = recipe.as_ref().and_then(|r| r.maps(source));
        let edited = |ready: &Rgb16, part: [f32; 4]| {
            let (w, h) = ready.dimensions();
            let step = (part[2] / w as f32, part[3] / h as f32);
            let mut px = ready.clone();
            let Some(recipe) = &recipe else { return px };
            by_rows(&mut px, w as usize * 3, 32, |first, lines| {
                let top = part[1] + first as f32 * step.1;
                let [cx, cy, cw, ch] = view.crop.map(|v| if v.is_finite() { v } else { 0.0 });
                let (cw, ch) = (cw.max(0.01), ch.max(0.01));
                let place = Place {
                    photo: [(part[0], top), (step.0, 0.0), (0.0, step.1)],
                    frame: [((part[0] - cx) / cw, (top - cy) / ch), (step.0 / cw, step.1 / ch)],
                    aspect,
                };
                recipe.develop_lines(lines, w as usize, maps, &place);
            });
            px
        };

        let ready = cached(&mut self.ready, (view.part, [w, h], before), source);
        let mut px = edited(ready, view.part);
        if !before {
            px = detail_everywhere(px, a, w as f32 / (view.part[2] * view.mm).max(1.0));
        }
        if view.show == Show::Structure {
            px = develop::structure(&px, 0.0035 * w as f32 / view.part[2] / aspect.min(1.0));
        }
        let mut image = output.finish(&px, 0.0);
        if view.show == Show::Limits {
            mark_limits(&mut image);
        }

        let (cw, ch) = (view.crop[2] * aspect, view.crop[3]);
        let k = GLANCE / cw.max(ch).max(0.01);
        let size = [(cw * k) as u32, (ch * k) as u32].map(|v| v.max(1));
        let small = cached(&mut self.small, (view.crop, size, before), source);
        let histogram = count(&output.finish(&edited(small, view.crop), 0.0));

        let jpeg = encode_jpeg(&image, 92, Some(output.space()))?;
        Ok((jpeg_url(&jpeg), histogram))
    }

    fn remove_spots(&mut self, spots: &[Spot]) {
        if self.clean.as_ref().map_or(&[][..], |(done, _)| done) == spots {
            return;
        }
        // Adding one is the usual case, and doesn't mean starting over.
        let clean = match self.clean.take() {
            Some((done, clean)) if spots.starts_with(&done) => healed(clean, &spots[done.len()..]),
            _ => healed(self.photo.clone(), spots),
        };
        (self.ready, self.small) = (None, None);
        self.clean = (!spots.is_empty()).then(|| (spots.to_vec(), clean));
    }

    /// The photo as it came, small enough to look at as a whole.
    fn judge(&mut self) -> &Rgb16 {
        let img = &self.photo.img;
        self.judge.get_or_insert_with(|| {
            let k = JUDGE as f64 / img.width().max(img.height()) as f64;
            if k >= 1.0 {
                return (**img).clone();
            }
            let side = |v: u32| ((v as f64 * k).round() as u32).max(1);
            resize_region(img, (0.0, 0.0, img.width() as f64, img.height() as f64), side(img.width()), side(img.height()), true)
        })
    }

    /// Where to take the cover for a new spot from.
    pub fn cover(&mut self, spot: &Spot, others: &[Spot]) -> [f32; 2] {
        find_source(self.judge(), spot, others)
    }

    /// Temperature and tint that make the place at (x, y) a neutral grey.
    pub fn neutralise(&mut self, x: f32, y: f32) -> (f32, f32) {
        let img = self.judge();
        let (w, h) = (img.width() as i32, img.height() as i32);
        let (cx, cy, r) = ((x * w as f32) as i32, (y * h as f32) as i32, w.max(h) / 300 + 1);
        let mut sum = [0.0f32; 3];
        for y in cy - r..=cy + r {
            for x in cx - r..=cx + r {
                let p = light(&img.get_pixel(x.clamp(0, w - 1) as u32, y.clamp(0, h - 1) as u32).0);
                (0..3).for_each(|k| sum[k] += p[k]);
            }
        }
        develop::neutralise(sum.map(|v| v / ((2 * r + 1) * (2 * r + 1)) as f32))
    }

    /// A good starting point for light and contrast. Leaves everything else as it is.
    pub fn auto(&mut self, a: &Adjust) -> Adjust {
        let img = self.judge();
        let mut levels: Vec<f32> = img.as_raw().chunks(3).step_by(7).map(|p| to_scale(luminance(light(p)))).collect();
        levels.sort_unstable_by(f32::total_cmp);
        let at = |share: f32| levels[((levels.len() - 1) as f32 * share) as usize];
        let share = |from: f32, to: f32| (levels.partition_point(|v| *v < to) - levels.partition_point(|v| *v < from)) as f32 / levels.len() as f32;

        // Towards a medium grey in the middle, but only part of the way: night is dark, snow bright.
        let exposure = ((from_scale(0.47) / from_scale(at(0.5)).max(1e-3)).log2() * 0.55).clamp(-1.2, 1.4);
        let after = |v: f32| to_scale(develop::roll_off(from_scale(v) * exposure.exp2(), exposure));
        // The inverse of what whites and blacks do in the tone curve.
        let (low, high) = (after(at(0.003)), after(at(0.997)));
        let whites = ((0.985 - high) / (0.14 * ((high - 0.4) / 0.6).max(0.35).powi(2))).clamp(-0.3, 0.6);
        let blacks = ((0.02 - low) / (0.12 * (1.0 - low).powi(5)).max(0.01)).clamp(-0.6, 0.2);
        let round = |v: f32, to: f32| (v / to).round() * to;
        Adjust {
            exposure: round(exposure, 0.05),
            contrast: 8.0,
            highlights: -round((share(0.86, 2.0) * 260.0).min(65.0), 1.0),
            shadows: round((share(-1.0, 0.22) * 110.0).min(50.0), 1.0),
            whites: round(whites * 100.0, 1.0),
            blacks: round(blacks * 100.0, 1.0),
            vibrance: 12.0,
            ..a.clone()
        }
    }
}

fn cached<'a>(slot: &'a mut Option<(Key, Rgb16)>, key: Key, source: &SourceImage) -> &'a Rgb16 {
    if slot.as_ref().is_none_or(|(k, _)| *k != key) {
        let ([x, y, w, h], size, _) = key;
        let (iw, ih) = (source.img.width() as f64, source.img.height() as f64);
        let crop = (x as f64 * iw, y as f64 * ih, w as f64 * iw, h as f64 * ih);
        *slot = Some((key, view_of(source, crop, size)));
    }
    &slot.as_ref().expect("just filled").1
}

/// Resizes in slices, on all cores.
fn view_of(source: &SourceImage, (x, y, w, h): (f64, f64, f64, f64), [pw, ph]: [u32; 2]) -> Rgb16 {
    let mut out = Rgb16::new(pw, ph);
    let stride = pw as usize * 3;
    by_rows(&mut out, stride, 128, |first, lines| {
        let rows = (lines.len() / stride) as u32;
        let step = h / ph as f64;
        let part = resize_region(&source.img, (x, y + first as f64 * step, w, rows as f64 * step), pw, rows, true);
        lines.copy_from_slice(part.as_raw());
    });
    out
}

fn is_white(p: &[u8]) -> bool {
    p.iter().all(|v| *v >= 253)
}

fn is_black(p: &[u8]) -> bool {
    p.iter().all(|v| *v <= 2)
}

fn mark_limits(img: &mut RgbImage) {
    for p in img.pixels_mut() {
        if is_white(&p.0) {
            p.0 = [255, 59, 48];
        } else if is_black(&p.0) {
            p.0 = [48, 110, 255];
        }
    }
}

fn count(img: &RgbImage) -> Histogram {
    let mut bins = [vec![0; 256], vec![0; 256], vec![0; 256]];
    let (mut white, mut black) = (0, 0);
    for p in img.pixels() {
        (0..3).for_each(|k| bins[k][p[k] as usize] += 1);
        white += is_white(&p.0) as u32;
        black += is_black(&p.0) as u32;
    }
    let n = (img.width() * img.height()).max(1) as f32;
    let [red, green, blue] = bins;
    Histogram { red, green, blue, white: white as f32 / n, black: black as f32 / n }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{from_srgb, store, Space};
    use image::Rgb;

    const SCREEN: Output = Output::Space(Space::DisplayP3);

    fn photo() -> SourceImage {
        // Dark on the left, bright on the right, with a warm cast and a speck.
        let img = Rgb16::from_fn(600, 400, |x, y| {
            let v = 0.02 + 0.5 * (x as f32 / 600.0).powi(2);
            let speck = (x as f32 - 300.0).hypot(y as f32 - 200.0) < 6.0;
            Rgb(store(if speck { [0.0; 3] } else { [v * 1.1, v, v * 0.8] }))
        });
        SourceImage::new(img, 600, 400)
    }

    fn view(part: [f32; 4], size: [u32; 2], show: Show) -> View {
        View { part, size, crop: [0.0, 0.0, 1.0, 1.0], mm: 150.0, show }
    }

    fn picture(url: &str) -> RgbImage {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(url.split_once(',').unwrap().1).unwrap();
        image::load_from_memory(&bytes).unwrap().into_rgb8()
    }

    #[test]
    fn shows_any_part_with_its_edits() {
        let mut e = Editor::new("a", photo());
        assert!(e.is_full_size());
        let a = Adjust { exposure: 1.0, vignette: -60.0, shadows: 40.0, ..Default::default() };
        let (all, _) = e.show(&a, &view([0.0, 0.0, 1.0, 1.0], [600, 400], Show::Photo), &SCREEN).unwrap();
        let (part, _) = e.show(&a, &view([0.5, 0.25, 0.25, 0.25], [150, 100], Show::Photo), &SCREEN).unwrap();
        let (all, part) = (picture(&all), picture(&part));
        assert_eq!(part.dimensions(), (150, 100));
        for (x, y) in [(40, 50), (75, 10), (120, 90)] {
            let (p, q) = (part.get_pixel(x, y), all.get_pixel(300 + x, 100 + y));
            assert!((0..3).all(|k| p[k].abs_diff(q[k]) <= 5), "{x} {y}: {p:?} {q:?}");
        }
        let (before, _) = e.show(&a, &view([0.0, 0.0, 1.0, 1.0], [600, 400], Show::Before), &SCREEN).unwrap();
        assert!(picture(&before).get_pixel(400, 200)[1] + 30 < all.get_pixel(400, 200)[1]);
    }

    #[test]
    fn spots_come_and_go() {
        let mut e = Editor::new("a", photo());
        let v = view([0.0, 0.0, 1.0, 1.0], [600, 400], Show::Photo);
        let mut centre = |spots: &[Spot]| picture(&e.show(&Adjust { spots: spots.to_vec(), ..Default::default() }, &v, &SCREEN).unwrap().0).get_pixel(300, 200)[1];
        let mut spot = Spot { points: vec![[0.5, 0.5]], radius: 0.018, ..Default::default() };
        spot.from = Editor::new("a", photo()).cover(&spot, &[]);
        assert!(centre(&[]) < 20);
        assert!(centre(std::slice::from_ref(&spot)) > 80);
        assert!(centre(&[]) < 20, "taking it back brings the speck back");
    }

    #[test]
    fn histogram_and_marks_show_what_has_no_detail() {
        let mut e = Editor::new("a", photo());
        let a = Adjust { exposure: -2.0, blacks: -100.0, contrast: 100.0, ..Default::default() };
        let v = view([0.0, 0.0, 1.0, 1.0], [300, 200], Show::Limits);
        let (marked, h) = e.show(&a, &v, &SCREEN).unwrap();
        assert_eq!(h.green.iter().sum::<u32>(), h.red.iter().sum::<u32>());
        assert!(h.black > 0.05, "{}", h.black);
        let p = *picture(&marked).get_pixel(3, 100);
        assert!(p[2] > 200 && p[0] < 90, "solid black is marked blue: {p:?}");
    }

    #[test]
    fn dropper_and_auto() {
        let mut e = Editor::new("a", photo());
        let (temperature, tint) = e.neutralise(0.8, 0.5);
        assert!(temperature < -10.0, "takes the warm cast away: {temperature} {tint}");
        let a = Adjust { temperature, tint, ..Default::default() };
        let shown = picture(&e.show(&a, &view([0.0, 0.0, 1.0, 1.0], [300, 200], Show::Photo), &SCREEN).unwrap().0);
        let p = shown.get_pixel(240, 100);
        assert!(p[0].abs_diff(p[2]) <= 3 && p[0].abs_diff(p[1]) <= 3, "{p:?}");
        // A dark photo gets brighter; what isn't about light stays.
        let auto = e.auto(&a);
        assert!(auto.exposure > 0.1 && auto.temperature == temperature, "{auto:?}");
        let bright = SourceImage::new(Rgb16::from_fn(100, 100, |x, _| Rgb(store(from_srgb([(150 + x) as u8; 3])))), 100, 100);
        assert!(Editor::new("b", bright).auto(&Adjust::default()).exposure < 0.0);
    }

    #[test]
    fn structure_view_shows_specks() {
        let mut e = Editor::new("a", photo());
        let shown = picture(&e.show(&Adjust::default(), &view([0.0, 0.0, 1.0, 1.0], [600, 400], Show::Structure), &SCREEN).unwrap().0);
        assert!(shown.get_pixel(306, 200)[0] > 150 && shown.get_pixel(450, 100)[0] < 40, "its outline, and nothing else");
    }
}
