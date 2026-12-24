//! The settings Epson's macOS driver needs for a print to come out right.
//!
//! The driver never reports a bad combination. It has a fixed set of print modes
//! (paper + quality), each tied to one raster resolution, and when a job doesn't
//! fit a mode it quietly prints with one that does. "Ultra Glossy, High Quality"
//! rasterised at 360 dpi (the driver's default) becomes *plain paper, normal
//! quality*, which ruins a glossy photo. So resolution, quality and colour are
//! settled here, together, instead of being left to the driver's defaults.
//!
//! These rules were worked out by comparing the jobs Epson Photo+ sends with what
//! the driver then tells the printer.

use crate::job::Mount;
use crate::ppd::{Ppd, PrintMode};
use std::collections::BTreeMap;
use std::path::Path;

type Options = BTreeMap<String, String>;

pub const MEDIA: &str = "EPIJ_Medi";
const QUALITY: &str = "EPIJ_Qual";
const RESOLUTION: &str = "Resolution";
const COLOR_SETTINGS: &str = "EPIJ_CMat";
const COLOR_MODE: &str = "EPIJ_CCor";
const EPSON_LUT: &str = "EPIJ_UEpL";

/// Economy, Normal, Fine: the driver's document modes. Photo papers use Draft, Quality and High Quality.
const DOCUMENT_QUALITIES: [&str; 3] = ["302", "303", "304"];
/// Economy, Normal, Draft: the modes that work from the default 360 dpi raster. All others need 720.
const FAST_QUALITIES: [&str; 3] = ["302", "303", "308"];

/// Options [`complete`] always decides, because a wrong value silently spoils the print.
pub const MANAGED: [&str; 6] = [RESOLUTION, "MediaType", "EPIJ_Bdls", "EPIJ_OSColMat", "EPIJ_OSCMProf", "EPIJ_HdofClSp"];

pub fn is_epson(ppd: &Ppd) -> bool {
    ppd.option(MEDIA).is_some() && ppd.option(QUALITY).is_some()
}

/// Reads the paper + quality pairs this printer has print modes for from the installed driver.
pub fn read_modes(machine_data: &str) -> Option<Vec<PrintMode>> {
    let table = plist::Value::from_file(Path::new(machine_data).join("ConvertTable.xml")).ok()?;
    let rows = table.as_dictionary()?.get("PrintingMode")?.as_dictionary()?.get("ConvertTable")?.as_array()?;
    let mut modes: Vec<PrintMode> = Vec::new();
    for row in rows {
        let part = |name: &str| row.as_dictionary()?.get(name)?.as_dictionary();
        let int = |d: &plist::Dictionary, key: &str| d.get(key)?.as_signed_integer();
        let Some(m) = part("MatchingParam") else { continue };
        let (Some(media), Some(quality)) = (int(m, "MediaID"), int(m, "QualityID")) else { continue };
        let level = part("ConvertParam").and_then(|c| c.get("SetParam")?.as_dictionary()).and_then(|s| int(s, "PrintQuality"));
        let mode = PrintMode { media: media.to_string(), quality: quality.to_string(), level: level.unwrap_or(0) };
        // Colour and grayscale are listed separately with the same qualities.
        if !modes.contains(&mode) {
            modes.push(mode);
        }
    }
    Some(modes)
}

/// The qualities available for a paper; empty if the driver doesn't say.
pub fn qualities<'a>(ppd: &'a Ppd, media: &str) -> Vec<&'a str> {
    ppd.modes.iter().filter(|m| m.media == media).map(|m| m.quality.as_str()).collect()
}

fn best_quality<'a>(ppd: &'a Ppd, media: &str) -> Option<&'a str> {
    let mode = ppd.modes.iter().filter(|m| m.media == media).max_by_key(|m| m.level).map(|m| m.quality.as_str());
    mode.or_else(|| photo_preset(ppd, media, QUALITY))
}

fn is(p: &Options, key: &str, value: &str) -> bool {
    p.get(key).is_some_and(|v| v == value)
}

