//! Printery's colours against Apple's ColorSync, in ΔE 2000, where a difference of 1 can just be
//! seen when two colours touch. Needs a Mac with Apple's developer tools, and Epson's L8050 driver
//! for the papers. In release mode it takes some seconds:
//! `cargo test --release -p printery-core --test colorsync`
#![cfg(target_os = "macos")]

use printery_core::color::{light, to_working, Light, Meaning, Output, Space};
use printery_core::paper_profile::PaperProfile;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const APPLE: &str = "/System/Library/ColorSync/Profiles";
const EPSON: &str = "/Library/Printers/EPSON/InkjetPrinter2/ICCProfiles/EP2206NS1.profiles/Contents/Resources";

type Lab = [f64; 3];

/// Converts colours (0 to 1) from one profile to another with ColorSync.
fn apple(from: &str, to: &str, colours: &[[f64; 3]]) -> Vec<[f64; 3]> {
    static TOOL: OnceLock<PathBuf> = OnceLock::new();
    let tool = TOOL.get_or_init(|| {
        let tool = Path::new(env!("CARGO_TARGET_TMPDIR")).join("colorsync");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/colorsync.swift");
        assert!(Command::new("swiftc").arg("-O").arg("-o").arg(&tool).arg(source).status().unwrap().success());
        tool
    });
    let mut child = Command::new(tool).args([from, to]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let text: String = colours.iter().map(|c| format!("{:.6} {:.6} {:.6}\n", c[0], c[1], c[2])).collect();
    child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let answer = String::from_utf8(out.stdout).unwrap();
    let numbers: Vec<[f64; 3]> = answer.lines().map(|l| l.split(' ').map(|n| n.parse().unwrap()).collect::<Vec<f64>>().try_into().unwrap()).collect();
    assert_eq!(numbers.len(), colours.len());
    numbers
}

/// What colours these numbers are in the space of a profile.
fn apple_lab(profile: &str, colours: &[[f64; 3]]) -> Vec<Lab> {
    let numbers = apple(profile, &format!("{APPLE}/Generic Lab Profile.icc"), colours);
    // ColorSync hands on a paper's table in the 16-bit format it's written in.
    let (scale, zero) = if profile.starts_with(EPSON) { (65535.0 / 256.0, 128.0) } else { (255.0, 127.5) };
    numbers.into_iter().map(|c| [c[0] * 100.0, c[1] * scale - zero, c[2] * scale - zero]).collect()
}

/// Numbers that look random but are the same every time.
fn random(n: usize, seed: u64) -> Vec<[f64; 3]> {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 40) as f64 / (1u64 << 24) as f64
    };
    (0..n).map(|_| [next(), next(), next()]).collect()
}

fn delta_e(p: &Lab, q: &Lab) -> f64 {
    let chroma = |a: f64, b: f64| a.hypot(b);
    let seventh = |c: f64| (c.powi(7) / (c.powi(7) + 25f64.powi(7))).sqrt();
    let mean = (chroma(p[1], p[2]) + chroma(q[1], q[2])) / 2.0;
    let g = 0.5 * (1.0 - seventh(mean));
    let polar = |c: &Lab| {
        let a = c[1] * (1.0 + g);
        (a.hypot(c[2]), c[2].atan2(a).to_degrees().rem_euclid(360.0))
    };
    let ((c1, h1), (c2, h2)) = (polar(p), polar(q));
    let grey = c1 * c2 == 0.0;
    let dh = if grey { 0.0 } else { (h2 - h1 + 540.0).rem_euclid(360.0) - 180.0 };
    let (dl, dc, dh_) = (q[0] - p[0], c2 - c1, 2.0 * (c1 * c2).sqrt() * (dh / 2.0).to_radians().sin());
    let (l, c) = ((p[0] + q[0]) / 2.0, (c1 + c2) / 2.0);
    let h = if grey { h1 + h2 } else { (h1 + dh / 2.0).rem_euclid(360.0) };
    let cos = |k: f64, off: f64| (k * h - off).to_radians().cos();
    let t = 1.0 - 0.17 * cos(1.0, 30.0) + 0.24 * cos(2.0, 0.0) + 0.32 * cos(3.0, -6.0) - 0.2 * cos(4.0, 63.0);
    let turn = -(60.0 * (-((h - 275.0) / 25.0).powi(2)).exp()).to_radians().sin() * 2.0 * seventh(c);
    let (sl, sc, sh) = (1.0 + 0.015 * (l - 50.0).powi(2) / (20.0 + (l - 50.0).powi(2)).sqrt(), 1.0 + 0.045 * c, 1.0 + 0.015 * c * t);
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dh_ / sh).powi(2) + turn * dc / sc * dh_ / sh).sqrt()
}

