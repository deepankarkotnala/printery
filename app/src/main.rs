// No console window on Windows release builds (development only; the target is macOS).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos;

use lustre_core::color::{Output, Space};
use lustre_core::cups::{self, Colors, OptionSource, Plan, PrinterDetails, PrinterInfo};
use lustre_core::editor::{Editor, Histogram, Show, View};
use lustre_core::heal::healed;
use lustre_core::imaging::{self, ProxyCache, SourceImage};
use lustre_core::job::Target;
use lustre_core::model::{Adjust, Doc, Mode, Photo, Placement, Spot};
use lustre_core::paper_profile::PaperProfile;
use lustre_core::ppd::Ppd;
use lustre_core::render::{self, CellInfo, RenderOptions};
use lustre_core::text::Fonts;
use lustre_core::{job, layout, paper};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Res<T> = Result<T, String>;

struct AppState {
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

/// A panic in one command must not wedge every later one.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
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

    fn profile(&self, file: &str) -> Res<Arc<PaperProfile>> {
        if let Some(p) = lock(&self.profiles).get(file) {
            return Ok(p.clone());
        }
        let p = Arc::new(PaperProfile::open(Path::new(file))?);
        lock(&self.profiles).insert(file.to_string(), p.clone());
        Ok(p)
    }

    /// For the screen: the photo itself or, given a paper's profile, what it looks like on that.
    fn screen(&self, proof: Option<&str>) -> Res<Output> {
        Ok(match proof {
            Some(file) => Output::Proof(self.profile(file)?),
            None => Output::Space(Space::DisplayP3),
        })
    }

    /// For the printer, as planned.
    fn target(&self, plan: &Plan, lighter: f32) -> Res<Target> {
        let output = match (&plan.colors, &plan.profile) {
            (Colors::Screen, Some(file)) => Output::Ink(self.profile(file)?),
            _ => Output::Space(Space::AdobeRgb),
        };
        Ok(Target::Printer { mount: plan.mount, output, lighter })
    }

    /// Runs `work` on the editor for this photo, starting with the preview-size version.
    fn edit<T>(&self, path: &str, work: impl FnOnce(&mut Editor) -> T) -> Res<T> {
        let mut slot = lock(&self.editor);
        if slot.as_ref().is_none_or(|e| e.path != path) {
            *slot = Some(Editor::new(path, self.proxy(path)?));
        }
        Ok(work(slot.as_mut().expect("just made sure")))
    }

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

    fn build_pdf(&self, doc: &Doc, dpi: f32, target: &Target) -> Res<Vec<u8>> {
        job::build_pdf(doc, &mut lock(&self.fonts), dpi, target)
    }
}

fn job_title(doc: &Doc) -> String {
    match doc.mode {
        Mode::Disc => "Lustre - CD-DVD label".into(),
        Mode::Photos => {
            let paper = paper::find(&doc.paper).map_or(doc.paper.as_str(), |p| p.id);
            let n = layout::print_count(doc);
            format!("Lustre - {n} photo{} on {paper}", if n == 1 { "" } else { "s" })
        }
    }
}

fn temp_pdf() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    std::env::temp_dir().join(format!("lustre-{stamp}.pdf"))
}

// ---------------------------------------------------------------- printers

#[tauri::command(rename_all = "snake_case")]
async fn list_printers() -> Res<Vec<PrinterInfo>> {
    cups::list_printers()
}

#[tauri::command(rename_all = "snake_case")]
async fn printer_details(state: State<'_, AppState>, name: String, refresh: Option<bool>) -> Res<PrinterDetails> {
    let (ppd, source) = state.driver(&name, refresh.unwrap_or(false));
    Ok(cups::details(&name, &ppd, source))
}

/// Paper sizes when no printer is selected yet (all marked supported).
#[tauri::command(rename_all = "snake_case")]
async fn papers() -> Res<Vec<cups::PaperSupport>> {
    Ok(cups::details("", &Ppd::default(), OptionSource::None).papers)
}

