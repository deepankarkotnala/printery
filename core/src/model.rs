//! The print document: everything the UI edits, sent to the core as JSON.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Photos,
    Disc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    #[default]
    #[serde(rename = "borderless")]
    Borderless,
    #[serde(rename = "bordered")]
    Bordered,
    #[serde(rename = "2up")]
    Two,
    #[serde(rename = "4up")]
    Four,
    #[serde(rename = "8up")]
    Eight,
    #[serde(rename = "index")]
    Index,
    /// Every print has its own size and position: see [`Doc::placements`].
    #[serde(rename = "free")]
    Free,
}

impl Layout {
    /// Grid as (columns across the short side, rows along the long side).
    pub fn grid(self) -> (u32, u32) {
        match self {
            Layout::Borderless | Layout::Bordered | Layout::Free => (1, 1),
            Layout::Two => (1, 2),
            Layout::Four => (2, 2),
            Layout::Eight => (2, 4),
            Layout::Index => (4, 5),
        }
    }

    pub fn per_page(self) -> usize {
        let (c, r) = self.grid();
        (c * r) as usize
    }

    pub fn is_borderless(self) -> bool {
        self == Layout::Borderless
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Fill the cell, cropping the overflow (pan/zoom picks the crop).
    #[default]
    Fill,
    /// Show the whole photo, leaving white bars.
    Fit,
}

/// What the photo editor does to a photo. The file itself never changes. Sliders run from -100
/// to 100 or from 0 to 100 unless noted, and 0 always means "leave it alone".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    /// In stops, -4 to 4: each one doubles or halves the light.
    pub exposure: f32,
    pub contrast: f32,
    /// Bright areas, without flattening what's in them.
    pub highlights: f32,
    /// Dark areas, likewise.
    pub shadows: f32,
    /// Where white begins.
    pub whites: f32,
    /// Where black begins.
    pub blacks: f32,

    /// Cooler to warmer.
    pub temperature: f32,
    /// Greener to more magenta.
    pub tint: f32,
    /// Saturation for muted colours first, going easy on skin.
    pub vibrance: f32,
    pub saturation: f32,
    pub grayscale: bool,
    /// Brown tint; wins over `grayscale`.
    pub sepia: bool,
    pub curves: Curves,
    /// Red, orange, yellow, green, aqua, blue, purple and magenta, each on its own.
    pub mixer: [Mix; 8],
    pub grading: Grading,

    /// The faded look: black becomes grey, like an old print.
    pub fade: f32,
    /// Contrast between neighbouring areas.
    pub clarity: f32,
    /// Contrast of fine structures.
    pub texture: f32,
    pub dehaze: f32,
    /// Darker or brighter towards the corners of the print.
    pub vignette: f32,
    pub grain: f32,
    pub blur: f32,
    pub sharpness: f32,
    /// How much of the paper, or of a print underneath, shows through.
    pub transparency: f32,

    pub spots: Vec<Spot>,
}

