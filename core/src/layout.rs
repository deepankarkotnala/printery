//! Where things go on the page, in millimetres.

use crate::model::{Doc, Layout, Mode};
use crate::paper;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Gap between cells of multi-photo layouts.
const GAP_MM: f32 = 3.0;
const INDEX_GAP_MM: f32 = 2.0;
/// Minimum white border for bordered layouts, even if the printer could go smaller.
const MIN_BORDER_MM: f32 = 3.0;

pub fn page_size(doc: &Doc) -> Result<(f32, f32), String> {
    match doc.mode {
        Mode::Disc => {
            let [w, h] = doc.disc_page_mm.unwrap_or([paper::DISC_PAGE_MM, paper::DISC_PAGE_MM]);
            Ok((w, h))
        }
        Mode::Photos => paper::find(&doc.paper)
            .map(|p| (p.w_mm, p.h_mm))
            .ok_or_else(|| format!("Unknown paper size '{}'", doc.paper)),
    }
}

/// Photo index for every placed print, in order (copies expanded).
pub fn slots(doc: &Doc) -> Vec<usize> {
    doc.photos
        .iter()
        .enumerate()
        .flat_map(|(i, p)| std::iter::repeat_n(i, p.copies.min(99) as usize))
        .collect()
}

pub fn page_count(doc: &Doc) -> usize {
    match doc.mode {
        Mode::Disc => 1,
        Mode::Photos => slots(doc).len().div_ceil(doc.layout.per_page()).max(1),
    }
}

/// Cell rectangles for one page, row by row.
pub fn cells(w: f32, h: f32, layout: Layout, margin_mm: f32) -> Vec<Rect> {
    if layout.is_borderless() {
        return vec![Rect { x: 0.0, y: 0.0, w, h }];
    }
    let (short_n, long_n) = layout.grid();
    let (cols, rows) = if w <= h { (short_n, long_n) } else { (long_n, short_n) };
    let m = margin_mm.max(MIN_BORDER_MM);
    let gap = if layout == Layout::Index { INDEX_GAP_MM } else { GAP_MM };
    let cw = (w - 2.0 * m - gap * (cols - 1) as f32) / cols as f32;
    let ch = (h - 2.0 * m - gap * (rows - 1) as f32) / rows as f32;
    let mut out = Vec::with_capacity((cols * rows) as usize);
    for r in 0..rows {
        for c in 0..cols {
            out.push(Rect {
                x: m + c as f32 * (cw + gap),
                y: m + r as f32 * (ch + gap),
                w: cw,
                h: ch,
            });
        }
    }
    out
}

pub struct PhotoPage {
    pub w_mm: f32,
    pub h_mm: f32,
    /// (cell, photo index)
    pub cells: Vec<(Rect, usize)>,
}

pub fn photo_page(doc: &Doc, page: usize) -> Result<PhotoPage, String> {
    let (w, h) = page_size(doc)?;
    let per = doc.layout.per_page();
    let slots = slots(doc);
    let rects = cells(w, h, doc.layout, doc.margin_mm);
    let cells = slots
        .iter()
        .skip(page * per)
        .take(per)
        .zip(rects)
        .map(|(&i, r)| (r, i))
        .collect();
    Ok(PhotoPage { w_mm: w, h_mm: h, cells })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Photo;

    fn doc_with(n: usize, layout: Layout) -> Doc {
        Doc {
            layout,
            photos: (0..n).map(|i| Photo { path: format!("{i}.jpg"), ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn pages_and_copies() {
        let mut d = doc_with(5, Layout::Four);
        assert_eq!(page_count(&d), 2);
        d.photos[0].copies = 4;
        assert_eq!(slots(&d), vec![0, 0, 0, 0, 1, 2, 3, 4]);
        assert_eq!(page_count(&d), 2);
        d.photos.iter_mut().for_each(|p| p.copies = 0);
        assert_eq!(page_count(&d), 1, "an empty document still has one (blank) page");
    }

    #[test]
    fn grid_fits_inside_margins() {
        let rects = cells(101.6, 152.4, Layout::Four, 3.0);
        assert_eq!(rects.len(), 4);
        let last = rects[3];
        assert!((last.x + last.w - (101.6 - 3.0)).abs() < 1e-3);
        assert!((last.y + last.h - (152.4 - 3.0)).abs() < 1e-3);
        // 2-up on a portrait page stacks two landscape cells.
        let two = cells(101.6, 152.4, Layout::Two, 3.0);
        assert!(two[0].w > two[0].h);
        assert_eq!(cells(101.6, 152.4, Layout::Borderless, 3.0)[0], Rect { x: 0.0, y: 0.0, w: 101.6, h: 152.4 });
    }

    #[test]
    fn printer_margin_wins_when_larger() {
        let r = cells(210.0, 297.0, Layout::Bordered, 5.0)[0];
        assert_eq!(r.x, 5.0);
    }
}
