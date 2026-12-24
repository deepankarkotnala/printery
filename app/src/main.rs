// No console window on Windows release builds (development only; the target is macOS).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos;

use lustre_core::cups::{self, OptionSource, Plan, PrinterDetails, PrinterInfo};
use lustre_core::imaging::{self, ProxyCache, SourceImage};
use lustre_core::job::Target;
use lustre_core::model::{Doc, Mode, Placement};
use lustre_core::ppd::Ppd;
use lustre_core::render::{self, CellInfo, RenderOptions};
use lustre_core::text::Fonts;
use lustre_core::{job, layout, paper};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Res<T> = Result<T, String>;

struct AppState {
    /// Downsized photos for fast previews.
    proxies: Mutex<ProxyCache>,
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

    fn build_pdf(&self, doc: &Doc, dpi: f32, target: Target) -> Res<Vec<u8>> {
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
async fn plan_options(state: State<'_, AppState>, doc: Doc, printer: String, options: BTreeMap<String, String>) -> Res<Plan> {
    let (ppd, _) = state.driver(&printer, false);
    Ok(cups::plan(&ppd, &doc, &options))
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

#[tauri::command(rename_all = "snake_case")]
async fn render_preview(state: State<'_, AppState>, doc: Doc, page: usize, max_px: u32) -> Res<Preview> {
    let pages = layout::page_count(&doc);
    let page = page.min(pages - 1);
    let (w_mm, h_mm) = layout::page_size(&doc)?;
    let dpi = max_px.clamp(200, 2400) as f32 / (w_mm.max(h_mm) / 25.4);
    let opts = RenderOptions { dpi, preview: true, hq: false };
    let st: &AppState = &state;
    let mut src = |p: &str| st.proxy(p);
    let r = render::render_page(&doc, page, &opts, &mut src, &mut lock(&st.fonts))?;
    let jpeg = imaging::encode_jpeg(&r.image, 88, false)?;
    Ok(Preview { pages, page, w_mm, h_mm, image: imaging::jpeg_data_url(&jpeg), cells: r.cells })
}

// ---------------------------------------------------------------- printing

#[derive(Deserialize)]
struct PrintRequest {
    printer: String,
    #[serde(default)]
    options: BTreeMap<String, String>,
    #[serde(default = "one")]
    copies: u32,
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
    let plan = cups::plan(&ppd, &doc, &request.options);
    let pdf = state.build_pdf(&doc, plan.dpi, Target::Printer(plan.mount))?;
    let file = temp_pdf();
    std::fs::write(&file, pdf).map_err(|e| format!("Could not write the print file: {e}"))?;
    // `lp` has transferred the file to the print queue by the time it returns.
    let submitted = cups::submit(&request.printer, &file, &job_title(&doc), request.copies, &plan.options);
    let _ = std::fs::remove_file(&file);
    Ok(PrintResult { job_id: submitted?, options: plan.options, warnings: plan.warnings })
}

/// Opens the standard macOS print panel (with every Epson driver setting) for the rendered PDF.
#[tauri::command(rename_all = "snake_case")]
async fn print_dialog(app: AppHandle, state: State<'_, AppState>, doc: Doc, printer: Option<String>, options: BTreeMap<String, String>) -> Res<bool> {
    #[cfg(target_os = "macos")]
    {
        let (page_size, dpi, mount) = match &printer {
            Some(p) => {
                let plan = cups::plan(&state.driver(p, false).0, &doc, &options);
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
        let pdf = state.build_pdf(&doc, dpi, Target::Printer(mount))?;
        let file = temp_pdf();
        std::fs::write(&file, pdf).map_err(|e| format!("Could not write the print file: {e}"))?;
        let result = macos::print_with_panel(&app, file.clone(), names, page_size, job::paper_size_pt(&doc)?, job_title(&doc));
        let _ = std::fs::remove_file(&file);
        result
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, state, doc, printer, options);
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
    let pdf = state.build_pdf(&doc, job::PRINT_DPI, Target::File)?;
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
            print_doc,
            print_dialog,
            export_pdf,
            load_prefs,
            save_prefs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lustre");
}
