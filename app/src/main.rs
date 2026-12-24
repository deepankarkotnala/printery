// No console window on Windows release builds (development only; the target is macOS).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos;

use printery_core::cups::{self, Colors, Job, OptionSource, Plan, PrinterDetails, PrinterInfo};
use printery_core::editor::View;
use printery_core::imaging;
use printery_core::model::{Adjust, Doc, Mode, Photo, Placement, Spot};
use printery_core::ppd::Ppd;
use printery_core::session::{Edited, PhotoMeta, Preview, PrintRequest, Session};
use printery_core::{layout, paper, render};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- printers

#[tauri::command(rename_all = "snake_case")]
async fn list_printers() -> Res<Vec<PrinterInfo>> {
    cups::list_printers()
}

/// Whether the printer is switched on and connected; `None` if there's no telling.
#[tauri::command(rename_all = "snake_case")]
async fn printer_on(printer: String) -> Res<Option<bool>> {
    Ok(cups::is_on(&printer))
}

#[tauri::command(rename_all = "snake_case")]
async fn printer_details(state: State<'_, Session>, name: String, refresh: Option<bool>) -> Res<PrinterDetails> {
    Ok(state.printer_details(&name, refresh.unwrap_or(false)))
}

/// Paper sizes when no printer is selected yet (all marked supported).
#[tauri::command(rename_all = "snake_case")]
async fn papers() -> Res<Vec<cups::PaperSupport>> {
    Ok(cups::details("", &Ppd::default(), OptionSource::None).papers)
}

/// The exact options a print would send (shown in the UI before printing).
#[tauri::command(rename_all = "snake_case")]
async fn plan_options(state: State<'_, Session>, doc: Doc, printer: String, options: BTreeMap<String, String>, colors: Colors) -> Res<Plan> {
    Ok(state.plan(&doc, &printer, &options, colors))
}

#[tauri::command(rename_all = "snake_case")]
async fn diagnostics(printer: String) -> Res<String> {
    Ok(cups::diagnostics(&printer))
}

// ------------------------------------------------------------------ photos

#[tauri::command(rename_all = "snake_case")]
async fn pick_photos(app: AppHandle) -> Res<Vec<String>> {
    let picked = app.dialog().file().set_title("Add Photos").add_filter("Images", &imaging::extensions()).blocking_pick_files();
    Ok(paths(picked.unwrap_or_default()))
}

/// Asks for the new place of a photo that isn't where it was.
#[tauri::command(rename_all = "snake_case")]
async fn find_photo(app: AppHandle, name: String) -> Res<Option<String>> {
    let picked = app.dialog().file().set_title(format!("Find {name}")).add_filter("Images", &imaging::extensions()).blocking_pick_file();
    Ok(paths(picked).pop())
}

fn paths(files: impl IntoIterator<Item = tauri_plugin_dialog::FilePath>) -> Vec<String> {
    files.into_iter().filter_map(|f| f.into_path().ok()).map(|p| p.to_string_lossy().into_owned()).collect()
}

/// Thumbnails and sizes. Folders are expanded one level.
#[tauri::command(rename_all = "snake_case")]
async fn load_photos(state: State<'_, Session>, paths: Vec<String>) -> Res<Vec<PhotoMeta>> {
    Ok(state.load_photos(&paths))
}

/// The prints of the free layout, brought in line with the photos: see [`layout::arrange`].
#[tauri::command(rename_all = "snake_case")]
async fn arrange(doc: Doc, aspects: Vec<f32>, moves: layout::Move) -> Res<Vec<Placement>> {
    layout::arrange(&doc, &aspects, moves)
}

/// Pixels per inch of every print: see [`render::resolutions`].
#[tauri::command(rename_all = "snake_case")]
async fn resolutions(doc: Doc, sizes: Vec<[u32; 2]>) -> Res<Vec<(usize, f32)>> {
    render::resolutions(&doc, &sizes)
}

/// `proof` is the profile of a paper, to see the page as it will look on that.
#[tauri::command(rename_all = "snake_case")]
async fn render_preview(state: State<'_, Session>, doc: Doc, page: usize, max_px: u32, proof: Option<String>) -> Res<Preview> {
    state.preview(&doc, page, max_px, proof.as_deref())
}

// ----------------------------------------------------------------- editing