/// Typical and largest difference, which mustn't be above these limits.
fn compare(what: &str, a: &[Lab], b: &[Lab], typical: f64, worst: f64) {
    let mut d: Vec<f64> = a.iter().zip(b).map(|(p, q)| delta_e(p, q)).collect();
    d.sort_by(f64::total_cmp);
    let (middle, last) = (d[d.len() / 2], d[d.len() - 1]);
    println!("{what:44} typical {middle:.3}, worst {last:.3} ({} colours)", d.len());
    assert!(middle <= typical && last <= worst, "{what}: typical {middle:.3}, worst {last:.3}");
}

#[test]
fn delta_e_of_published_pairs() {
    // From the paper that defines the formula (Sharma, Wu and Dalal 2005).
    for (p, q, d) in [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 2.5, 0.0], [50.0, 0.0, -2.5], 4.3065),
        ([50.0, 2.5, 0.0], [61.0, -5.0, 29.0], 22.8977),
        ([60.2574, -34.0099, 36.2677], [60.4626, -34.1751, 39.4387], 1.2644),
        ([22.7233, 20.0904, -46.694], [23.0331, 14.973, -42.5619], 2.0373),
    ] {
        assert!((delta_e(&p, &q) - d).abs() < 0.0001, "{} instead of {d}", delta_e(&p, &q));
    }
}

/// Photos in the three usual colour spaces, on their way to the screen and to the driver.
#[test]
fn photos_get_the_colours_apple_gives_them() {
    let mut pixels = random(20_000, 7).iter().map(|c| c.map(|v| (v * 255.99) as u8)).collect::<Vec<_>>();
    // More of what the eye is most sensitive to: colours that are nearly grey.
    pixels.iter_mut().take(4000).for_each(|p| *p = [p[0], p[0].saturating_add(p[1] % 25).saturating_sub(12), p[0].saturating_add(p[2] % 25).saturating_sub(12)]);
    let photo = image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(pixels.len() as u32, 1, pixels.concat()).unwrap());
    let numbers: Vec<[f64; 3]> = pixels.iter().map(|p| p.map(|v| v as f64 / 255.0)).collect();
    for from in ["Display P3", "sRGB Profile", "AdobeRGB1998"] {
        let from_file = format!("{APPLE}/{from}.icc");
        let icc = std::fs::read(&from_file).unwrap();
        let inside = to_working(&photo, Meaning::Icc(&icc), 1);
        for (space, to) in [(Space::DisplayP3, "Display P3"), (Space::AdobeRgb, "AdobeRGB1998")] {
            let to_file = format!("{APPLE}/{to}.icc");
            let theirs = apple(&from_file, &to_file, &numbers);
            let ours = inside.pixels().map(|p| Output::Space(space).numbers(light(&p.0)).map(|v| v as f64 / 255.0));
            // Colours that don't fit are up to taste; ColorSync cuts them off.
            let (theirs, ours): (Vec<_>, Vec<_>) = theirs.into_iter().zip(ours).filter(|(t, _)| t.iter().all(|v| (0.002..0.998).contains(v))).unzip();
            compare(&format!("{from} photo to {to}"), &apple_lab(&to_file, &ours), &apple_lab(&to_file, &theirs), 0.03, 0.5);
        }
    }
}

