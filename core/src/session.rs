//! What the interface can ask for, apart from windows and dialogs. The app's commands only pass
//! questions on to here, and so do the interface's tests, which therefore run the same code.

use crate::color::{Output, Space};
use crate::cups::{self, Colors, OptionSource, Plan, PrinterDetails};
use crate::editor::{Editor, Histogram, Show, View};
use crate::heal::healed;
use crate::imaging::{self, ProxyCache, SourceImage};
use crate::job::{self, Target};
use crate::layout;
use crate::model::{Adjust, Doc, Photo, Spot};
use crate::paper_profile::PaperProfile;
use crate::ppd::Ppd;
use crate::render::{self, CellInfo, RenderOptions};
use crate::text::Fonts;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

type Res<T> = Result<T, String>;

/// Everything that's kept between two questions.
pub struct Session {
    /// Downsized photos for fast previews.
    proxies: Mutex<ProxyCache>,
    /// The photo being edited.
    editor: Mutex<Option<Editor>>,
    /// Colour profiles of papers, by file.
    profiles: Mutex<HashMap<String, Arc<PaperProfile>>>,
    fonts: Mutex<Fonts>,
    /// Parsed driver options per printer queue.
    drivers: Mutex<HashMap<String, (Ppd, OptionSource)>>,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            proxies: Mutex::new(ProxyCache::new(24, 2048)),
            editor: Mutex::default(),
            profiles: Mutex::default(),
            fonts: Mutex::default(),
            drivers: Mutex::default(),
        }
    }
}

/// A panic while answering one question must not wedge every later one.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Serialize)]
pub struct PhotoMeta {
    pub path: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub thumb: String,
    /// Why it can't be opened.
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct Preview {
    pub pages: usize,
    pub page: usize,
    pub w_mm: f32,
    pub h_mm: f32,
    pub image: String,
    pub cells: Vec<CellInfo>,
}

#[derive(Serialize)]
pub struct Edited {
    pub image: String,
    pub histogram: Histogram,
    /// False until the full-size photo is loaded.
    pub sharp: bool,
}

#[derive(Deserialize)]
pub struct PrintRequest {
    pub printer: String,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    #[serde(default = "one")]
    pub copies: u32,
    #[serde(default)]
    pub colors: Colors,
    /// See [`Target::Printer`].
    #[serde(default)]
    pub lighter: f32,
}

fn one() -> u32 {
    1
}

/// A finished print job.
pub struct Job {
    pub pdf: Vec<u8>,
    /// Of its pages, in mm.
    pub page_mm: (f32, f32),
    pub plan: Plan,
}

// ---------------------------------------------------------------- printers

impl Session {
    /// The UI rig uses the usual planning, proofing and PDF paths with a printer kept in memory.
    #[cfg(any(test, feature = "test-printer"))]
    pub fn with_test_printer(name: &str) -> Self {
        use crate::ppd::{self, PageSize};

        let mut driver = ppd::parse(ppd::SAMPLE_EPSON);
        // The parser tests deliberately use a PPD without these sizes.
        for id in ["5x7", "3.5x5", "letter", "a6"] {
            let p = crate::paper::find(id).unwrap();
            driver.sizes.push(PageSize {
                key: id.into(), label: p.name.into(), w_mm: p.w_mm, h_mm: p.h_mm,
                margins_mm: [3.0; 4], borderless_scale: 1.0,
            });
        }
        // Use only the in-memory profile, never the example file paths from the PPD.
        let profile = "Photo Glossy";
        driver.profiles = vec![(profile.into(), profile.into())];

        let session = Self::default();
        lock(&session.drivers).insert(name.into(), (driver, OptionSource::Ppd));
        lock(&session.profiles).insert(profile.into(), Arc::new(crate::paper_profile::tests::sample()));
        session
    }

    /// The driver's options; `refresh` reads them again.
    fn driver(&self, printer: &str, refresh: bool) -> (Ppd, OptionSource) {
        if !refresh {
            if let Some(d) = lock(&self.drivers).get(printer) {
                return d.clone();
            }
        }
        let d = cups::load_ppd(printer);
        lock(&self.drivers).insert(printer.to_string(), d.clone());
        d
    }

    pub fn printer_details(&self, name: &str, refresh: bool) -> PrinterDetails {
        let (ppd, source) = self.driver(name, refresh);
        cups::details(name, &ppd, source)
    }

    /// The exact options a print would send (shown in the UI before printing).
    pub fn plan(&self, doc: &Doc, printer: &str, options: &BTreeMap<String, String>, colors: Colors) -> Plan {
        cups::plan(&self.driver(printer, false).0, doc, options, colors)
    }

