//! Where things go on the page, in millimetres.

use crate::model::{Doc, Fit, Layout, Mode, Photo, Placement};
use crate::paper;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x + self.w > o.x + EPS && o.x + o.w > self.x + EPS && self.y + self.h > o.y + EPS && o.y + o.h > self.y + EPS
    }

    fn union(self, o: Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y }
    }
}

/// Gap between prints on a sheet with several.
const GAP_MM: f32 = 3.0;
const INDEX_GAP_MM: f32 = 2.0;
/// Minimum white border for bordered layouts, even if the printer could go smaller.
const MIN_BORDER_MM: f32 = 3.0;
/// A freely placed print is brought back if less than this much of it is on the paper.
const MIN_VISIBLE_MM: f32 = 10.0;
/// Slack for comparing positions, well below what a printer can resolve.
const EPS: f32 = 0.05;

/// Width and height of the paper the way the printer feeds it.
pub fn paper_size(doc: &Doc) -> Result<(f32, f32), String> {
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

/// Width and height of the page being designed: the paper, on its side in landscape.
pub fn page_size(doc: &Doc) -> Result<(f32, f32), String> {
    let (w, h) = paper_size(doc)?;
    Ok(if is_landscape(doc) { (h, w) } else { (w, h) })
}

pub fn is_landscape(doc: &Doc) -> bool {
    doc.landscape && doc.mode == Mode::Photos
}

/// Photo index for every placed print, in order (copies expanded).
pub fn slots(doc: &Doc) -> Vec<usize> {
    doc.photos
        .iter()
        .enumerate()
        .flat_map(|(i, p)| std::iter::repeat_n(i, copies(p)))
        .collect()
}

fn copies(photo: &Photo) -> usize {
    photo.copies.min(99) as usize
}

/// Number of prints on all sheets together.
pub fn print_count(doc: &Doc) -> usize {
    match doc.layout {
        Layout::Free => doc.placements.len(),
        _ => slots(doc).len(),
    }
}

pub fn page_count(doc: &Doc) -> usize {
    match (doc.mode, doc.layout) {
        (Mode::Disc, _) => 1,
        (Mode::Photos, Layout::Free) => doc.placements.iter().map(|p| p.page + 1).max().unwrap_or(1),
        (Mode::Photos, layout) => slots(doc).len().div_ceil(layout.per_page()).max(1),
    }
}

/// Whether a print reaches into the strip along the paper's edge that the printer
/// leaves white on a normal page, so the sheet has to be printed borderless.
pub fn reaches_edge(doc: &Doc) -> bool {
    let Ok((w, h)) = page_size(doc) else { return false };
    let m = doc.margin_mm - EPS;
    match (doc.mode, doc.layout) {
        (Mode::Disc, _) => false,
        (Mode::Photos, Layout::Free) => {
            doc.placements.iter().map(Placement::bounds).any(|r| r.x < m || r.y < m || r.x + r.w > w - m || r.y + r.h > h - m)
        }
        (Mode::Photos, layout) => layout.is_borderless(),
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub rect: Rect,
    /// Index into [`Doc::photos`].
    pub photo: usize,
    /// Index into [`Doc::placements`] in the free layout.
    pub item: Option<usize>,
    /// Degrees the cell is turned clockwise around its centre.
    pub tilt: f32,
}

pub struct PhotoPage {
    pub w_mm: f32,
    pub h_mm: f32,
    pub cells: Vec<Cell>,
}

pub fn photo_page(doc: &Doc, page: usize) -> Result<PhotoPage, String> {
    let (w, h) = page_size(doc)?;
    let cells = if doc.layout == Layout::Free {
        doc.placements
            .iter()
            .enumerate()
            .filter(|(_, p)| p.page == page && p.photo < doc.photos.len())
            .map(|(i, p)| Cell { rect: Rect { x: p.x, y: p.y, w: p.w, h: p.h }, photo: p.photo, item: Some(i), tilt: p.tilt })
            .collect()
    } else {
        let per = doc.layout.per_page();
        let rects = cells(w, h, doc.layout, doc.margin_mm);
        let on_page = slots(doc).into_iter().skip(page * per).take(per);
        on_page.zip(rects).map(|(photo, rect)| Cell { rect, photo, item: None, tilt: 0.0 }).collect()
    };
    Ok(PhotoPage { w_mm: w, h_mm: h, cells })
}

/// The photo as one cell shows it: in the free layout every print has its own turn and crop.
pub fn shown<'a>(doc: &'a Doc, cell: &Cell) -> Cow<'a, Photo> {
    let photo = &doc.photos[cell.photo];
    match cell.item.and_then(|i| doc.placements.get(i)) {
        Some(p) => Cow::Owned(Photo { rotation: p.rotation, fit: Fit::Fill, zoom: p.zoom, cx: p.cx, cy: p.cy, ..photo.clone() }),
        None => Cow::Borrowed(photo),
    }
}

