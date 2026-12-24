//! Loading photos (orientation, colour profiles), resizing, encoding.

use crate::color::{self, Meaning, Output, Rgb16, Space};
use crate::develop::Maps;
use base64::Engine;
use fast_image_resize as fr;
use image::{metadata::Orientation, DynamicImage, ImageDecoder, ImageReader, RgbImage};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

const PICTURES: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "bmp", "gif"];
/// Camera originals, which macOS develops.
const RAW: &[&str] = &[
    "dng", "arw", "sr2", "srf", "nef", "nrw", "cr2", "cr3", "crw", "raf", "orf", "rw2", "rwl", "pef", "srw", "3fr", "fff", "iiq", "erf", "mrw",
    "dcr", "kdc", "mos",
];

/// The kinds of files that can be opened, by their extensions.
pub fn extensions() -> Vec<&'static str> {
    [PICTURES, RAW].concat()
}

fn has_extension(p: &Path, list: &[&str]) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub fn is_picture(p: &Path) -> bool {
    has_extension(p, PICTURES)
}

/// By its name or, for DNG files that go by another one, by what's inside.
pub fn is_raw(p: &Path) -> bool {
    const DNG_VERSION: u32 = 50706;
    has_extension(p, RAW) || tiff_tag(p, DNG_VERSION).is_some()
}

/// A photo ready for editing and printing, plus the size of the original file (for resolution
/// warnings).
#[derive(Clone)]
pub struct SourceImage {
    pub img: Arc<Rgb16>,
    pub orig_w: u32,
    pub orig_h: u32,
    maps: Arc<OnceLock<Maps>>,
}

impl SourceImage {
    pub fn new(img: Rgb16, orig_w: u32, orig_h: u32) -> Self {
        SourceImage { img: Arc::new(img), orig_w, orig_h, maps: Arc::default() }
    }

    /// What some edits need to know about the photo as a whole; worked out once.
    pub fn maps(&self) -> &Maps {
        self.maps.get_or_init(|| Maps::new(&self.img))
    }
}

/// Decodes a photo, upright and on white. `max_edge` makes it smaller on the way (for previews).
pub fn load(path: &Path, max_edge: Option<u32>) -> Result<SourceImage, String> {
    if matches!(path.try_exists(), Ok(false)) {
        return Err(format!("{} can’t be found. It was moved or renamed, or its disk isn’t connected.", file_name(path)));
    }
    let d = if is_raw(path) {
        // Read as an ordinary picture, all there is in one is a tiny preview.
        convert_with_sips(path).ok_or_else(|| format!("{}: macOS can’t open RAW files from this camera", file_name(path)))?
    } else {
        match decode(path) {
            Ok(d) => d,
            Err(e) => convert_with_sips(path).ok_or(e)?,
        }
    };
    let (w, h) = (d.img.width(), d.img.height());
    let long = w.max(h) as f32;
    // Averaging whole blocks is quick and leaves less to do for the careful part.
    let shrink = max_edge.map_or(1, |max| (long / (max as f32 * 1.3)) as u32);
    let meaning = match &d.icc {
        Some(icc) => Meaning::Icc(icc),
        None if d.adobe_rgb => Meaning::AdobeRgb,
        None => Meaning::Srgb,
    };
    let mut img = color::to_working(&d.img, meaning, shrink);
    drop(d);
    if let Some(max) = max_edge {
        let (w, h) = img.dimensions();
        let s = max as f64 / w.max(h) as f64;
        if s < 1.0 {
            let side = |v: u32| ((v as f64 * s).round() as u32).max(1);
            img = resize_region(&img, (0.0, 0.0, w as f64, h as f64), side(w), side(h), true);
        }
    }
    Ok(SourceImage::new(img, w, h))
}

struct Decoded {
    img: DynamicImage,
    icc: Option<Vec<u8>>,
    /// Cameras set to Adobe RGB only leave a note instead of a profile.
    adobe_rgb: bool,
}

fn decode(path: &Path) -> Result<Decoded, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", file_name(path));
    let reader = ImageReader::open(path)
        .map_err(|e| fail(&e))?
        .with_guessed_format()
        .map_err(|e| fail(&e))?;
    let mut decoder = reader.into_decoder().map_err(|e| fail(&e))?;
    let orientation = tiff_orientation(path).or_else(|| decoder.orientation().ok()).unwrap_or(Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten();
    let notes = decoder.exif_metadata().ok().flatten().unwrap_or_default();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| fail(&e))?;
    img.apply_orientation(orientation);
    Ok(Decoded { img, icc, adobe_rgb: notes.windows(4).any(|w| w == b"R03\0") })
}

/// Which way up a TIFF file is, which the image crate doesn't say.
fn tiff_orientation(path: &Path) -> Option<Orientation> {
    const ORIENTATION: u32 = 274;
    tiff_tag(path, ORIENTATION).and_then(|v| Orientation::from_exif(v as u8))
}

