//! Loading photos (orientation + colour management), resizing, adjustments, encoding.

use crate::model::Adjust;
use base64::Engine;
use fast_image_resize as fr;
use image::{imageops, DynamicImage, ImageDecoder, ImageReader, RgbImage};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "bmp", "gif",
];

pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// A decoded photo plus the size of the original file (for resolution warnings).
#[derive(Clone)]
pub struct SourceImage {
    pub img: Arc<RgbImage>,
    pub orig_w: u32,
    pub orig_h: u32,
}

/// Decodes a photo upright, in sRGB, flattened onto white.
/// `max_edge` downsizes on the way (used for previews).
pub fn load(path: &Path, max_edge: Option<u32>) -> Result<SourceImage, String> {
    let (img, icc) = match decode(path) {
        Ok(v) => v,
        Err(e) => convert_with_sips(path).ok_or(e)?,
    };
    let (orig_w, orig_h) = (img.width(), img.height());
    let mut rgb = flatten(img);
    if let Some(max) = max_edge {
        let (w, h) = rgb.dimensions();
        let long = w.max(h);
        if long > max {
            let s = max as f64 / long as f64;
            let (nw, nh) = (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1));
            rgb = resize_region(&rgb, (0.0, 0.0, w as f64, h as f64), nw, nh, true);
        }
    }
    if let Some(icc) = icc {
        to_srgb(&mut rgb, &icc);
    }
    Ok(SourceImage { img: Arc::new(rgb), orig_w, orig_h })
}

fn decode(path: &Path) -> Result<(DynamicImage, Option<Vec<u8>>), String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", file_name(path));
    let reader = ImageReader::open(path)
        .map_err(|e| fail(&e))?
        .with_guessed_format()
        .map_err(|e| fail(&e))?;
    let mut decoder = reader.into_decoder().map_err(|e| fail(&e))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| fail(&e))?;
    img.apply_orientation(orientation);
    // Grey/CMYK profiles can't describe the RGB pixels we hand on.
    let icc = icc.filter(|_| img.color().has_color());
    Ok((img, icc))
}

/// Formats the image crate can't read (HEIC from iPhones, RAW, ...) go through macOS `sips`.
#[cfg(target_os = "macos")]
fn convert_with_sips(path: &Path) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    let out = std::env::temp_dir().join(format!("lustre-sips-{:016x}.png", h.finish()));
    let ok = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "png"])
        .arg(path)
        .arg("--out")
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let result = if ok { decode(&out).ok() } else { None };
    let _ = std::fs::remove_file(&out);
    result
}

#[cfg(not(target_os = "macos"))]
fn convert_with_sips(_path: &Path) -> Option<(DynamicImage, Option<Vec<u8>>)> {
    None
}

