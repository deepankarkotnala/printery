//! Stands in for the app in the interface's tests (tests/ui): answers the interface's questions
//! over stdin and stdout, one JSON object per line, with the same code as the app. Printing only
//! writes files.
//!
//! `ui_rig <folder>` keeps its settings and print jobs in that folder;
//! `ui_rig --photos <folder>` draws the photos the tests use.

use image::{Rgb, RgbImage};
use printery_core::cups::{self, OptionSource};
use printery_core::imaging::encode_jpeg;
use printery_core::session::{PrintRequest, Session};
use printery_core::{layout, render};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const TEST_PRINTER: &str = "Printery_Test";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match &args[..] {
        [word, folder] if word == "--photos" => draw_photos(Path::new(folder)),
        [folder] => answer(&PathBuf::from(folder)),
        _ => eprintln!("usage: ui_rig <folder> | ui_rig --photos <folder>"),
    }
}

fn answer(folder: &Path) {
    #[cfg(feature = "test-printer")]
    let session = Session::with_test_printer(TEST_PRINTER);
    #[cfg(not(feature = "test-printer"))]
    let session = Session::default();
    for line in std::io::stdin().lock().lines() {
        let question: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let answer = match run(&session, folder, question["cmd"].as_str().unwrap(), &question["args"]) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "err": e }),
        };
        let mut out = std::io::stdout().lock();
        writeln!(out, "{answer}").and_then(|_| out.flush()).unwrap();
    }
}

fn run(s: &Session, folder: &Path, cmd: &str, args: &Value) -> Result<Value, String> {
    fn get<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
        serde_json::from_value(args[name].clone()).map_err(|e| format!("{name}: {e}"))
    }
    let text = |name: &str| args[name].as_str().unwrap_or_default();
    let save = |name: &str, data: &[u8]| std::fs::write(folder.join(name), data).map_err(|e| e.to_string());
    Ok(match cmd {
        "list_printers" if cfg!(feature = "test-printer") => json!([{
            "name": TEST_PRINTER, "description": "Test L8050", "is_default": true, "state": "idle"
        }]),
        "list_printers" => json!(cups::list_printers()?),
        "printer_details" => json!(s.printer_details(text("name"), false)),
        "papers" => json!(cups::details("", &Default::default(), OptionSource::None).papers),
        "plan_options" => json!(s.plan(&get(args, "doc")?, text("printer"), &get(args, "options")?, get(args, "colors")?)),
        "load_photos" => json!(s.load_photos(&get::<Vec<String>>(args, "paths")?)),
        "arrange" => json!(layout::arrange(&get(args, "doc")?, &get::<Vec<f32>>(args, "aspects")?, get(args, "moves")?)?),
        "resolutions" => json!(render::resolutions(&get(args, "doc")?, &get::<Vec<[u32; 2]>>(args, "sizes")?)?),
        "render_preview" => json!(s.preview(&get(args, "doc")?, get(args, "page")?, get(args, "max_px")?, args["proof"].as_str())?),
        "edit_show" => json!(s.edit_show(&get(args, "photo")?, &get(args, "view")?, args["proof"].as_str())?),
        "edit_open" => json!(s.edit_open(text("path"))?),
        "edit_close" => json!(s.edit_close()),
        "edit_auto" => json!(s.edit_auto(&get(args, "photo")?)?),
        "edit_neutral" => json!(s.edit_neutral(text("path"), get(args, "x")?, get(args, "y")?)?),
        "edit_cover" => json!(s.edit_cover(text("path"), &get(args, "spot")?, &get::<Vec<_>>(args, "others")?)?),
        "edited_thumb" => json!(s.edited_thumb(get(args, "photo")?)?),
        "load_prefs" => std::fs::read(folder.join("prefs.json")).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or(Value::Null),
        "save_prefs" => json!(save("prefs.json", args["prefs"].to_string().as_bytes())?),
        "print_doc" => {
            let request: PrintRequest = get(args, "request")?;
            let job = s.job(&get(args, "doc")?, &request)?;
            let options: String = job.plan.options.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
            save("job.pdf", &job.pdf)?;
            save("job.options", options.as_bytes())?;
            json!({ "job_id": "TEST-1", "warnings": job.plan.warnings })
        }
        // The printer and its queue are left alone. Tests that need other answers give their own.
        "printer_on" => json!(true),
        "job_state" => json!({ "id": text("job_id"), "state": "done", "problem": null }),
        "open_jobs" => json!([]),
        "cancel_job" => Value::Null,
        _ => return Err(format!("the test rig doesn't know {cmd}")),
    })
}

