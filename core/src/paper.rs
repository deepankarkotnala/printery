//! The paper sizes the app offers, plus fuzzy matching against driver labels.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Paper {
    pub id: &'static str,
    pub name: &'static str,
    /// Portrait width × height in millimetres.
    pub w_mm: f32,
    pub h_mm: f32,
    /// Typical photo paper (suggest a glossy media type).
    pub photo: bool,
    /// Normalised tokens that identify this size inside driver labels.
    #[serde(skip)]
    pub aliases: &'static [&'static str],
}

pub const PAPERS: &[Paper] = &[
    Paper { id: "4x6", name: "4 × 6 in (10 × 15 cm)", w_mm: 101.6, h_mm: 152.4, photo: true, aliases: &["4x6", "10x15", "102x152"] },
    Paper { id: "5x7", name: "5 × 7 in (13 × 18 cm)", w_mm: 127.0, h_mm: 177.8, photo: true, aliases: &["5x7", "13x18", "127x178"] },
    Paper { id: "3.5x5", name: "3.5 × 5 in (L, 9 × 13 cm)", w_mm: 88.9, h_mm: 127.0, photo: true, aliases: &["3.5x5", "89x127", "9x13"] },
    Paper { id: "16x9", name: "16:9 wide (102 × 181 mm)", w_mm: 101.6, h_mm: 180.6, photo: true, aliases: &["16:9", "102x181"] },
    Paper { id: "8x10", name: "8 × 10 in (20 × 25 cm)", w_mm: 203.2, h_mm: 254.0, photo: true, aliases: &["8x10", "20x25", "203x254"] },
    Paper { id: "a4", name: "A4 (210 × 297 mm)", w_mm: 210.0, h_mm: 297.0, photo: false, aliases: &["a4"] },
    Paper { id: "letter", name: "Letter (8.5 × 11 in)", w_mm: 215.9, h_mm: 279.4, photo: false, aliases: &["letter"] },
    Paper { id: "a5", name: "A5 (148 × 210 mm)", w_mm: 148.0, h_mm: 210.0, photo: false, aliases: &["a5"] },
    Paper { id: "a6", name: "A6 (105 × 148 mm)", w_mm: 105.0, h_mm: 148.0, photo: true, aliases: &["a6"] },
];

/// Page used for CD/DVD printing when the driver doesn't say otherwise.
pub const DISC_PAGE_MM: f32 = 120.0;

pub fn find(id: &str) -> Option<&'static Paper> {
    PAPERS.iter().find(|p| p.id.eq_ignore_ascii_case(id))
}

/// Lower-case, `×` → `x`, whitespace removed: `"10 x 15 cm (4 × 6 in)"` → `"10x15cm(4x6in)"`.
pub fn normalize(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '×' { 'x' } else { c.to_ascii_lowercase() })
        .collect()
}

/// `token` occurs in the normalised `label` and isn't part of a longer number/word,
/// so `"4x6"` matches `"10x15cm(4x6in)"` but not `"14x6"` and `"a4"` doesn't match `"a40"`.
pub fn label_has(label_norm: &str, token: &str) -> bool {
    let bytes = label_norm.as_bytes();
    let mut start = 0;
    while let Some(pos) = label_norm[start..].find(token) {
        let i = start + pos;
        let j = i + token.len();
        let first_alpha = token.as_bytes()[0].is_ascii_alphabetic();
        let before_ok = i == 0 || {
            let b = bytes[i - 1];
            !(b.is_ascii_digit() || b == b'.' || (first_alpha && b.is_ascii_alphabetic()))
        };
        let after_ok = j >= bytes.len() || {
            let b = bytes[j];
            !(b.is_ascii_digit() || b == b'.' && bytes.get(j + 1).is_some_and(|n| n.is_ascii_digit()))
        };
        if before_ok && after_ok {
            return true;
        }
        start = i + 1;
    }
    false
}

/// Whether a driver label/keyword refers to CD/DVD printing.
pub fn is_disc_label(label: &str) -> bool {
    let n = normalize(label);
    n.contains("cd") || n.contains("dvd") || n.contains("disc") || n.contains("bd/")
}

pub fn is_borderless_label(label: &str) -> bool {
    let n = normalize(label);
    n.contains("borderless") || n.contains("nomargin") || n.contains("fullbleed") || n.contains("randlos")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching() {
        let l = normalize("10 x 15 cm (4 x 6 in)");
        assert!(label_has(&l, "4x6"));
        assert!(label_has(&l, "10x15"));
        assert!(!label_has(&normalize("14 x 6"), "4x6"));
        assert!(label_has(&normalize("A4"), "a4"));
        assert!(!label_has(&normalize("A40"), "a4"));
        assert!(!label_has(&normalize("Ba4"), "a4"));
        assert!(label_has(&normalize("L (89 x 127 mm)"), "89x127"));
        assert!(label_has(&normalize("Letter (8.5 x 11 in)"), "letter"));
        assert!(!label_has(&normalize("8 x 10.5 in"), "8x10"));
        assert!(label_has(&normalize("8 x 10 in."), "8x10"));
    }

    #[test]
    fn kinds() {
        assert!(is_disc_label("CD/DVD"));
        assert!(is_disc_label("12 x 12 cm (CD/DVD)"));
        assert!(!is_disc_label("A4"));
        assert!(is_borderless_label("A4 (Sheet Feeder - Borderless)"));
    }
}