/// Composites transparency onto white paper instead of dropping it.
fn flatten(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as u32;
        for k in 0..3 {
            o[k] = ((p[k] as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    out
}

/// Converts pixels tagged with an embedded profile (e.g. Display P3) to sRGB.
fn to_srgb(img: &mut RgbImage, icc: &[u8]) {
    let Some(src) = qcms::Profile::new_from_slice(icc, false) else { return };
    if src.is_sRGB() {
        return;
    }
    let mut dst = qcms::Profile::new_sRGB();
    dst.precache_output_transform();
    if let Some(t) = qcms::Transform::new(&src, &dst, qcms::DataType::RGB8, qcms::Intent::Perceptual) {
        t.apply(img);
    }
}

/// Resamples the sub-rectangle `crop = (x, y, w, h)` (fractional pixels) of `src` to `dw × dh`.
pub fn resize_region(src: &RgbImage, crop: (f64, f64, f64, f64), dw: u32, dh: u32, hq: bool) -> RgbImage {
    let (dw, dh) = (dw.max(1), dh.max(1));
    let (sw, sh) = (src.width() as f64, src.height() as f64);
    let x = crop.0.clamp(0.0, sw - 1.0);
    let y = crop.1.clamp(0.0, sh - 1.0);
    let w = crop.2.clamp(1.0, sw - x);
    let h = crop.3.clamp(1.0, sh - y);
    let filter = if hq { fr::FilterType::Lanczos3 } else { fr::FilterType::Bilinear };
    let view = fr::images::ImageRef::new(src.width(), src.height(), src.as_raw(), fr::PixelType::U8x3)
        .expect("RgbImage buffer always matches its dimensions");
    let mut dst = fr::images::Image::new(dw, dh, fr::PixelType::U8x3);
    let opts = fr::ResizeOptions::new()
        .resize_alg(fr::ResizeAlg::Convolution(filter))
        .crop(x, y, w, h);
    fr::Resizer::new()
        .resize(&view, &mut dst, &opts)
        .expect("source and destination are both U8x3");
    RgbImage::from_raw(dw, dh, dst.into_vec()).expect("buffer sized for dw × dh")
}

/// Sharpness and blur, in place. They're defined on paper (as millimetres), so the preview
/// and the print look alike whatever their resolution.
pub fn apply_detail(img: &mut RgbImage, a: &Adjust, px_per_mm: f32) {
    if a.sharpness > 0.0 {
        // Unsharp mask: push every pixel away from its slightly blurred surroundings.
        let soft = soften(img, (SHARPEN_MM * px_per_mm).max(0.6));
        let amount = a.sharpness.min(100.0) / 100.0 * 1.5;
        for (p, s) in img.pixels_mut().zip(soft.pixels()) {
            for k in 0..3 {
                let v = p[k] as f32;
                p[k] = (v + (v - s[k] as f32) * amount).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let sigma = blur_mm(a) * px_per_mm;
    if sigma > 0.1 {
        *img = soften(img, sigma);
    }
}

/// Gaussian blur; the fast approximation works in whole pixels, so it's too coarse for small radii.
fn soften(img: &RgbImage, sigma: f32) -> RgbImage {
    if sigma < 2.0 {
        imageops::blur(img, sigma)
    } else {
        imageops::fast_blur(img, sigma)
    }
}

/// Radius of the sharpening halo: about what the eye resolves on a print.
const SHARPEN_MM: f32 = 0.12;

pub fn blur_mm(a: &Adjust) -> f32 {
    a.blur.clamp(0.0, 100.0) / 100.0 * 2.0
}

/// Brightness, contrast, saturation, black & white and sepia, in place.
pub fn apply_adjust(img: &mut RgbImage, a: &Adjust) {
    if a.keeps_colors() {
        return;
    }
    let contrast = ((100.0 + a.contrast.clamp(-100.0, 100.0)) / 100.0).powi(2);
    let brightness = a.brightness.clamp(-100.0, 100.0) * 1.0;
    let lut: Vec<u8> = (0..256)
        .map(|v| ((v as f32 - 128.0) * contrast + 128.0 + brightness).round().clamp(0.0, 255.0) as u8)
        .collect();
    let sat = if a.grayscale { 0.0 } else { 1.0 + a.saturation.clamp(-100.0, 100.0) / 100.0 };
    for p in img.pixels_mut() {
        let (r, g, b) = (lut[p[0] as usize] as f32, lut[p[1] as usize] as f32, lut[p[2] as usize] as f32);
        if a.sepia {
            let tone = |m: [f32; 3]| (r * m[0] + g * m[1] + b * m[2]).round().min(255.0) as u8;
            *p = image::Rgb([tone([0.393, 0.769, 0.189]), tone([0.349, 0.686, 0.168]), tone([0.272, 0.534, 0.131])]);
            continue;
        }
        if sat == 1.0 {
            *p = image::Rgb([r as u8, g as u8, b as u8]);
            continue;
        }
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let mix = |c: f32| (l + (c - l) * sat).round().clamp(0.0, 255.0) as u8;
        *p = image::Rgb([mix(r), mix(g), mix(b)]);
    }
}

/// JPEG bytes. `full_chroma` keeps 4:4:4 sampling (sharp text/edges for print).
pub fn encode_jpeg(img: &RgbImage, quality: u8, full_chroma: bool) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let (w16, h16) = (u16::try_from(w), u16::try_from(h));
    let (Ok(w16), Ok(h16)) = (w16, h16) else {
        return Err(format!("Page too large to encode ({w} × {h} px)"));
    };
    let mut out = Vec::with_capacity((w * h / 4) as usize);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    if full_chroma {
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    }
    enc.encode(img.as_raw(), w16, h16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("JPEG encoding failed: {e}"))?;
    Ok(out)
}

pub fn jpeg_data_url(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
}

/// Small JPEG thumbnail as a data URL, for the library strip.
pub fn thumbnail(img: &RgbImage, edge: u32) -> Result<String, String> {
    let (w, h) = img.dimensions();
    let s = edge as f64 / w.max(h) as f64;
    let (tw, th) = if s < 1.0 {
        (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
    } else {
        (w, h)
    };
    let small = resize_region(img, (0.0, 0.0, w as f64, h as f64), tw, th, false);
    Ok(jpeg_data_url(&encode_jpeg(&small, 80, false)?))
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// Small LRU of downsized photos so previews redraw instantly.
pub struct ProxyCache {
    cap: usize,
    max_edge: u32,
    tick: u64,
    map: HashMap<String, (SourceImage, u64)>,
}

impl ProxyCache {
    pub fn new(cap: usize, max_edge: u32) -> Self {
        ProxyCache { cap, max_edge, tick: 0, map: HashMap::new() }
    }

    pub fn max_edge(&self) -> u32 {
        self.max_edge
    }

    pub fn get(&mut self, path: &str) -> Option<SourceImage> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(path).map(|(img, t)| {
            *t = tick;
            img.clone()
        })
    }

    pub fn insert(&mut self, path: &str, img: SourceImage) {
        self.tick += 1;
        self.map.insert(path.to_string(), (img, self.tick));
        while self.map.len() > self.cap {
            let oldest = self.map.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.map.remove(&k),
                None => break,
            };
        }
    }

    pub fn remove(&mut self, path: &str) {
        self.map.remove(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjust_identity_and_grayscale() {
        let mut img = RgbImage::from_pixel(2, 2, image::Rgb([200, 100, 50]));
        apply_adjust(&mut img, &Adjust::default());
        assert_eq!(img.get_pixel(0, 0).0, [200, 100, 50]);
        apply_adjust(&mut img, &Adjust { grayscale: true, ..Default::default() });
        let p = img.get_pixel(0, 0).0;
        assert!(p[0] == p[1] && p[1] == p[2]);
        apply_adjust(&mut img, &Adjust { sepia: true, ..Default::default() });
        let p = img.get_pixel(0, 0).0;
        assert!(p[0] > p[1] && p[1] > p[2], "brown: {p:?}");
    }

    #[test]
    fn detail_changes_edges_and_leaves_flat_areas_alone() {
        let edge = RgbImage::from_fn(80, 20, |x, _| image::Rgb(if x < 40 { [80; 3] } else { [180; 3] }));
        let run = |a: Adjust, px_per_mm: f32| {
            let mut img = edge.clone();
            apply_detail(&mut img, &a, px_per_mm);
            move |x: u32| img.get_pixel(x, 10)[0]
        };
        let sharp = run(Adjust { sharpness: 80.0, ..Default::default() }, 28.0);
        assert!(sharp(39) < 70 && sharp(40) > 190, "steeper edge: {} {}", sharp(39), sharp(40));
        assert_eq!((sharp(5), sharp(75)), (80, 180));
        // 100 % is a 2 mm radius on paper: at 3 px/mm that reaches about 6 px to each side.
        let soft = run(Adjust { blur: 100.0, ..Default::default() }, 3.0);
        assert!((85..125).contains(&soft(35)) && (135..175).contains(&soft(44)), "{} {}", soft(35), soft(44));
        assert_eq!((soft(5), soft(75)), (80, 180));
        assert_eq!(run(Adjust::default(), 28.0)(39), 80);
    }

    #[test]
    fn resize_crop_keeps_region() {
        // Left half red, right half blue: cropping the right half must give blue only.
        let img = RgbImage::from_fn(100, 50, |x, _| if x < 50 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) });
        let out = resize_region(&img, (55.0, 0.0, 45.0, 50.0), 20, 20, true);
        assert!(out.pixels().all(|p| p[2] > 200 && p[0] < 50));
    }

    #[test]
    fn lru_evicts_oldest() {
        let mk = || SourceImage { img: Arc::new(RgbImage::new(1, 1)), orig_w: 1, orig_h: 1 };
        let mut c = ProxyCache::new(2, 100);
        c.insert("a", mk());
        c.insert("b", mk());
        assert!(c.get("a").is_some());
        c.insert("c", mk());
        assert!(c.get("b").is_none());
        assert!(c.get("a").is_some() && c.get("c").is_some());
    }

    #[test]
    fn png_alpha_flattens_to_white() {
        let dir = std::env::temp_dir().join("lustre-test-alpha.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0])).save(&dir).unwrap();
        let s = load(&dir, None).unwrap();
        assert_eq!(s.img.get_pixel(1, 1).0, [255, 255, 255]);
        let _ = std::fs::remove_file(dir);
    }
}
