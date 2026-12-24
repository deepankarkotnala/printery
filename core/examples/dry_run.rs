//! Shows exactly what Lustre would send for a photo, without printing it.
//! `cargo run --release -p lustre-core --example dry_run -- <out-dir> <photo> <paper> [layout] [OPTION=choice ...]`
//! Writes `job.pdf` and `job.options` (one `key=value` per line).

use lustre_core::model::{Doc, Layout, Mode, Photo};
use lustre_core::{cups, job, text::Fonts};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, photo, paper, rest @ ..] = &args[..] else {
        return Err("usage: dry_run <out-dir> <photo> <paper> [layout|disc] [OPTION=choice ...]".into());
    };
    let (choices, words): (Vec<&String>, Vec<&String>) = rest.iter().partition(|a| a.contains('='));
    let user: BTreeMap<String, String> = choices.iter().filter_map(|c| c.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();

    let photo = Photo { path: photo.clone(), ..Default::default() };
    let mut doc = Doc { paper: paper.clone(), auto_rotate: false, ..Default::default() };
    match words.first().map(|w| w.as_str()) {
        Some("disc") => (doc.mode, doc.disc.photo) = (Mode::Disc, Some(photo)),
        layout => {
            doc.layout = serde_json::from_value::<Layout>(layout.unwrap_or("borderless").into()).map_err(|e| e.to_string())?;
            doc.photos = vec![photo];
        }
    }

    let printer = cups::list_printers()?.into_iter().find(|p| p.is_default).ok_or("No default printer")?;
    let (ppd, source) = cups::load_ppd(&printer.name);
    let details = cups::details(&printer.name, &ppd, source);
    doc.disc_page_mm = details.disc_page_mm;
    let plan = cups::plan(&ppd, &doc, &user);
    let started = std::time::Instant::now();
    let pdf = job::build_pdf(&doc, &mut Fonts::default(), plan.dpi)?;

    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let list: String = plan.options.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    std::fs::write(out.join("job.options"), &list).map_err(|e| e.to_string())?;
    std::fs::write(out.join("job.pdf"), &pdf).map_err(|e| e.to_string())?;
    println!("{}: {:.0} dpi, {} KB in {:?}\n{list}", printer.description, plan.dpi, pdf.len() / 1024, started.elapsed());
    plan.warnings.iter().for_each(|w| println!("warning: {w}"));
    Ok(())
}