/// The turn a photo ends up with: the user's, plus 90° if `auto` and that suits the cell
/// better. Sizes are (width, height), the photo's before turning.
pub fn final_rotation(rotation: i32, auto: bool, photo: (f64, f64), cell: (f64, f64)) -> i32 {
    let turn = (rotation.rem_euclid(360) / 90) * 90;
    let (w, h) = if turn % 180 == 0 { photo } else { (photo.1, photo.0) };
    let mismatch = w != h && cell.0 != cell.1 && (w > h) != (cell.0 > cell.1);
    if auto && mismatch {
        (turn + 90) % 360
    } else {
        turn
    }
}

impl Placement {
    /// The upright box around the print, which is larger than the print if it's tilted.
    pub fn bounds(&self) -> Rect {
        let (sin, cos) = self.tilt.to_radians().sin_cos();
        let w = self.w * cos.abs() + self.h * sin.abs();
        let h = self.w * sin.abs() + self.h * cos.abs();
        Rect { x: self.x + (self.w - w) / 2.0, y: self.y + (self.h - h) / 2.0, w, h }
    }
}

/// Which prints [`arrange`] may move. None of them ever changes size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Move {
    /// Those that can't be seen any more.
    Lost,
    /// Those that stick out of the paper, because it isn't the one they were placed on.
    Outside,
    /// All of them: lay everything out again, side by side.
    All,
}

/// Placements for the free layout. Coming from a grid layout, the prints stay exactly
/// where they are. After that this keeps them in step with the photos' copies: surplus
/// prints go, missing ones get a free spot, and those `moves` stands for find a new place.
///
/// `aspects` holds the width / height of each photo.
pub fn arrange(doc: &Doc, aspects: &[f32], moves: Move) -> Result<Vec<Placement>, String> {
    let (w, h) = page_size(doc)?;
    let aspect = |i: usize| aspects.get(i).copied().filter(|a| a.is_finite() && *a > 0.0).unwrap_or(1.5);
    if doc.layout != Layout::Free {
        return from_grid(doc, aspect);
    }

    let mut used = vec![0; doc.photos.len()];
    let mut out: Vec<Placement> = Vec::new();
    for p in &doc.placements {
        let Some(photo) = doc.photos.get(p.photo) else { continue };
        if used[p.photo] < copies(photo) {
            used[p.photo] += 1;
            out.push(p.clone());
        }
    }

    let mut sheets = Sheets { w, h, margin: doc.margin_mm.max(MIN_BORDER_MM), pages: Vec::new() };
    let settled = match moves {
        Move::Lost => out.iter().map(|p| on_paper(p, w, h)).collect(),
        Move::Outside => sheets.pull_in(&mut out),
        Move::All => vec![false; out.len()],
    };
    out.iter().zip(&settled).filter(|(_, s)| **s).for_each(|(p, _)| sheets.occupy(p));
    out.iter_mut().zip(&settled).filter(|(_, s)| !**s).for_each(|(p, _)| sheets.place(p));
    for (i, photo) in doc.photos.iter().enumerate() {
        for _ in used[i]..copies(photo) {
            let mut p = match out.iter().rev().find(|p| p.photo == i) {
                Some(twin) => twin.clone(),
                None => new_print(i, photo, aspect(i), sheets.printable()),
            };
            sheets.place(&mut p);
            out.push(p);
        }
    }

    // No blank sheets in between.
    let mut pages: Vec<usize> = out.iter().map(|p| p.page).collect();
    pages.sort_unstable();
    pages.dedup();
    for p in &mut out {
        p.page = pages.binary_search(&p.page).unwrap_or(0);
    }
    Ok(out)
}