/// The value one of the driver's own presets gives `key`.
fn preset<'a>(ppd: &'a Ppd, pred: impl Fn(&Options) -> bool, key: &str) -> Option<&'a str> {
    ppd.presets.iter().filter(|p| pred(p)).find_map(|p| p.get(key)).map(String::as_str)
}

/// The same from this paper's preset or, for special media without one, any other photo paper's.
fn photo_preset<'a>(ppd: &'a Ppd, media: &str, key: &str) -> Option<&'a str> {
    let plain = ppd.option(MEDIA)?.default.as_str();
    let own = preset(ppd, |p| is(p, MEDIA, media), key);
    own.or_else(|| preset(ppd, |p| !is(p, MEDIA, plain), key).filter(|_| media != plain))
}

/// The quality to print with: the user's if this paper has it, otherwise the paper's best.
fn settle_quality(ppd: &Ppd, user: &Options, media: &str) -> String {
    let default = ppd.option(QUALITY).map(|o| o.default.as_str()).unwrap_or_default();
    let chosen = user.get(QUALITY).map(String::as_str);
    let available = qualities(ppd, media);
    let wanted = chosen.unwrap_or(default);
    let keep = if available.is_empty() {
        // No list from the driver: trust an explicit choice, or a default it has a preset for.
        chosen.is_some() || preset(ppd, |p| is(p, MEDIA, media) && is(p, QUALITY, wanted), QUALITY).is_some()
    } else {
        available.contains(&wanted)
    };
    let best = if keep { None } else { best_quality(ppd, media) };
    best.unwrap_or(wanted).to_string()
}

/// The raster resolution the driver's mode for this paper and quality works from.
fn raster_resolution(ppd: &Ppd, media: &str, quality: &str) -> Option<String> {
    let option = ppd.option(RESOLUTION)?;
    let exact = preset(ppd, |p| is(p, MEDIA, media) && is(p, QUALITY, quality), RESOLUTION);
    // The default is only safe for a fast mode this paper is known to have. When unsure, use the
    // photo resolution: at worst that prints finer than asked, but always on the right paper.
    let fast = FAST_QUALITIES.contains(&quality) && qualities(ppd, media).contains(&quality);
    let found = exact.or_else(|| photo_preset(ppd, media, RESOLUTION).filter(|_| !fast));
    Some(found.filter(|r| option.choice(r).is_some()).unwrap_or(&option.default).to_string())
}

/// Whether the pixels should reach the driver as Adobe RGB (its photo colour mode, and
/// what Photo+ uses) rather than sRGB. An explicit colour choice by the user wins.
fn wants_adobe_rgb(ppd: &Ppd, user: &Options, opts: &Options, media: &str) -> bool {
    let value = |key: &str| opts.get(key).map(String::as_str).or_else(|| ppd.option(key).map(|o| o.default.as_str()));
    let offered = |key: &str, choice: &str| ppd.option(key).is_some_and(|o| o.choice(choice).is_some());
    if !offered("EPIJ_OSCMProf", "2") || !offered(EPSON_LUT, "1") {
        return false;
    }
    match value(COLOR_SETTINGS) {
        Some("1") => return true,  // PhotoEnhance hands over Adobe RGB
        Some("3") => return false, // no colour adjustment
        _ => {}
    }
    if let Some(lut) = user.get(EPSON_LUT) {
        return lut == "1";
    }
    if let Some(mode) = user.get(COLOR_MODE) {
        return mode == "6";
    }
    let photo_paper = best_quality(ppd, media).is_some_and(|q| !DOCUMENT_QUALITIES.contains(&q));
    photo_paper && value("EPIJ_Ink_") != Some("0")
}

