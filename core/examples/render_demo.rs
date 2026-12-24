//! Renders sample pages to PNG + a PDF so the output can be inspected without a printer.
//! `cargo run -p printery-core --example render_demo -- <out-dir>`

use image::Rgb;
use printery_core::color::{from_srgb, store, Output, Rgb16, Space};
use printery_core::model::*;
use printery_core::render::{render_page, RenderOptions};
use printery_core::text::{draw_text, Fonts, TextPath};
use std::path::PathBuf;

fn sample_photo(path: &PathBuf, w: u32, h: u32, label: &str, hue: u8, fonts: &mut Fonts) {
    let srgb = |c: [u8; 3]| Rgb(store(from_srgb(c)));
    let mut img = Rgb16::from_fn(w, h, |x, y| {
        let t = x as f32 / w as f32;
        let s = y as f32 / h as f32;
        srgb([(40.0 + 180.0 * t) as u8, (60.0 + 120.0 * s) as u8, hue])
    });
    // A sun in the top-left corner shows orientation at a glance.
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - w as f32 * 0.2, y as f32 - h as f32 * 0.25);
            if dx * dx + dy * dy < (h as f32 * 0.12).powi(2) {
                img.put_pixel(x, y, srgb([255, 214, 10]));
            }
        }
    }
    if let Some(f) = fonts.get(FontFamily::Sans, true) {
        draw_text(&mut img, &f, label, h as f32 * 0.18, [65535; 3], TextPath::Straight { cx: w as f32 / 2.0, cy: h as f32 * 0.6 });
    }
    Output::Space(Space::Srgb).finish(&img, 0.0).save(path).unwrap();
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "demo-out".into()));
    std::fs::create_dir_all(&out).unwrap();
    let mut fonts = Fonts::default();
    let land = out.join("landscape.jpg");
    let port = out.join("portrait.png");
    sample_photo(&land, 1800, 1200, "LANDSCAPE", 200, &mut fonts);
    sample_photo(&port, 1000, 1500, "PORTRAIT", 90, &mut fonts);
    let p = |path: &PathBuf| Photo { path: path.to_string_lossy().into_owned(), ..Default::default() };

    let mut src = |photo: &Photo| printery_core::imaging::load(std::path::Path::new(&photo.path), Some(1600));
    let preview = RenderOptions { dpi: 100.0, preview: true, hq: true };

    let cases: Vec<(&str, Doc)> = vec![
        ("borderless_4x6", Doc { photos: vec![p(&land)], ..Default::default() }),
        ("bordered_5x7_fit", Doc { paper: "5x7".into(), layout: Layout::Bordered, photos: vec![Photo { fit: Fit::Fit, ..p(&land) }], ..Default::default() }),
        ("fourup_a4", Doc { paper: "a4".into(), layout: Layout::Four, photos: vec![p(&land), p(&port), Photo { rotation: 90, ..p(&land) }, Photo { zoom: 2.0, cx: 0.2, cy: 0.25, ..p(&land) }], ..Default::default() }),
        ("index_a4", Doc { paper: "a4".into(), layout: Layout::Index, photos: vec![Photo { copies: 11, ..p(&land) }, Photo { copies: 9, adjust: Adjust { grayscale: true, ..Default::default() }, ..p(&port) }], ..Default::default() }),
        ("disc", Doc {
            mode: Mode::Disc,
            disc: Disc {
                photo: Some(p(&land)),
                texts: vec![
                    TextItem { text: "SUMMER HOLIDAYS".into(), bold: true, size_pt: 16.0, color: "#ffffff".into(), position: 0.62, ..Default::default() },
                    TextItem { text: "Goa · August 2026".into(), style: TextStyle::ArcBottom, size_pt: 11.0, color: "#ffffff".into(), position: 0.6, ..Default::default() },
                    TextItem { text: "Disc 1".into(), style: TextStyle::Straight, font: FontFamily::Serif, size_pt: 10.0, color: "#ffffff".into(), position: -0.3, ..Default::default() },
                ],
                ..Default::default()
            },
            ..Default::default()
        }),
    ];
    for (name, doc) in &cases {
        let t = std::time::Instant::now();
        let r = render_page(doc, 0, &preview, &mut src, &mut fonts).unwrap();
        Output::Space(Space::Srgb).finish(&r.image, 0.0).save(out.join(format!("{name}.png"))).unwrap();
        println!("{name}: {:?} in {:?}, cells: {}", r.image.dimensions(), t.elapsed(), r.cells.len());
    }
    let t = std::time::Instant::now();
    let pdf = printery_core::job::build_pdf(&cases[2].1, &mut fonts, printery_core::job::PRINT_DPI, &printery_core::job::Target::File).unwrap();
    std::fs::write(out.join("fourup_a4.pdf"), &pdf).unwrap();
    println!("print PDF (A4 @ 360 dpi): {} KB in {:?}", pdf.len() / 1024, t.elapsed());
}