/// The exact options a print would send (shown in the UI before printing).
#[tauri::command(rename_all = "snake_case")]
async fn plan_options(state: State<'_, AppState>, doc: Doc, printer: String, options: BTreeMap<String, String>, colors: Colors) -> Res<Plan> {
    let (ppd, _) = state.driver(&printer, false);
    Ok(cups::plan(&ppd, &doc, &options, colors))
}

#[tauri::command(rename_all = "snake_case")]
async fn diagnostics(printer: String) -> Res<String> {
    Ok(cups::diagnostics(&printer))
}

#[tauri::command(rename_all = "snake_case")]
async fn job_active(printer: String, job_id: String) -> Res<bool> {
    Ok(cups::job_active(&printer, &job_id))
}

// ------------------------------------------------------------------ photos

#[tauri::command(rename_all = "snake_case")]
async fn pick_photos(app: AppHandle) -> Res<Vec<String>> {
    let picked = app
        .dialog()
        .file()
        .set_title("Add Photos")
        .add_filter("Images", imaging::IMAGE_EXTENSIONS)
        .blocking_pick_files();
    Ok(picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| f.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

#[derive(Serialize)]
struct PhotoMeta {
    path: String,
    name: String,
    width: u32,
    height: u32,
    thumb: String,
    error: Option<String>,
}

/// Decodes (in parallel) and returns thumbnails. Folders are expanded one level.
#[tauri::command(rename_all = "snake_case")]
async fn load_photos(state: State<'_, AppState>, paths: Vec<String>) -> Res<Vec<PhotoMeta>> {
    let mut files: Vec<PathBuf> = Vec::new();
    for p in paths.iter().map(PathBuf::from) {
        if p.is_dir() {
            let mut inner: Vec<PathBuf> = std::fs::read_dir(&p)
                .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|f| imaging::is_image_path(f)).collect())
                .unwrap_or_default();
            inner.sort();
            files.extend(inner);
        } else {
            files.push(p);
        }
    }

    let state: &AppState = &state;
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<PhotoMeta>>> = files.iter().map(|_| Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(file) = files.get(i) else { break };
                let path = file.to_string_lossy().into_owned();
                let meta = match state.proxy(&path).and_then(|s| Ok((imaging::thumbnail(&s.img, 320)?, s))) {
                    Ok((thumb, s)) => PhotoMeta { name: imaging::file_name(file), width: s.orig_w, height: s.orig_h, thumb, error: None, path },
                    Err(e) => PhotoMeta { name: imaging::file_name(file), width: 0, height: 0, thumb: String::new(), error: Some(e), path },
                };
                *lock(&results[i]) = Some(meta);
            });
        }
    });
    Ok(results.into_iter().filter_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect())
}

/// The prints of the free layout, brought in line with the photos: see [`layout::arrange`].
#[tauri::command(rename_all = "snake_case")]
async fn arrange(doc: Doc, aspects: Vec<f32>, moves: layout::Move) -> Res<Vec<Placement>> {
    layout::arrange(&doc, &aspects, moves)
}

#[derive(Serialize)]
struct Preview {
    pages: usize,
    page: usize,
    w_mm: f32,
    h_mm: f32,
    image: String,
    cells: Vec<CellInfo>,
}

/// `proof` is the profile of a paper, to see the page as it will look on that.
#[tauri::command(rename_all = "snake_case")]
async fn render_preview(state: State<'_, AppState>, doc: Doc, page: usize, max_px: u32, proof: Option<String>) -> Res<Preview> {
    let pages = layout::page_count(&doc);
    let page = page.min(pages - 1);
    let (w_mm, h_mm) = layout::page_size(&doc)?;
    let dpi = max_px.clamp(200, 2400) as f32 / (w_mm.max(h_mm) / 25.4);
    let opts = RenderOptions { dpi, preview: true, hq: false };
    let st: &AppState = &state;
    let mut src = |p: &Photo| st.clean_proxy(p);
    let r = render::render_page(&doc, page, &opts, &mut src, &mut lock(&st.fonts))?;
    let image = imaging::data_url(&r.image, &st.screen(proof.as_deref())?, 90)?;
    Ok(Preview { pages, page, w_mm, h_mm, image, cells: r.cells })
}