    fn profile(&self, file: &str) -> Res<Arc<PaperProfile>> {
        if let Some(p) = lock(&self.profiles).get(file) {
            return Ok(p.clone());
        }
        let p = Arc::new(PaperProfile::open(Path::new(file))?);
        lock(&self.profiles).insert(file.to_string(), p.clone());
        Ok(p)
    }

    /// Renders all sheets at full resolution, the way the printer needs them.
    pub fn job(&self, doc: &Doc, request: &PrintRequest) -> Res<Job> {
        let plan = self.plan(doc, &request.printer, &request.options, request.colors);
        let output = match (&plan.colors, &plan.profile) {
            (Colors::Screen, Some(file)) => Output::Ink(self.profile(file)?),
            _ => Output::Space(Space::AdobeRgb),
        };
        let target = Target::Printer { mount: plan.mount, output, lighter: request.lighter };
        let pdf = job::build_pdf(doc, &mut lock(&self.fonts), plan.dpi, &target)?;
        Ok(Job { pdf, page_mm: target.page_mm(doc)?, plan })
    }

    /// The sheets as a file to keep.
    pub fn pdf(&self, doc: &Doc) -> Res<Vec<u8>> {
        job::build_pdf(doc, &mut lock(&self.fonts), job::PRINT_DPI, &Target::File)
    }
}

// ------------------------------------------------------------------ photos

/// The photos in a folder, by name. Many cameras save each photo twice, as RAW and as JPEG:
/// then only the finished picture counts.
fn photos_in(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).map(|dir| dir.filter_map(|e| Some(e.ok()?.path())).collect()).unwrap_or_default();
    files.sort();
    let pictures: Vec<PathBuf> = files.iter().filter(|f| imaging::is_picture(f)).map(|f| f.with_extension("")).collect();
    files.retain(|f| imaging::is_picture(f) || (imaging::is_raw(f) && !pictures.contains(&f.with_extension(""))));
    files
}

impl Session {
    fn proxy(&self, path: &str) -> Res<SourceImage> {
        let max_edge = {
            let mut cache = lock(&self.proxies);
            if let Some(s) = cache.get(path) {
                return Ok(s);
            }
            cache.max_edge()
        };
        let s = imaging::load(Path::new(path), Some(max_edge))?;
        lock(&self.proxies).insert(path, s.clone());
        Ok(s)
    }

    /// The same with the photo's spots removed.
    fn clean_proxy(&self, photo: &Photo) -> Res<SourceImage> {
        let plain = self.proxy(&photo.path)?;
        if photo.adjust.spots.is_empty() {
            return Ok(plain);
        }
        let key = format!("{} {:?}", photo.path, photo.adjust.spots);
        if let Some(s) = lock(&self.proxies).get(&key) {
            return Ok(s);
        }
        let clean = healed(plain, &photo.adjust.spots);
        lock(&self.proxies).insert(&key, clean.clone());
        Ok(clean)
    }

    /// Decodes (in parallel) and returns thumbnails. Folders are expanded one level.
    pub fn load_photos(&self, paths: &[String]) -> Vec<PhotoMeta> {
        let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).flat_map(|p| if p.is_dir() { photos_in(&p) } else { vec![p] }).collect();
        let next = AtomicUsize::new(0);
        let results: Vec<Mutex<Option<PhotoMeta>>> = files.iter().map(|_| Mutex::new(None)).collect();
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(i) else { break };
                    let path = file.to_string_lossy().into_owned();
                    let name = imaging::file_name(file);
                    let meta = match self.proxy(&path).and_then(|s| Ok((imaging::thumbnail(&s.img, 320)?, s))) {
                        Ok((thumb, s)) => PhotoMeta { path, name, width: s.orig_w, height: s.orig_h, thumb, error: None },
                        Err(e) => PhotoMeta { path, name, width: 0, height: 0, thumb: String::new(), error: Some(e) },
                    };
                    *lock(&results[i]) = Some(meta);
                });
            }
        });
        results.into_iter().filter_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
    }

    /// For the screen: the photo itself or, given a paper's profile, what it looks like on that.
    fn screen(&self, proof: Option<&str>) -> Res<Output> {
        Ok(match proof {
            Some(file) => Output::Proof(self.profile(file)?),
            None => Output::Space(Space::DisplayP3),
        })
    }

    /// `proof` is the profile of a paper, to see the page as it will look on that.
    pub fn preview(&self, doc: &Doc, page: usize, max_px: u32, proof: Option<&str>) -> Res<Preview> {
        let pages = layout::page_count(doc);
        let page = page.min(pages - 1);
        let (w_mm, h_mm) = layout::page_size(doc)?;
        let dpi = max_px.clamp(200, 2400) as f32 / (w_mm.max(h_mm) / 25.4);
        let opts = RenderOptions { dpi, preview: true, hq: false };
        let mut src = |p: &Photo| self.clean_proxy(p);
        let r = render::render_page(doc, page, &opts, &mut src, &mut lock(&self.fonts))?;
        let image = imaging::data_url(&r.image, &self.screen(proof)?, 90)?;
        Ok(Preview { pages, page, w_mm, h_mm, image, cells: r.cells })
    }

    /// The library's picture of an edited photo.
    pub fn edited_thumb(&self, photo: Photo) -> Res<String> {
        let source = self.clean_proxy(&photo)?;
        let (w, h) = (source.img.width() as f32, source.img.height() as f32);
        let k = 320.0 / w.max(h);
        let view = View { part: [0.0, 0.0, 1.0, 1.0], size: [(w * k) as u32, (h * k) as u32], crop: [0.0, 0.0, 1.0, 1.0], mm: 150.0, show: Show::Photo };
        let adjust = Adjust { spots: Vec::new(), ..photo.adjust };
        Ok(Editor::new(&photo.path, source).show(&adjust, &view, &Output::Space(Space::DisplayP3))?.0)
    }
}