// Printery's own colour space against XYZ under the light that Lab is meant for (D50).
const TO_XYZ: [[f64; 3]; 3] = [[0.7976749, 0.1351917, 0.0313534], [0.2880402, 0.7118741, 0.0000857], [0.0, 0.0, 0.8252100]];
const WHITE: [f64; 3] = [0.9642, 1.0, 0.8249];

/// Shares of the white's X, Y and Z.
fn shares(c: Light) -> [f64; 3] {
    [0, 1, 2].map(|r| (0..3).map(|k| TO_XYZ[r][k] * c[k] as f64).sum::<f64>() / WHITE[r])
}

fn lab([x, y, z]: [f64; 3]) -> Lab {
    let f = |t: f64| if t > 216.0 / 24389.0 { t.cbrt() } else { (24389.0 / 27.0 * t + 16.0) / 116.0 };
    [116.0 * f(y) - 16.0, 500.0 * (f(x) - f(y)), 200.0 * (f(y) - f(z))]
}

fn from_lab(c: &Lab) -> [f64; 3] {
    let y = (c[0] + 16.0) / 116.0;
    [y + c[1] / 500.0, y, y - c[2] / 200.0].map(|f| if f > 6.0 / 29.0 { f.powi(3) } else { (116.0 * f - 16.0) * 27.0 / 24389.0 })
}

fn to_light(shares: [f64; 3]) -> Light {
    let [x, y, z] = [0, 1, 2].map(|k| shares[k] * WHITE[k]);
    let m = TO_XYZ;
    let blue = z / m[2][2];
    let (a, b) = (x - m[0][2] * blue, y - m[1][2] * blue);
    let d = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    [((a * m[1][1] - m[0][1] * b) / d) as f32, ((m[0][0] * b - a * m[1][0]) / d) as f32, blue as f32]
}

/// Epson's measured papers: which colour comes out for given numbers, and which numbers bring out
/// a colour that the paper can show.
#[test]
fn papers_show_the_colours_apple_expects() {
    for paper in ["Photo Glossy", "Matte"] {
        let file = format!("{EPSON}/EPSON L8050 Series {paper}.icc");
        if !Path::new(&file).exists() {
            println!("Epson's L8050 driver isn't installed: nothing to check.");
            return;
        }
        let profile = PaperProfile::open(Path::new(&file)).unwrap();
        let ink = random(6000, 11);
        let small = |c: &[f64; 3]| c.map(|v| v as f32);
        let ours: Vec<Lab> = ink.iter().map(|c| lab(shares(profile.look(small(c))))).collect();
        compare(&format!("{paper}: what the numbers look like"), &ours, &apple_lab(&file, &ink), 0.02, 0.2);

        // Ask for printable colours and see what comes out, both as seen next to the paper's own
        // white, and with the darkest shade standing for black.
        let printable = ink.iter().map(|c| c.map(|v| v * 0.9 + 0.05)).collect::<Vec<_>>();
        let wanted = apple_lab(&file, &printable);
        let (white, black) = (shares(profile.look([1.0; 3])), shares(profile.look([0.0; 3])));
        let floor = black[1] / white[1];
        let got: Vec<Lab> = wanted.iter().map(|w| shares(profile.look(profile.ink(to_light(from_lab(w)))))).map(|s| lab([0, 1, 2].map(|k| s[k] / white[k]))).collect();
        let aim: Vec<Lab> = wanted.iter().map(|w| lab(from_lab(w).map(|v| v * (1.0 - floor) + floor))).collect();
        compare(&format!("{paper}: colours asked for and printed"), &got, &aim, 0.15, 3.0);
    }
}