#[tauri::command(rename_all = "snake_case")]
async fn edit_show(state: State<'_, Session>, photo: Photo, view: View, proof: Option<String>) -> Res<Edited> {
    state.edit_show(&photo, &view, proof.as_deref())
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_open(state: State<'_, Session>, path: String) -> Res<()> {
    state.edit_open(&path)
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_close(state: State<'_, Session>) -> Res<()> {
    state.edit_close();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_auto(state: State<'_, Session>, photo: Photo) -> Res<Adjust> {
    state.edit_auto(&photo)
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_neutral(state: State<'_, Session>, path: String, x: f32, y: f32) -> Res<(f32, f32)> {
    state.edit_neutral(&path, x, y)
}

#[tauri::command(rename_all = "snake_case")]
async fn edit_cover(state: State<'_, Session>, path: String, spot: Spot, others: Vec<Spot>) -> Res<[f32; 2]> {
    state.edit_cover(&path, &spot, &others)
}

#[tauri::command(rename_all = "snake_case")]
async fn edited_thumb(state: State<'_, Session>, photo: Photo) -> Res<String> {
    state.edited_thumb(photo)
}

// ---------------------------------------------------------------- printing

fn job_title(doc: &Doc) -> String {
    let what = match doc.mode {
        Mode::Disc => "CD-DVD label".to_string(),
        Mode::Photos => {
            let paper = paper::find(&doc.paper).map_or(doc.paper.as_str(), |p| p.id);
            let n = layout::print_count(doc);
            format!("{n} photo{} on {paper}", if n == 1 { "" } else { "s" })
        }
    };
    format!("{}{what}", cups::JOB_PREFIX)
}

/// Writes the job to a file for as long as `work` needs it.
fn with_file<T>(pdf: &[u8], work: impl FnOnce(PathBuf) -> T) -> Res<T> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let file = std::env::temp_dir().join(format!("printery-{stamp}.pdf"));
    std::fs::write(&file, pdf).map_err(|e| format!("Could not write the print file: {e}"))?;
    let result = work(file.clone());
    let _ = std::fs::remove_file(&file);
    Ok(result)
}

#[derive(Serialize)]
struct PrintResult {
    job_id: String,
    warnings: Vec<String>,
}

/// Renders at full resolution and hands the PDF to CUPS (`lp`).
#[tauri::command(rename_all = "snake_case")]
async fn print_doc(state: State<'_, Session>, doc: Doc, request: PrintRequest) -> Res<PrintResult> {
    let job = state.job(&doc, &request)?;
    // `lp` has transferred the file to the print queue by the time it returns.
    let job_id = with_file(&job.pdf, |file| cups::submit(&request.printer, &file, &job_title(&doc), request.copies, &job.plan.options))??;
    Ok(PrintResult { job_id, warnings: job.plan.warnings })
}

/// How far a job got.
#[tauri::command(rename_all = "snake_case")]
async fn job_state(printer: String, job_id: String) -> Res<Job> {
    Ok(cups::job(&printer, &job_id))
}

/// Printery's jobs that aren't finished, also from the last time it ran.
#[tauri::command(rename_all = "snake_case")]
async fn open_jobs(printer: String) -> Res<Vec<Job>> {
    Ok(cups::open_jobs(&printer))
}

#[tauri::command(rename_all = "snake_case")]
async fn cancel_job(job_id: String) -> Res<()> {
    cups::cancel(&job_id)
}

/// Opens the standard macOS print panel (with every Epson driver setting) for the rendered PDF.
/// The driver's settings are up to the user there, so the colours are left to the printer.
#[tauri::command(rename_all = "snake_case")]
async fn print_dialog(app: AppHandle, state: State<'_, Session>, doc: Doc, printer: Option<String>, options: BTreeMap<String, String>, lighter: f32) -> Res<bool> {
    #[cfg(target_os = "macos")]
    {
        let request = PrintRequest { printer: printer.clone().unwrap_or_default(), options, copies: 1, colors: Colors::Printer, lighter };
        let job = state.job(&doc, &request)?;
        // NSPrinter knows printers by their display name; try that, then the queue name.
        let names: Vec<String> = printer
            .into_iter()
            .flat_map(|p| {
                let description = cups::list_printers().ok().and_then(|ps| ps.into_iter().find(|x| x.name == p)).map(|x| x.description);
                description.into_iter().chain([p])
            })
            .collect();
        let pt = |mm: f32| mm as f64 / 25.4 * 72.0;
        let size = (pt(job.page_mm.0), pt(job.page_mm.1));
        with_file(&job.pdf, |file| macos::print_with_panel(&app, file, names, job.plan.page_size, size, job_title(&doc)))?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, state, doc, printer, options, lighter);
        Err("The system print dialog is only available on macOS.".into())
    }
}

#[tauri::command(rename_all = "snake_case")]
async fn export_pdf(app: AppHandle, state: State<'_, Session>, doc: Doc) -> Res<Option<String>> {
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
    std::fs::write(&path, state.pdf(&doc)?).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

// ------------------------------------------------------------- preferences

fn prefs_file(app: &AppHandle) -> Res<PathBuf> {
    Ok(app.path().app_config_dir().map_err(|e| e.to_string())?.join("prefs.json"))
}

#[tauri::command(rename_all = "snake_case")]
async fn load_prefs(app: AppHandle) -> Res<serde_json::Value> {
    let file = prefs_file(&app)?;
    // The app was called Lustre until December 2026. Its settings are still where they were.
    let before = file.parent().and_then(Path::parent).map(|dir| dir.join("com.lustre.photoprint/prefs.json"));
    let text = std::fs::read_to_string(&file).or_else(|_| std::fs::read_to_string(before.unwrap_or_default())).unwrap_or_default();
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
        .manage(Session::default())
        .invoke_handler(tauri::generate_handler![
            list_printers,
            printer_on,
            printer_details,
            papers,
            plan_options,
            diagnostics,
            pick_photos,
            find_photo,
            load_photos,
            arrange,
            resolutions,
            render_preview,
            edit_show,
            edit_open,
            edit_close,
            edit_auto,
            edit_neutral,
            edit_cover,
            edited_thumb,
            print_doc,
            job_state,
            open_jobs,
            cancel_job,
            print_dialog,
            export_pdf,
            load_prefs,
            save_prefs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Printery");
}