fn from_grid(doc: &Doc, aspect: impl Fn(usize) -> f32) -> Result<Vec<Placement>, String> {
    let mut out = Vec::new();
    for page in 0..page_count(doc) {
        for cell in photo_page(doc, page)?.cells {
            let photo = &doc.photos[cell.photo];
            let Rect { x, y, w, h } = cell.rect;
            let a = aspect(cell.photo);
            let rotation = final_rotation(photo.rotation, doc.auto_rotate, (a as f64, 1.0), (w as f64, h as f64));
            let a = if rotation % 180 == 0 { a } else { 1.0 / a };
            out.push(match photo.fit {
                Fit::Fill => Placement { photo: cell.photo, page, x, y, w, h, tilt: 0.0, rotation, zoom: photo.zoom, cx: photo.cx, cy: photo.cy },
                Fit::Fit => {
                    let (fw, fh) = if a > w / h { (w, w / a) } else { (h * a, h) };
                    Placement { photo: cell.photo, page, x: x + (w - fw) / 2.0, y: y + (h - fh) / 2.0, w: fw, h: fh, rotation, ..Default::default() }
                }
            });
        }
    }
    Ok(out)
}

/// A photo's first print: uncropped, as large as fits a 10 × 15 cm print and the paper.
fn new_print(index: usize, photo: &Photo, aspect: f32, (pw, ph): (f32, f32)) -> Placement {
    let rotation = final_rotation(photo.rotation, false, (1.0, 1.0), (1.0, 1.0));
    let a = if rotation % 180 == 0 { aspect } else { 1.0 / aspect };
    let (bw, bh) = if a >= 1.0 { (150.0f32, 100.0f32) } else { (100.0, 150.0) };
    let w = bw.min(pw).min(bh.min(ph) * a);
    Placement { photo: index, w, h: w / a, rotation, ..Default::default() }
}

fn on_paper(p: &Placement, w: f32, h: f32) -> bool {
    let shows = |start: f32, len: f32, paper: f32| (start + len).min(paper) - start.max(0.0) >= MIN_VISIBLE_MM.min(len) - EPS;
    let r = p.bounds();
    shows(r.x, r.w, w) && shows(r.y, r.h, h)
}

/// The sheets being filled, for finding free spots.
struct Sheets {
    w: f32,
    h: f32,
    margin: f32,
    pages: Vec<Vec<Rect>>,
}

impl Sheets {
    fn printable(&self) -> (f32, f32) {
        (self.w - 2.0 * self.margin, self.h - 2.0 * self.margin)
    }

    /// How far something has to move to be on the paper: to the nearest place inside the
    /// margins, or centred along a side it's too big for.
    fn pull(&self, r: Rect) -> (f32, f32) {
        let along = |start: f32, len: f32, paper: f32| {
            let last = paper - self.margin - len;
            if start >= -EPS && start + len <= paper + EPS {
                0.0
            } else if last < self.margin {
                (paper - len) / 2.0 - start
            } else {
                start.clamp(self.margin, last) - start
            }
        };
        (along(r.x, r.w, self.w), along(r.y, r.h, self.h))
    }

    /// Brings back prints that stick out of the paper: a sheet's prints together if there's
    /// room, so they stay as arranged, otherwise each by itself. Tells which ones have a place;
    /// the others would have covered a print they didn't cover before.
    fn pull_in(&self, prints: &mut [Placement]) -> Vec<bool> {
        let shift = |p: &mut Placement, (dx, dy): (f32, f32)| (p.x, p.y) = (p.x + dx, p.y + dy);
        let (pw, ph) = self.printable();
        for page in 0..prints.iter().map(|p| p.page + 1).max().unwrap_or(0) {
            let all = prints.iter().filter(|p| p.page == page).map(Placement::bounds).reduce(Rect::union);
            if let Some(all) = all.filter(|r| r.w <= pw + EPS && r.h <= ph + EPS) {
                prints.iter_mut().filter(|p| p.page == page).for_each(|p| shift(p, self.pull(all)));
            }
        }
        let was: Vec<Rect> = prints.iter().map(Placement::bounds).collect();
        let mut settled: Vec<bool> = was.iter().map(|r| self.pull(*r) == (0.0, 0.0)).collect();
        for i in 0..prints.len() {
            if settled[i] {
                continue;
            }
            let mut p = prints[i].clone();
            shift(&mut p, self.pull(was[i]));
            let covers = |j: usize| settled[j] && prints[j].page == p.page && p.bounds().overlaps(&prints[j].bounds()) && !was[i].overlaps(&was[j]);
            settled[i] = !(0..prints.len()).any(covers);
            if settled[i] {
                prints[i] = p;
            }
        }
        settled
    }