/// A number from the notes at the start of a TIFF file, which most RAW files are too.
fn tiff_tag(path: &Path, tag: u32) -> Option<u32> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0; 8];
    file.read_exact(&mut head).ok()?;
    let little = match &head[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let number = |b: &[u8]| {
        let digit = |sum: u32, v: &u8| sum << 8 | *v as u32;
        if little { b.iter().rev().fold(0, digit) } else { b.iter().fold(0, digit) }
    };
    file.seek(SeekFrom::Start(number(&head[4..]) as u64)).ok()?;
    let mut count = [0; 2];
    file.read_exact(&mut count).ok()?;
    let mut entries = vec![0; number(&count) as usize * 12];
    file.read_exact(&mut entries).ok()?;
    let entry = entries.chunks(12).find(|e| number(&e[..2]) == tag)?;
    Some(number(&entry[8..10]))
}

/// What the image crate can't read (HEIC from iPhones, RAW, ...) goes through macOS `sips`.
#[cfg(target_os = "macos")]
fn convert_with_sips(path: &Path) -> Option<Decoded> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = format!("printery-sips-{}-{}.tiff", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let out = std::env::temp_dir().join(name);
    let ok = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "tiff"]) // uncompressed, so it only takes a moment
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
fn convert_with_sips(_path: &Path) -> Option<Decoded> {
    None
}

/// Resamples the sub-rectangle `crop = (x, y, w, h)` (fractional pixels) of `src` to `dw × dh`.
pub fn resize_region(src: &Rgb16, crop: (f64, f64, f64, f64), dw: u32, dh: u32, hq: bool) -> Rgb16 {
    let (dw, dh) = (dw.max(1), dh.max(1));
    let (sw, sh) = (src.width() as f64, src.height() as f64);
    let x = crop.0.clamp(0.0, sw - 1.0);
    let y = crop.1.clamp(0.0, sh - 1.0);
    let w = crop.2.clamp(1.0, sw - x);
    let h = crop.3.clamp(1.0, sh - y);
    let filter = if hq { fr::FilterType::Lanczos3 } else { fr::FilterType::Bilinear };
    let view = fr::images::ImageRef::new(src.width(), src.height(), bytemuck::cast_slice(src.as_raw()), fr::PixelType::U16x3)
        .expect("the buffer always matches its dimensions");
    let mut dst = fr::images::Image::new(dw, dh, fr::PixelType::U16x3);
    let opts = fr::ResizeOptions::new()
        .resize_alg(fr::ResizeAlg::Convolution(filter))
        .crop(x, y, w, h);
    fr::Resizer::new()
        .resize(&view, &mut dst, &opts)
        .expect("source and destination have the same kind of pixels");
    Rgb16::from_raw(dw, dh, bytemuck::pod_collect_to_vec(dst.buffer())).expect("buffer sized for dw × dh")
}

/// JPEG bytes with full colour resolution. `space` says what the numbers mean.
pub fn encode_jpeg(img: &RgbImage, quality: u8, space: Option<Space>) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let (w16, h16) = (u16::try_from(w), u16::try_from(h));
    let (Ok(w16), Ok(h16)) = (w16, h16) else {
        return Err(format!("Page too large to encode ({w} × {h} px)"));
    };
    let mut out = Vec::with_capacity((w * h / 4) as usize);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    if let Some(space) = space {
        enc.add_icc_profile(space.icc()).map_err(|e| format!("JPEG encoding failed: {e}"))?;
    }
    enc.encode(img.as_raw(), w16, h16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("JPEG encoding failed: {e}"))?;
    Ok(out)
}

/// A picture for the screen, as a data URL. `output` decides which colours it shows.
pub fn data_url(img: &Rgb16, output: &Output, quality: u8) -> Result<String, String> {
    Ok(jpeg_url(&encode_jpeg(&output.finish(img, 0.0), quality, Some(output.space()))?))
}

pub fn jpeg_url(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
}