// ----------------------------------------------------------------- editing

impl Session {
    /// Runs `work` on the editor for this photo, starting with the preview-size version.
    fn edit<T>(&self, path: &str, work: impl FnOnce(&mut Editor) -> T) -> Res<T> {
        let mut slot = lock(&self.editor);
        if slot.as_ref().is_none_or(|e| e.path != path) {
            *slot = Some(Editor::new(path, self.proxy(path)?));
        }
        Ok(work(slot.as_mut().expect("just made sure")))
    }

    pub fn edit_show(&self, photo: &Photo, view: &View, proof: Option<&str>) -> Res<Edited> {
        let output = self.screen(proof)?;
        let (shown, sharp) = self.edit(&photo.path, |e| (e.show(&photo.adjust, view, &output), e.is_full_size()))?;
        let (image, histogram) = shown?;
        Ok(Edited { image, histogram, sharp })
    }

    /// Loads the full-size photo, which takes a moment. Until then the editor shows a smaller one.
    pub fn edit_open(&self, path: &str) -> Res<()> {
        if self.edit(path, |e| e.is_full_size())? {
            return Ok(());
        }
        let photo = imaging::load(Path::new(path), None)?;
        // Unless another photo was opened in the meantime.
        if let Some(e) = lock(&self.editor).as_mut().filter(|e| e.path == path) {
            e.sharpen(photo);
        }
        Ok(())
    }

    pub fn edit_close(&self) {
        *lock(&self.editor) = None;
    }

    pub fn edit_auto(&self, photo: &Photo) -> Res<Adjust> {
        self.edit(&photo.path, |e| e.auto(&photo.adjust))
    }

    /// The white balance that makes the colour at (x, y) neutral.
    pub fn edit_neutral(&self, path: &str, x: f32, y: f32) -> Res<(f32, f32)> {
        self.edit(path, |e| e.neutralise(x, y))
    }

    /// Where to take the cover for a new spot from.
    pub fn edit_cover(&self, path: &str, spot: &Spot, others: &[Spot]) -> Res<[f32; 2]> {
        self.edit(path, |e| e.cover(spot, others))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_printer_can_proof_glossy_but_not_plain_paper() {
        let session = Session::with_test_printer("test");
        let plan = |media: &str| session.plan(&Doc::default(), "test",
            &BTreeMap::from([("EPIJ_Medi".into(), media.into())]), Colors::Screen);
        let glossy = plan("145");
        assert_eq!(glossy.colors, Colors::Screen);
        assert!(matches!(session.screen(glossy.profile.as_deref()), Ok(Output::Proof(_))));
        assert_eq!(plan("0").colors, Colors::Printer);
    }

    #[test]
    fn folders_count_each_photo_once() {
        let dir = std::env::temp_dir().join("printery-test-folder");
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["DSC2.ARW", "DSC1.ARW", "DSC1.JPG", "b.heic", "notes.txt"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let names: Vec<String> = photos_in(&dir).iter().map(|f| imaging::file_name(f)).collect();
        assert_eq!(names, ["DSC1.JPG", "DSC2.ARW", "b.heic"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_photo_that_cannot_be_opened_says_why() {
        let metas = Session::default().load_photos(&["/not/there/IMG_1.jpg".into()]);
        assert_eq!((metas[0].name.as_str(), metas[0].width), ("IMG_1.jpg", 0));
        assert!(metas[0].error.as_ref().is_some_and(|e| e.contains("can’t be found")));
    }
}
