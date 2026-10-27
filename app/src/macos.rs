//! The standard macOS print panel, for when you want every Epson driver setting.
//! Uses AppKit/PDFKit directly (native arm64, no Rosetta).

use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_app_kit::{NSPrintInfo, NSPrinter};
use objc2_foundation::{NSSize, NSString, NSURL};
use objc2_pdf_kit::{PDFDocument, PDFPrintScalingMode};
use std::path::{Path, PathBuf};

/// Shows the print panel for `pdf`; returns `false` if the user cancelled.
pub fn print_with_panel(
    app: &tauri::AppHandle,
    pdf: PathBuf,
    printer_names: Vec<String>,
    paper_name: Option<String>,
    size_pt: (f64, f64),
    title: String,
) -> Result<bool, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(run_panel(&pdf, &printer_names, paper_name.as_deref(), size_pt, &title));
    })
    .map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "The print dialog closed unexpectedly".to_string())?
}

fn run_panel(pdf: &Path, printers: &[String], paper: Option<&str>, (w, h): (f64, f64), title: &str) -> Result<bool, String> {
    let mtm = MainThreadMarker::new().ok_or("The print dialog must run on the main thread")?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(&pdf.to_string_lossy()));
    let doc = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }.ok_or("Could not open the print file")?;

    let info = NSPrintInfo::new();
    if let Some(p) = printers.iter().find_map(|n| NSPrinter::printerWithName(&NSString::from_str(n))) {
        info.setPrinter(&p);
    }
    info.setPaperSize(NSSize::new(w, h));
    if let Some(name) = paper {
        // The driver's own paper key (e.g. its borderless or CD/DVD variant).
        info.setPaperName(Some(&NSString::from_str(name)));
    }
    info.setTopMargin(0.0);
    info.setBottomMargin(0.0);
    info.setLeftMargin(0.0);
    info.setRightMargin(0.0);
    info.setHorizontallyCentered(true);
    info.setVerticallyCentered(true);

    let op = unsafe { doc.printOperationForPrintInfo_scalingMode_autoRotate(Some(&info), PDFPrintScalingMode::PageScaleNone, false, mtm) }
        .ok_or("Could not start the print operation")?;
    op.setJobTitle(Some(&NSString::from_str(title)));
    op.setShowsPrintPanel(true);
    op.setShowsProgressPanel(true);
    Ok(op.runOperation())
}