/// Small picture for the library strip.
pub fn thumbnail(img: &Rgb16, edge: u32) -> Result<String, String> {
    let (w, h) = img.dimensions();
    let s = (edge as f64 / w.max(h) as f64).min(1.0);
    let side = |v: u32| ((v as f64 * s).round() as u32).max(1);
    let small = resize_region(img, (0.0, 0.0, w as f64, h as f64), side(w), side(h), false);
    data_url(&small, &Output::Space(Space::DisplayP3), 82)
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
    fn resize_crop_keeps_region() {
        // Left half dark, right half bright: cropping the right half must give bright only.
        let img = Rgb16::from_fn(100, 50, |x, _| image::Rgb([if x < 50 { 2000 } else { 60000 }; 3]));
        let out = resize_region(&img, (55.0, 0.0, 45.0, 50.0), 20, 20, true);
        assert!(out.pixels().all(|p| p[2] > 59000));
    }

    #[test]
    fn pieces_fit_together_without_a_seam() {
        let img = Rgb16::from_fn(200, 200, |x, y| image::Rgb([((x * 31 + y * 57) % 251 * 260) as u16; 3]));
        let whole = resize_region(&img, (0.0, 0.0, 200.0, 200.0), 317, 317, true);
        let part = resize_region(&img, (0.0, 100.0 * 200.0 / 317.0, 200.0, 50.0 * 200.0 / 317.0), 317, 50, true);
        let worst = (0..50u32).flat_map(|y| (0..317u32).map(move |x| (x, y))).map(|(x, y)| (part.get_pixel(x, y)[0] as i32 - whole.get_pixel(x, y + 100)[0] as i32).abs()).max();
        assert!(worst < Some(40), "{worst:?} of 65535");
    }

    #[test]
    fn lru_evicts_oldest() {
        let mk = || SourceImage::new(Rgb16::new(1, 1), 1, 1);
        let mut c = ProxyCache::new(2, 100);
        c.insert("a", mk());
        c.insert("b", mk());
        assert!(c.get("a").is_some());
        c.insert("c", mk());
        assert!(c.get("b").is_none());
        assert!(c.get("a").is_some() && c.get("c").is_some());
    }

    #[test]
    fn sideways_tiff_files_come_out_upright() {
        // Two pixels side by side, dark and bright, taken with the camera turned (orientation 6).
        let entry = |tag: u16, kind: u16, value: u32| {
            let value = if kind == 3 { (value as u16).to_be_bytes().into_iter().chain([0, 0]).collect() } else { value.to_be_bytes().to_vec() };
            [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &1u32.to_be_bytes(), &value].concat()
        };
        let entries = [(256, 4, 2), (257, 4, 1), (258, 3, 8), (259, 3, 1), (262, 3, 1), (273, 4, 8), (274, 3, 6), (277, 3, 1), (278, 4, 1), (279, 4, 2)];
        let mut file = b"MM\0*\0\0\0\x0a\x10\xf0".to_vec();
        file.extend((entries.len() as u16).to_be_bytes());
        entries.iter().for_each(|(t, k, v)| file.extend(entry(*t, *k, *v)));
        file.extend([0; 4]);
        let path = std::env::temp_dir().join("printery-test-sideways.tiff");
        std::fs::write(&path, file).unwrap();
        let s = load(&path, None).unwrap();
        assert_eq!(s.img.dimensions(), (1, 2));
        assert!(s.img.get_pixel(0, 0)[0] < s.img.get_pixel(0, 1)[0]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_files_and_raw_files_are_told_apart_from_pictures() {
        let gone = load(Path::new("/not/there/IMG_1.jpg"), None).err().unwrap();
        assert!(gone.starts_with("IMG_1.jpg can’t be found"), "{gone}");
        assert!(is_raw(Path::new("/a/DSC1.ARW")) && is_raw(Path::new("b.nef")) && !is_raw(Path::new("b.jpg")));
        assert!(is_picture(Path::new("b.JPG")) && !is_picture(Path::new("b.nef")) && extensions().contains(&"dng"));
        // A DNG under another name: a TIFF file with a DNG version among its notes. Opening it
        // must not show the little picture inside, even where macOS can't develop it.
        let file = std::env::temp_dir().join("printery-test-renamed.tif");
        let mut bytes = b"II*\0\x08\0\0\0\x01\0".to_vec();
        bytes.extend(50706u16.to_le_bytes());
        bytes.extend([1, 0, 4, 0, 0, 0, 1, 4, 0, 0, 0, 0, 0, 0]);
        std::fs::write(&file, bytes).unwrap();
        assert!(is_raw(&file));
        assert!(load(&file, None).err().unwrap().contains("RAW"));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn photos_load_upright_with_their_colours() {
        let file = std::env::temp_dir().join("printery-test-load.jpg");
        // A strong P3 red that sRGB can't hold, in a file large enough to be made smaller.
        let img = RgbImage::from_pixel(600, 400, image::Rgb([240, 40, 30]));
        std::fs::write(&file, encode_jpeg(&img, 100, Some(Space::DisplayP3)).unwrap()).unwrap();
        for max in [None, Some(100)] {
            let s = load(&file, max).unwrap();
            assert_eq!((s.orig_w, s.orig_h, s.img.width()), (600, 400, max.unwrap_or(600)));
            let c = Space::DisplayP3.numbers(color::light(&s.img.get_pixel(5, 5).0));
            assert!(c.iter().zip([240.0, 40.0, 30.0]).all(|(a, b)| (a - b).abs() < 1.5), "{c:?}");
        }
        let _ = std::fs::remove_file(file);
    }
}