// ------------------------------------------------------------------ photos

fn draw_photos(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    let file = |name: &str| folder.join(name);
    // Simple ones for the layouts: the sun shows which way up they are.
    for (name, w, h, blue) in [("portrait.png", 1000, 1500, 90), ("landscape.png", 1800, 1200, 200), ("tall.png", 900, 1273, 30)] {
        let sun = |x: u32, y: u32| (x as f32 - w as f32 * 0.2).hypot(y as f32 - h as f32 * 0.25) < h as f32 * 0.12;
        let at = |x: u32, y: u32| if sun(x, y) { [255, 214, 10] } else { [(40 + 180 * x / w) as u8, (60 + 120 * y / h) as u8, blue] };
        RgbImage::from_fn(w, h, |x, y| Rgb(at(x, y))).save(file(name)).unwrap();
    }
    // The size and richness of real ones for the editor.
    std::thread::scope(|s| {
        for (i, name) in ["1-wall.jpg", "2-garden.jpg", "3-dusk.jpg", "4-hills.jpg"].into_iter().enumerate() {
            let path = file(name);
            s.spawn(move || std::fs::write(path, encode_jpeg(&scene(3000, 4000, i as u32), 93, None).unwrap()).unwrap());
        }
    });
}

/// Smooth random values from 0 to 1.
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let at = |x: i32, y: i32| {
        let mut h = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77) ^ seed.wrapping_mul(0xc2b2_ae3d);
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        ((h ^ (h >> 12)) & 0xffff) as f32 / 65535.0
    };
    let (left, top) = (x.floor(), y.floor());
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, i, j) = (ease(x - left), ease(y - top), left as i32, top as i32);
    let across = |j: i32| at(i, j) + (at(i + 1, j) - at(i, j)) * u;
    across(j) + (across(j + 1) - across(j)) * v
}

/// A plastered wall with round baskets on it, somebody in a white shirt in front, coloured tiles
/// and a grey floor. `seed` changes the wall's colour and texture.
fn scene(w: u32, h: u32, seed: u32) -> RgbImage {
    let wall = [[178.0, 112.0, 82.0], [96.0, 128.0, 74.0], [84.0, 92.0, 138.0], [176.0, 150.0, 104.0]][seed as usize % 4];
    let baskets = [(0.29, 0.61), (0.16, 0.18), (0.78, 0.22), (0.72, 0.62), (0.86, 0.44), (0.12, 0.42)];
    let tiles = [[196.0, 40.0, 38.0], [206.0, 214.0, 218.0], [30.0, 54.0, 160.0], [232.0, 196.0, 40.0], [222.0, 122.0, 84.0], [34.0, 96.0, 90.0]];
    RgbImage::from_fn(w, h, |px, py| {
        let (x, y) = (px as f32 / w as f32, py as f32 / h as f32);
        let grain = |size: f32, s: u32| noise(px as f32 / size, py as f32 / size, seed * 16 + s) - 0.5;
        let texture = 0.14 * grain(9.0, 1) + 0.1 * grain(60.0, 2) + 0.05 * grain(2.3, 3);
        // Light falls in from the top left.
        let light = 1.18 - 0.35 * x - 0.25 * y;
        let mut c = wall.map(|v| v * (light + texture));
        for (i, (bx, by)) in baskets.into_iter().enumerate() {
            let r = (x - bx).hypot((y - by) * h as f32 / w as f32);
            if r < 0.032 + 0.004 * i as f32 {
                let ring = 0.86 + 0.1 * (r * 900.0).sin() + 0.5 * texture;
                c = [226.0, 184.0, 142.0].map(|v| v * ring * light);
            }
        }
        if (y - 0.6).abs() < 0.1 && (x - 0.44).abs() < 0.07 + 0.02 * ((y - 0.5) * 20.0).sin() {
            // A shirt that's a little blue in the shade, for the white balance.
            c = [198.0, 208.0, 222.0].map(|v| v * (0.98 + 0.4 * texture));
        }
        if y > 0.8 {
            let tile = tiles[(x * 9.0) as usize % tiles.len()];
            let joint = (x * 27.0).fract() < 0.05 || (y * 36.0).fract() < 0.05;
            c = tile.map(|v| if joint { 60.0 } else { v * (0.92 + texture) });
        }
        if y > 0.87 {
            c = [158.0, 157.0, 153.0].map(|v| v * (0.9 + 2.0 * texture));
        }
        Rgb(c.map(|v| v.clamp(0.0, 255.0) as u8))
    })
}