/// Fills in everything a job needs beyond what the user picked. `opts` already holds
/// the user's choices plus the paper size and tray; does nothing for other drivers.
pub fn complete(ppd: &Ppd, user: &Options, borderless: bool, opts: &mut Options) {
    let Some(media_option) = ppd.option(MEDIA).filter(|_| is_epson(ppd)) else { return };
    let media = opts.get(MEDIA).unwrap_or(&media_option.default).clone();
    let quality = settle_quality(ppd, user, &media);
    let adobe = wants_adobe_rgb(ppd, user, opts, &media);
    let manual_color = opts.get(COLOR_SETTINGS).is_none_or(|v| v == "0");

    let mut set = |key: &str, value: &str| {
        if ppd.option(key).is_some_and(|o| o.choice(value).is_some()) {
            opts.insert(key.to_string(), value.to_string());
        }
    };
    set(MEDIA, &media);
    set("MediaType", &media);
    set(QUALITY, &quality);
    if let Some(resolution) = raster_resolution(ppd, &media, &quality) {
        set(RESOLUTION, &resolution);
    }
    set("EPIJ_Bdls", if borderless { "1" } else { "0" });

    // Colour: macOS converts the page to one known space and the driver is told which.
    set("EPIJ_OSColMat", "1");
    set("EPIJ_HdofClSp", "0");
    set("EPIJ_OSCMProf", if adobe { "2" } else { "1" });
    set(EPSON_LUT, if adobe && manual_color { "1" } else { "0" });
    if ppd.option("EPIJ_OSCMProf").is_some() {
        opts.insert("AP_ColorMatchingMode".into(), "AP_VendorColorMatching".into());
        opts.insert("APCustomColorMatchingProfile".into(), if adobe { "AdobeRGB" } else { "sRGB" }.into());
    }
}

/// The colour profile Epson supplies for a paper, found by its name: "Photo Paper Glossy" goes
/// with "EPSON L8050 Series Photo Glossy".
pub fn paper_profile<'a>(ppd: &'a Ppd, media: &str) -> Option<&'a str> {
    let words = |name: &str| {
        let name = name.to_lowercase();
        let mut words: Vec<String> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !["", "epson", "paper"].contains(w)).map(String::from).collect();
        words.sort();
        words
    };
    let paper = words(&ppd.option(MEDIA)?.choice(media)?.label);
    let of_profile = |name: &str| words(name.strip_prefix(ppd.nickname.as_str()).unwrap_or(name));
    ppd.profiles.iter().find(|(name, _)| of_profile(name) == paper).map(|(_, file)| file.as_str())
}

/// Makes driver and printer pass on the colour numbers as they are, for pages that are already
/// converted with a [`paper_profile`]. To be called after [`complete`].
pub fn leave_colors_alone(ppd: &Ppd, opts: &mut Options) {
    for (key, value) in [(COLOR_SETTINGS, "3"), (EPSON_LUT, "0"), ("EPIJ_OSCMProf", "2"), ("APCustomColorMatchingProfile", "AdobeRGB")] {
        if ppd.option(key).is_none_or(|o| o.choice(value).is_some()) {
            opts.insert(key.into(), value.into());
        }
    }
}

/// Where the middle of the disc lies on the driver's page for the disc tray, in mm from the top
/// left. That page is as large as A4, and the driver lets no ink through except on the disc:
/// that's how the place was found, and Photo+ has the same numbers (1062 and 956 in 1/360 inch).
/// Pages the size of a disc have it in the middle.
pub fn disc_centre((w_mm, h_mm): (f32, f32)) -> (f32, f32) {
    if w_mm > 200.0 {
        (1062.0 / 360.0 * 25.4, 956.0 / 360.0 * 25.4)
    } else {
        (w_mm / 2.0, h_mm / 2.0)
    }
}

