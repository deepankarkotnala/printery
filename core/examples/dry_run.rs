//! Shows exactly what Lustre would send for a photo, without printing it.
//! `cargo run --release -p lustre-core --example dry_run -- <out-dir> <photo> <paper> [layout] [OPTION=choice ...]`
//! Writes `job.pdf` and `job.options` (one `key=value` per line).
//!
//! Besides the grid layouts, `layout` can be `disc`, or `free:x,y,w,h[,tilt]` in millimetres
//! (several, for several prints). `landscape` turns the page.

use lustre_core::model::{Doc, Layout, Mode, Photo, Placement};
use lustre_core::{cups, job, text::Fonts};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, photo, paper, rest @ ..] = &args[..] else {
        return Err("usage: dry_run <out-dir> <photo> <paper> [layout|disc|free:x,y,w,h] [landscape] [OPTION=choice ...]".into());
    };
    let (choices, words): (Vec<&String>, Vec<&String>) = rest.iter().partition(|a| a.contains('='));
    let user: BTreeMap<String, String> = choices.iter().filter_map(|c| c.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();

    let printer = cups::list_printers()?.into_iter().find(|p| p.is_default).ok_or("No default printer")?;
    let (ppd, source) = cups::load_ppd(&printer.name);
    let details = cups::details(&printer.name, &ppd, source);

    let photo = Photo { path: photo.clone(), ..Default::default() };
    let mut doc = Doc { paper: paper.clone(), auto_rotate: false, disc_page_mm: details.disc_page_mm, photos: vec![photo], ..Default::default() };
    if let Some(p) = details.papers.iter().find(|p| p.id == *paper) {
        doc.margin_mm = p.margin_mm;
    }
    for word in words {
        if let Some(numbers) = word.strip_prefix("free:") {
            let n: Vec<f32> = numbers.split(',').filter_map(|n| n.parse().ok()).collect();
            let [x, y, w, h, ..] = n[..] else { return Err(format!("{word}: expected free:x,y,w,h")) };
            doc.layout = Layout::Free;
            doc.placements.push(Placement { x, y, w, h, tilt: n.get(4).copied().unwrap_or(0.0), ..Default::default() });
        } else if word == "disc" {
            (doc.mode, doc.disc.photo) = (Mode::Disc, doc.photos.first().cloned());
        } else if word == "landscape" {
            doc.landscape = true;
        } else {
            doc.layout = serde_json::from_value::<Layout>(word.as_str().into()).map_err(|e| e.to_string())?;
        }
    }

    let plan = cups::plan(&ppd, &doc, &user);
    let started = std::time::Instant::now();
    let pdf = job::build_pdf(&doc, &mut Fonts::default(), plan.dpi, job::Target::Printer(plan.mount))?;

    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let list: String = plan.options.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    std::fs::write(out.join("job.options"), &list).map_err(|e| e.to_string())?;
    std::fs::write(out.join("job.pdf"), &pdf).map_err(|e| e.to_string())?;
    println!("{}: {:.0} dpi, {} KB in {:?}\n{list}", printer.description, plan.dpi, pdf.len() / 1024, started.elapsed());
    plan.warnings.iter().for_each(|w| println!("warning: {w}"));
    Ok(())
}