    fn occupy(&mut self, p: &Placement) {
        if self.pages.len() <= p.page {
            self.pages.resize(p.page + 1, Vec::new());
        }
        self.pages[p.page].push(p.bounds());
    }

    /// Moves `p` to the first free spot in reading order, on a new sheet if there's none.
    fn place(&mut self, p: &mut Placement) {
        let r = p.bounds();
        let spot = (0..self.pages.len()).find_map(|i| self.free_spot(i, r.w, r.h).map(|at| (i, at)));
        let (page, (x, y)) = spot.unwrap_or_else(|| (self.pages.len(), self.first_spot(r.w, r.h)));
        (p.page, p.x, p.y) = (page, x + (r.w - p.w) / 2.0, y + (r.h - p.h) / 2.0);
        self.occupy(p);
    }

    /// Top left on an empty sheet; centred along a side the print is too big for.
    fn first_spot(&self, w: f32, h: f32) -> (f32, f32) {
        let start = |len: f32, paper: f32| if len > paper - 2.0 * self.margin + EPS { (paper - len) / 2.0 } else { self.margin };
        (start(w, self.w), start(h, self.h))
    }

    fn free_spot(&self, page: usize, w: f32, h: f32) -> Option<(f32, f32)> {
        let taken = &self.pages[page];
        if taken.is_empty() {
            return Some(self.first_spot(w, h));
        }
        // Prints line up with the margin or with a neighbour, so only those corners matter.
        let corners = |after: fn(&Rect) -> f32| {
            let mut at: Vec<f32> = std::iter::once(self.margin).chain(taken.iter().map(|r| after(r) + GAP_MM)).collect();
            at.sort_unstable_by(f32::total_cmp);
            at
        };
        let (xs, ys) = (corners(|r| r.x + r.w), corners(|r| r.y + r.h));
        let inside = |start: f32, len: f32, paper: f32| start >= self.margin - EPS && start + len <= paper - self.margin + EPS;
        let clear = |a: f32, alen: f32, b: f32, blen: f32| a + alen + GAP_MM <= b + EPS || b + blen + GAP_MM <= a + EPS;
        ys.iter()
            .flat_map(|&y| xs.iter().map(move |&x| (x, y)))
            .filter(|&(x, y)| inside(x, w, self.w) && inside(y, h, self.h))
            .find(|&(x, y)| taken.iter().all(|t| clear(x, w, t.x, t.w) || clear(y, h, t.y, t.h)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with(n: usize, layout: Layout) -> Doc {
        Doc {
            layout,
            photos: (0..n).map(|i| Photo { path: format!("{i}.jpg"), ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    fn any_overlap(ps: &[Placement]) -> bool {
        ps.iter().enumerate().any(|(i, a)| ps[i + 1..].iter().any(|b| a.page == b.page && a.bounds().overlaps(&b.bounds())))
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

    #[test]
    fn free_layout_starts_from_the_grid_on_screen() {
        let mut d = Doc { paper: "a4".into(), ..doc_with(5, Layout::Four) };
        d.photos[1].fit = Fit::Fit;
        d.photos[2].zoom = 2.0;
        let grid = photo_page(&d, 0).unwrap().cells;
        // Photo 0 is landscape: it was auto-rotated into the portrait cell and stays that way.
        let ps = arrange(&d, &[1.5, 1.0, 0.75, 0.75, 0.75], Move::Lost).unwrap();
        assert_eq!(ps.len(), 5);
        assert_eq!((ps[0].bounds(), ps[0].rotation), (grid[0].rect, 90));
        assert!((ps[1].w - ps[1].h).abs() < 0.01 && ps[1].w <= grid[1].rect.w, "whole photo: just the photo, not its white bars");
        assert_eq!((ps[2].bounds(), ps[2].zoom, ps[2].rotation), (grid[2].rect, 2.0, 0));
        assert_eq!(ps[4].page, 1);
    }

    #[test]
    fn landscape_turns_the_page_not_the_paper() {
        let mut d = Doc { paper: "a4".into(), landscape: true, ..doc_with(1, Layout::Two) };
        assert_eq!((page_size(&d).unwrap(), paper_size(&d).unwrap()), ((297.0, 210.0), (210.0, 297.0)));
        let cells = photo_page(&d, 0).unwrap().cells;
        assert!(cells[0].rect.h > cells[0].rect.w, "two portrait cells side by side");
        d.mode = Mode::Disc;
        assert_eq!(page_size(&d).unwrap(), (120.0, 120.0));
    }

    #[test]
    fn tilted_prints_take_the_room_they_need() {
        let p = Placement { x: 50.0, y: 50.0, w: 100.0, h: 50.0, tilt: 30.0, ..Default::default() };
        let r = p.bounds();
        assert!((r.w - 111.6).abs() < 0.1 && (r.h - 93.3).abs() < 0.1, "{r:?}");
        assert!((r.x + r.w / 2.0 - 100.0).abs() < 0.01 && (r.y + r.h / 2.0 - 75.0).abs() < 0.01, "same centre");
        // Upright this one would clear the margin; its corners don't.
        let mut d = Doc { paper: "a4".into(), placements: vec![Placement { x: 5.0, ..p }], ..doc_with(1, Layout::Free) };
        assert!(reaches_edge(&d));
        d.photos[0].copies = 4;
        let ps = arrange(&d, &[2.0], Move::All).unwrap();
        assert!(!any_overlap(&ps) && ps.iter().all(|p| p.tilt == 30.0 && p.bounds().x > 2.9));
    }

    #[test]
    fn copies_add_and_remove_prints() {
        let mut d = Doc { paper: "a4".into(), ..doc_with(1, Layout::Free) };
        d.photos[0].copies = 6;
        d.placements = vec![Placement { x: 20.0, y: 30.0, w: 35.0, h: 45.0, ..Default::default() }];
        d.placements = arrange(&d, &[0.75], Move::Lost).unwrap();
        assert_eq!(d.placements.len(), 6);
        assert_eq!((d.placements[0].x, d.placements[0].y), (20.0, 30.0), "the first one isn't moved");
        assert!(d.placements.iter().all(|p| (p.w, p.h, p.page) == (35.0, 45.0, 0)), "copies share the size");
        assert!(!any_overlap(&d.placements));
        assert_eq!(print_count(&d), 6);
        d.photos[0].copies = 2;
        assert_eq!(arrange(&d, &[0.75], Move::Lost).unwrap(), d.placements[..2]);
        d.photos[0].copies = 0;
        assert!(arrange(&d, &[0.75], Move::Lost).unwrap().is_empty());
    }

    #[test]
    fn full_sheets_spill_onto_new_ones() {
        let mut d = Doc { paper: "4x6".into(), ..doc_with(1, Layout::Free) };
        d.photos[0].copies = 9;
        d.placements = vec![Placement { x: 3.0, y: 3.0, w: 45.0, h: 60.0, ..Default::default() }];
        let ps = arrange(&d, &[0.75], Move::Lost).unwrap();
        assert_eq!(ps.iter().map(|p| p.page).collect::<Vec<_>>(), [0, 0, 0, 0, 1, 1, 1, 1, 2]);
        assert!(!any_overlap(&ps));
        assert!(ps.iter().all(|p| p.x >= 2.9 && p.x + p.w <= 98.7 && p.y >= 2.9 && p.y + p.h <= 149.5));
    }

    #[test]
    fn new_photos_keep_their_shape_and_fit_the_paper() {
        for (paper, aspect) in [("a4", 0.75), ("a4", 1.5), ("4x6", 0.75), ("4x6", 1.5), ("3.5x5", 3.0)] {
            let d = Doc { paper: paper.into(), ..doc_with(1, Layout::Free) };
            let p = &arrange(&d, &[aspect], Move::Lost).unwrap()[0];
            let (w, h) = page_size(&d).unwrap();
            assert!((p.w / p.h - aspect).abs() < 0.01, "{paper} {aspect}: {p:?}");
            assert!(p.x + p.w <= w - 2.9 && p.y + p.h <= h - 2.9 && p.w <= 150.1 && p.h <= 150.1, "{paper} {aspect}: {p:?}");
        }
    }

    #[test]
    fn prints_off_the_paper_come_back_and_blank_sheets_go() {
        let mut d = Doc { paper: "4x6".into(), ..doc_with(3, Layout::Free) };
        let at = |photo, page, x, y| Placement { photo, page, x, y, w: 60.0, h: 60.0, ..Default::default() };
        // The second print was laid out on A4; sheet 2 is empty.
        d.placements = vec![at(0, 0, 3.0, 3.0), at(1, 0, 140.0, 200.0), at(2, 2, -20.0, 5.0)];
        let ps = arrange(&d, &[1.0; 3], Move::Lost).unwrap();
        assert_eq!((ps[0].page, ps[0].x), (0, 3.0));
        assert!(on_paper(&ps[1], 101.6, 152.4) && !any_overlap(&ps));
        assert_eq!((ps[2].page, ps[2].x), (1, -20.0), "partly off the edge is a choice, so it stays");
    }

    #[test]
    fn prints_stay_on_the_paper_when_it_changes() {
        let at = |photo, x, y, w, h| Placement { photo, x, y, w, h, ..Default::default() };
        let mut d = Doc { paper: "a4".into(), landscape: true, ..doc_with(1, Layout::Free) };
        let place = |d: &Doc| arrange(d, &[1.0; 9], Move::Outside).unwrap();
        // Low on a portrait page, now landscape: just far enough up.
        d.placements = vec![at(0, 10.0, 140.0, 90.0, 135.0)];
        assert_eq!(place(&d), [at(0, 10.0, 72.0, 90.0, 135.0)]);
        // On the paper it stays, even at the very edge.
        d.placements = vec![at(0, 0.0, 0.0, 90.0, 135.0)];
        assert_eq!(place(&d), d.placements);
        // Several move together, overlaps and all.
        d.photos = vec![d.photos[0].clone(); 3];
        d.placements = vec![at(0, 20.0, 100.0, 80.0, 60.0), at(1, 90.0, 150.0, 80.0, 60.0), at(2, 20.0, 170.0, 50.0, 50.0)];
        assert_eq!(place(&d).iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), [(20.0, 87.0), (90.0, 137.0), (20.0, 157.0)]);
        // No room for that on 4 x 6: nothing covers what it didn't, nothing hangs out, all sizes stay.
        (d.paper, d.landscape) = ("4x6".into(), false);
        d.placements = vec![at(0, 5.0, 5.0, 80.0, 60.0), at(1, 100.0, 5.0, 80.0, 60.0), at(2, 5.0, 200.0, 80.0, 90.0)];
        let ps = place(&d);
        assert_eq!((ps[0].x, ps[0].y, ps[0].page), (5.0, 5.0, 0));
        assert!(!any_overlap(&ps) && ps.iter().zip(&d.placements).all(|(a, b)| (a.w, a.h) == (b.w, b.h)), "{ps:?}");
        assert!(ps.iter().map(Placement::bounds).all(|r| r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= 101.6 && r.y + r.h <= 152.4), "{ps:?}");
        // Too big for the paper: centred, with its caption still on it.
        d.photos.truncate(2);
        d.placements = vec![at(0, 0.0, 0.0, 210.0, 297.0), at(1, 20.0, 20.0, 50.0, 20.0)];
        let ps = place(&d);
        assert!((ps[0].x + 54.2).abs() < 0.01 && ps.iter().all(|p| p.page == 0) && ps[1] == d.placements[1], "{ps:?}");
    }

    #[test]
    fn tidy_keeps_sizes_and_removes_overlaps() {
        let mut d = Doc { paper: "a4".into(), ..doc_with(4, Layout::Free) };
        d.placements = (0..4).map(|i| Placement { photo: i, x: 50.0, y: 50.0, w: 90.0, h: 60.0 + i as f32, ..Default::default() }).collect();
        assert!(any_overlap(&d.placements));
        let ps = arrange(&d, &[1.5; 4], Move::All).unwrap();
        assert!(!any_overlap(&ps) && ps.iter().all(|p| p.page == 0));
        assert!(ps.iter().zip(&d.placements).all(|(a, b)| (a.w, a.h, a.photo) == (b.w, b.h, b.photo)));
    }

    #[test]
    fn only_prints_near_the_edge_need_a_borderless_page() {
        let mut d = Doc { paper: "a4".into(), margin_mm: 2.963, ..doc_with(1, Layout::Free) };
        for (x, y, w, edge) in [(3.0, 3.0, 100.0, false), (2.963, 3.0, 100.0, false), (0.0, 50.0, 100.0, true), (50.0, 50.0, 158.0, true), (50.0, 200.0, 50.0, true)] {
            d.placements = vec![Placement { x, y, w, h: 95.0, ..Default::default() }];
            assert_eq!(reaches_edge(&d), edge, "{x} {y} {w}");
        }
        assert!(reaches_edge(&doc_with(1, Layout::Borderless)));
        assert!(!reaches_edge(&doc_with(1, Layout::Bordered)));
    }
}