/// The page on which paper of this size, rendered at `resolution`, comes out exact when
/// printed borderless. The driver enlarges such a page by `scale` around its centre and
/// prints it slightly low, so a design drawn over the whole page gets 3 to 7 % too big and
/// loses 3 to 5 mm at the edges. (Pages with margins are printed as they are.)
///
/// The offset was measured on the L8050 for every borderless size: 18 pixels at 720 dpi on
/// 9 × 13 and 10 × 15 cm paper, 24 on all others.
pub fn borderless_mount(w_mm: f32, h_mm: f32, resolution: f32, scale: f32) -> Mount {
    let low_by = if h_mm < 160.0 { 18.0 } else { 24.0 } / 720.0 * resolution;
    let paper = |mm: f32| mm / 25.4 * resolution;
    let overhang = |mm: f32| paper(mm) * (scale - 1.0) / 2.0;
    Mount {
        x: overhang(w_mm).round() as u32,
        y: (overhang(h_mm) - low_by).round() as u32,
        w: (paper(w_mm) * scale).round() as u32,
        h: (paper(h_mm) * scale).round() as u32,
        page_mm: (w_mm, h_mm),
    }
}

/// `720x720dpi` → 720
pub fn dpi(resolution: &str) -> Option<f32> {
    let digits = resolution.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok().filter(|d| (100.0..=1440.0).contains(d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppd::{parse, SAMPLE_EPSON};

    /// What `read_modes` finds for the L8050.
    fn modes() -> Vec<PrintMode> {
        [("0", "302", 0), ("0", "303", 1), ("0", "304", 2), ("12", "305", 1), ("12", "306", 2), ("92", "305", 1), ("92", "306", 2), ("13", "308", 0), ("13", "305", 1), ("13", "306", 2), ("26", "306", 2)]
            .map(|(m, q, level)| PrintMode { media: m.into(), quality: q.into(), level })
            .to_vec()
    }

    fn run(ppd: &Ppd, user: &[(&str, &str)]) -> Options {
        let user: Options = user.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut opts = user.clone();
        complete(ppd, &user, true, &mut opts);
        opts
    }

    fn l8050() -> Ppd {
        Ppd { modes: modes(), ..parse(SAMPLE_EPSON) }
    }

    /// Regression: glossy photos went out at the default 360 dpi, for which the driver
    /// has no glossy mode, so it printed them as plain paper.
    #[test]
    fn photo_papers_never_print_at_the_default_resolution() {
        for ppd in [l8050(), parse(SAMPLE_EPSON)] {
            for (media, quality) in [("92", "306"), ("92", "305"), ("12", "306"), ("12", "305")] {
                let o = run(&ppd, &[(MEDIA, media), (QUALITY, quality)]);
                assert_eq!(o[RESOLUTION], "720x720dpi", "{media}/{quality}");
                assert_eq!((o[MEDIA].as_str(), o["MediaType"].as_str(), o[QUALITY].as_str()), (media, media, quality));
            }
        }
    }

    #[test]
    fn glossy_matches_what_photo_plus_sends() {
        let o = run(&l8050(), &[(MEDIA, "92"), (QUALITY, "306")]);
        for (k, v) in [
            ("AP_ColorMatchingMode", "AP_VendorColorMatching"),
            ("APCustomColorMatchingProfile", "AdobeRGB"),
            ("EPIJ_OSColMat", "1"),
            ("EPIJ_OSCMProf", "2"),
            ("EPIJ_HdofClSp", "0"),
            ("EPIJ_UEpL", "1"),
            ("EPIJ_Bdls", "1"),
        ] {
            assert_eq!(o[k], v, "{k}");
        }
    }

    #[test]
    fn plain_paper_stays_in_document_mode() {
        let o = run(&l8050(), &[]);
        assert_eq!((o[MEDIA].as_str(), o[QUALITY].as_str(), o[RESOLUTION].as_str()), ("0", "303", "360x360dpi"));
        assert_eq!((o["APCustomColorMatchingProfile"].as_str(), o["EPIJ_OSCMProf"].as_str(), o["EPIJ_UEpL"].as_str()), ("sRGB", "1", "0"));
        assert_eq!(run(&l8050(), &[(QUALITY, "304")])[RESOLUTION], "720x720dpi");
        assert_eq!(run(&l8050(), &[(QUALITY, "302")])[RESOLUTION], "360x360dpi");
    }

    #[test]
    fn unavailable_quality_becomes_the_papers_best() {
        assert_eq!(run(&l8050(), &[(MEDIA, "92")])[QUALITY], "306", "driver default 'Normal' isn't a glossy mode");
        assert_eq!(run(&l8050(), &[(MEDIA, "92"), (QUALITY, "308")])[QUALITY], "306", "no Draft on Ultra Glossy");
        assert_eq!(run(&l8050(), &[(QUALITY, "306")])[QUALITY], "304", "remembered from photo paper");
        let draft = run(&l8050(), &[(MEDIA, "13"), (QUALITY, "308")]);
        assert_eq!((draft[QUALITY].as_str(), draft[RESOLUTION].as_str()), ("308", "360x360dpi"));
        // Without the driver's list, presets still give a sound default.
        assert_eq!(run(&parse(SAMPLE_EPSON), &[(MEDIA, "92")])[QUALITY], "306");
        assert_eq!(run(&parse(SAMPLE_EPSON), &[])[QUALITY], "303");
    }

    #[test]
    fn explicit_colour_choices_win_and_stay_consistent() {
        let profile = |user: &[(&str, &str)]| {
            let o = run(&l8050(), &[&[(MEDIA, "92")], user].concat());
            (o["APCustomColorMatchingProfile"].clone(), o["EPIJ_OSCMProf"].clone(), o["EPIJ_UEpL"].clone())
        };
        let srgb = ("sRGB".to_string(), "1".to_string(), "0".to_string());
        assert_eq!(profile(&[(COLOR_MODE, "4")]), srgb, "EPSON Standard");
        assert_eq!(profile(&[(COLOR_SETTINGS, "3")]), srgb, "no colour adjustment");
        assert_eq!(profile(&[(EPSON_LUT, "0")]), srgb);
        assert_eq!(profile(&[("EPIJ_Ink_", "0")]), srgb, "grayscale");
        assert_eq!(profile(&[(COLOR_SETTINGS, "1")]), ("AdobeRGB".into(), "2".into(), "0".into()), "PhotoEnhance");
    }

    #[test]
    fn a_wrong_resolution_cannot_be_forced() {
        let o = run(&l8050(), &[(MEDIA, "92"), (QUALITY, "306"), (RESOLUTION, "360x360dpi")]);
        assert_eq!(o[RESOLUTION], "720x720dpi");
    }

    #[test]
    fn other_drivers_are_left_alone() {
        assert!(run(&Ppd::default(), &[]).is_empty());
    }

    /// Size of the driver's raster and the paper's place on it, measured by feeding the L8050
    /// driver pages with a single black box and seeing where it came out.
    #[test]
    fn borderless_pages_line_up_with_the_measured_driver() {
        for (id, scale, [x, y, w, h]) in [
            ("a4", 1.03, [90, 103, 6131, 8671]),
            ("4x6", 1.06, [87, 112, 3053, 4579]),
            ("5x7", 1.05, [90, 102, 3780, 5296]),
            ("3.5x5", 1.07, [89, 108, 2699, 3852]),
            ("8x10", 1.03, [87, 84, 5933, 7416]),
            ("16x9", 1.06, [87, 130, 3053, 5427]),
            ("letter", 1.03, [92, 95, 6304, 8158]),
        ] {
            let p = crate::paper::find(id).unwrap();
            let m = borderless_mount(p.w_mm, p.h_mm, 720.0, scale);
            // 4 pixels are 0.14 mm.
            let near = |a: u32, b: u32| a.abs_diff(b) <= 4;
            assert!(near(m.x, x) && near(m.y, y) && near(m.w, w) && near(m.h, h), "{id}: {m:?}");
        }
    }

    #[test]
    fn resolution_parsing() {
        assert_eq!(dpi("720x720dpi"), Some(720.0));
        assert_eq!(dpi("600dpi"), Some(600.0));
        assert_eq!(dpi("fast"), None);
    }
}