/// Tone curves: points `[in, out]` from 0 (black) to 1 (white), in order. None means straight.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curves {
    pub rgb: Vec<[f32; 2]>,
    pub red: Vec<[f32; 2]>,
    pub green: Vec<[f32; 2]>,
    pub blue: Vec<[f32; 2]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mix {
    /// Towards the neighbouring colour.
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

/// Tints dark, medium and bright areas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grading {
    pub shadows: Tone,
    pub midtones: Tone,
    pub highlights: Tone,
    /// Whether more counts as dark (-) or as bright (+).
    pub balance: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tone {
    /// Degrees around the colour wheel (Oklch): 30 red, 110 yellow, 145 green, 265 blue.
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

/// Something to cover up with another part of the photo. Positions are fractions of the
/// upright photo's width and height, the radius of its longer side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    /// A dab, or a brush stroke through several points.
    pub points: Vec<[f32; 2]>,
    pub radius: f32,
    /// From here to the part it's covered with.
    pub from: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Photo {
    pub path: String,
    /// How many times this photo is placed in the layout (0 = skip).
    pub copies: u32,
    /// User rotation in degrees, multiple of 90.
    pub rotation: i32,
    pub fit: Fit,
    /// 1.0 = no zoom.
    pub zoom: f32,
    /// Crop centre, as a fraction of the (rotated) photo.
    pub cx: f32,
    pub cy: f32,
    pub adjust: Adjust,
}

impl Default for Photo {
    fn default() -> Self {
        Photo {
            path: String::new(),
            copies: 1,
            rotation: 0,
            fit: Fit::Fill,
            zoom: 1.0,
            cx: 0.5,
            cy: 0.5,
            adjust: Adjust::default(),
        }
    }
}

/// One print of the free layout. Position and size are in millimetres from the page's top
/// left corner, before tilting; the photo fills the frame, cropped if the shapes differ.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    /// Index into [`Doc::photos`].
    pub photo: usize,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Degrees the whole frame is turned clockwise around its centre, -45..=45. Quarter
    /// turns are `rotation` instead, so that `w` stays the side that runs across the page.
    pub tilt: f32,
    /// This print's own turn and crop, with the same meaning as in [`Photo`].
    pub rotation: i32,
    pub zoom: f32,
    pub cx: f32,
    pub cy: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Placement { photo: 0, page: 0, x: 0.0, y: 0.0, w: 100.0, h: 150.0, tilt: 0.0, rotation: 0, zoom: 1.0, cx: 0.5, cy: 0.5 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    #[default]
    ArcTop,
    ArcBottom,
    Straight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontFamily {
    #[default]
    Sans,
    Serif,
    Rounded,
    Script,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextItem {
    pub text: String,
    pub style: TextStyle,
    pub font: FontFamily,
    pub bold: bool,
    pub size_pt: f32,
    /// `#rrggbb`
    pub color: String,
    /// Arc styles: 0 = inner edge of the ring, 1 = outer edge.
    /// Straight: -1 = top of the disc, 0 = centre, 1 = bottom.
    pub position: f32,
}

impl Default for TextItem {
    fn default() -> Self {
        TextItem {
            text: String::new(),
            style: TextStyle::ArcTop,
            font: FontFamily::Sans,
            bold: false,
            size_pt: 14.0,
            color: "#1d1d1f".into(),
            position: 0.55,
        }
    }
}

pub const DISC_OUTER_RANGE: (f32, f32) = (114.0, 120.0);
pub const DISC_INNER_RANGE: (f32, f32) = (18.0, 46.0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Disc {
    /// Printable outer diameter (mm).
    pub outer_mm: f32,
    /// Printable inner (hub) diameter (mm).
    pub inner_mm: f32,
    /// `#rrggbb`
    pub background: String,
    pub photo: Option<Photo>,
    pub texts: Vec<TextItem>,
}

impl Default for Disc {
    fn default() -> Self {
        Disc {
            outer_mm: 116.0,
            inner_mm: 43.0,
            background: "#ffffff".into(),
            photo: None,
            texts: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub mode: Mode,
    /// Paper id from [`crate::paper::PAPERS`].
    pub paper: String,
    /// Photo pages lie on their side. The paper is still fed upright.
    pub landscape: bool,
    pub layout: Layout,
    /// Turn photos 90° when that matches the cell better.
    pub auto_rotate: bool,
    pub photos: Vec<Photo>,
    /// The prints of the free layout, bottom one first; kept when another layout is chosen.
    pub placements: Vec<Placement>,
    /// Smallest margin the printer can do on this paper (bordered layouts).
    pub margin_mm: f32,
    pub disc: Disc,
    /// CD/DVD page size reported by the printer driver; 120 × 120 mm otherwise.
    pub disc_page_mm: Option<[f32; 2]>,
}

impl Default for Doc {
    fn default() -> Self {
        Doc {
            mode: Mode::Photos,
            paper: "4x6".into(),
            landscape: false,
            layout: Layout::Borderless,
            auto_rotate: true,
            photos: Vec::new(),
            placements: Vec::new(),
            margin_mm: 3.0,
            disc: Disc::default(),
            disc_page_mm: None,
        }
    }
}

/// Parses `#rgb` / `#rrggbb`; anything else is black.
pub fn parse_color(s: &str) -> [u8; 3] {
    let h = s.trim().trim_start_matches('#');
    let digits: Vec<u8> = h.chars().filter_map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    match digits.len() {
        3 => [digits[0] * 17, digits[1] * 17, digits[2] * 17],
        6 => [
            digits[0] * 16 + digits[1],
            digits[2] * 16 + digits[3],
            digits[4] * 16 + digits[5],
        ],
        _ => [0, 0, 0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse_color("#ff8000"), [255, 128, 0]);
        assert_eq!(parse_color("#fff"), [255, 255, 255]);
        assert_eq!(parse_color("nope"), [0, 0, 0]);
    }

    #[test]
    fn doc_json_roundtrip_with_defaults() {
        let doc: Doc = serde_json::from_str(r#"{"layout":"4up","photos":[{"path":"/a.jpg"}]}"#).unwrap();
        assert_eq!(doc.layout, Layout::Four);
        assert_eq!(doc.paper, "4x6");
        assert_eq!(doc.photos[0].copies, 1);
        assert_eq!(doc.photos[0].zoom, 1.0);
        let back: Doc = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back, doc);
    }
}