// ----------------------------------------------------------------- editing

#[derive(Serialize)]
struct Edited {
    image: String,
    histogram: Histogram,
    /// False until the full-size photo is loaded.
    sharp: bool,
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_show(state: State<'_, AppState>, photo: Photo, view: View, proof: Option<String>) -> Res<Edited> {
    let output = state.screen(proof.as_deref())?;
    let (shown, sharp) = state.edit(&photo.path, |e| (e.show(&photo.adjust, &view, &output), e.is_full_size()))?;
    let (image, histogram) = shown?;
    Ok(Edited { image, histogram, sharp })
}

/// Loads the full-size photo, which takes a moment. Until then the editor shows a smaller one.
#[tauri::command(rename_all = "snake_case")]
async fn edit_open(state: State<'_, AppState>, path: String) -> Res<()> {
    if state.edit(&path, |e| e.is_full_size())? {
        return Ok(());
    }
    let photo = imaging::load(Path::new(&path), None)?;
    // Unless another photo was opened in the meantime.
    if let Some(e) = lock(&state.editor).as_mut().filter(|e| e.path == path) {
        e.sharpen(photo);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_close(state: State<'_, AppState>) -> Res<()> {
    *lock(&state.editor) = None;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_auto(state: State<'_, AppState>, photo: Photo) -> Res<Adjust> {
    state.edit(&photo.path, |e| e.auto(&photo.adjust))
}

/// The white balance that makes the colour at (x, y) neutral.
#[tauri::command(rename_all = "snake_case")]
async fn edit_neutral(state: State<'_, AppState>, path: String, x: f32, y: f32) -> Res<(f32, f32)> {
    state.edit(&path, |e| e.neutralise(x, y))
}

/// Where to take the cover for a new spot from.
#[tauri::command(rename_all = "snake_case")]
async fn edit_cover(state: State<'_, AppState>, path: String, spot: Spot, others: Vec<Spot>) -> Res<[f32; 2]> {
    state.edit(&path, |e| e.cover(&spot, &others))
}

/// The library's picture of an edited photo.
#[tauri::command(rename_all = "snake_case")]
async fn edited_thumb(state: State<'_, AppState>, photo: Photo) -> Res<String> {
    let source = state.clean_proxy(&photo)?;
    let (w, h) = (source.img.width() as f32, source.img.height() as f32);
    let k = 320.0 / w.max(h);
    let view = View { part: [0.0, 0.0, 1.0, 1.0], size: [(w * k) as u32, (h * k) as u32], crop: [0.0, 0.0, 1.0, 1.0], mm: 150.0, show: Show::Photo };
    let adjust = Adjust { spots: Vec::new(), ..photo.adjust };
    Ok(Editor::new(&photo.path, source).show(&adjust, &view, &Output::Space(Space::DisplayP3))?.0)
}

// ---------------------------------------------------------------- printing

#[derive(Deserialize)]
struct PrintRequest {
    printer: String,
    #[serde(default)]
    options: BTreeMap<String, String>,
    #[serde(default = "one")]
    copies: u32,
    #[serde(default)]
    colors: Colors,
    /// See [`Target::Printer`].
    #[serde(default)]
    lighter: f32,
}

fn one() -> u32 {
    1
}

#[derive(Serialize)]
struct PrintResult {
    job_id: String,
    options: BTreeMap<String, String>,
    warnings: Vec<String>,
}

/// Renders at full resolution and hands the PDF to CUPS (`lp`).
#[tauri::command(rename_all = "snake_case")]
async fn print_doc(state: State<'_, AppState>, doc: Doc, request: PrintRequest) -> Res<PrintResult> {
    let (ppd, _) = state.driver(&request.printer, false);
    let plan = cups::plan(&ppd, &doc, &request.options, request.colors);
    let pdf = state.build_pdf(&doc, plan.dpi, &state.target(&plan, request.lighter)?)?;
    let file = temp_pdf();
    std::fs::write(&file, pdf).map_err(|e| format!("Could not write the print file: {e}"))?;
    // `lp` has transferred the file to the print queue by the time it returns.
    let submitted = cups::submit(&request.printer, &file, &job_title(&doc), request.copies, &plan.options);
    let _ = std::fs::remove_file(&file);
    Ok(PrintResult { job_id: submitted?, options: plan.options, warnings: plan.warnings })
}

/// Opens the standard macOS print panel (with every Epson driver setting) for the rendered PDF.
/// The driver's settings are up to the user there, so the colours are left to the printer.
#[tauri::command(rename_all = "snake_case")]
async fn print_dialog(app: AppHandle, state: State<'_, AppState>, doc: Doc, printer: Option<String>, options: BTreeMap<String, String>, lighter: f32) -> Res<bool> {
    #[cfg(target_os = "macos")]
    {
        let (page_size, dpi, mount) = match &printer {
            Some(p) => {
                let plan = cups::plan(&state.driver(p, false).0, &doc, &options, Colors::Printer);
                (plan.page_size, plan.dpi, plan.mount)
            }
            None => (None, job::PRINT_DPI, None),
        };
        // NSPrinter knows printers by their display name; try that, then the queue name.
        let names: Vec<String> = match &printer {
            Some(p) => {
                let desc = cups::list_printers().ok().and_then(|ps| ps.into_iter().find(|x| &x.name == p)).map(|x| x.description);
                desc.into_iter().chain([p.clone()]).collect()
            }
            None => Vec::new(),
        };
        let target = Target::Printer { mount, output: Output::Space(Space::AdobeRgb), lighter };
        let pdf = state.build_pdf(&doc, dpi, &target)?;
        let file = temp_pdf();
        std::fs::write(&file, pdf).map_err(|e| format!("Could not write the print file: {e}"))?;
        let result = macos::print_with_panel(&app, file.clone(), names, page_size, job::paper_size_pt(&doc)?, job_title(&doc));
        let _ = std::fs::remove_file(&file);
        result
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, state, doc, printer, options, lighter);
        Err("The system print dialog is only available on macOS.".into())
    }
}

#[tauri::command(rename_all = "snake_case")]
async fn export_pdf(app: AppHandle, state: State<'_, AppState>, doc: Doc) -> Res<Option<String>> {
    let Some(target) = app
        .dialog()
        .file()
        .set_title("Save as PDF")
        .set_file_name(format!("{}.pdf", job_title(&doc)))
        .add_filter("PDF", &["pdf"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = target.into_path().map_err(|e| e.to_string())?;
    let pdf = state.build_pdf(&doc, job::PRINT_DPI, &Target::File)?;
    std::fs::write(&path, pdf).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

// ------------------------------------------------------------- preferences

fn prefs_file(app: &AppHandle) -> Res<PathBuf> {
    Ok(app.path().app_config_dir().map_err(|e| e.to_string())?.join("prefs.json"))
}

#[tauri::command(rename_all = "snake_case")]
async fn load_prefs(app: AppHandle) -> Res<serde_json::Value> {
    let text = std::fs::read_to_string(prefs_file(&app)?).unwrap_or_default();
    Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
}

#[tauri::command(rename_all = "snake_case")]
async fn save_prefs(app: AppHandle, prefs: serde_json::Value) -> Res<()> {
    let file = prefs_file(&app)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Write-then-rename so a crash never leaves half a file.
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            proxies: Mutex::new(ProxyCache::new(24, 2048)),
            editor: Mutex::new(None),
            profiles: Mutex::new(HashMap::new()),
            fonts: Mutex::new(Fonts::default()),
            drivers: Mutex::new(HashMap::new()),
        })
        .invoke_handler(tauri::generate_handler![
            list_printers,
            printer_details,
            papers,
            plan_options,
            diagnostics,
            job_active,
            pick_photos,
            load_photos,
            arrange,
            render_preview,
            edit_show,
            edit_open,
            edit_close,
            edit_auto,
            edit_neutral,
            edit_cover,
            edited_thumb,
            print_doc,
            print_dialog,
            export_pdf,
            load_prefs,
            save_prefs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lustre");
}
