//! Printing without a maker's driver, for printers that have AirPrint (the L8050 doesn't): jobs
//! go through macOS's own AirPrint converter into a file. The printer is an imitation with the
//! L8050's papers; airprint.ppd is what macOS made of it.
#![cfg(target_os = "macos")]

use printery_core::color::{Output, Space};
use printery_core::cups::{self, Colors, OptionSource};
use printery_core::job::{self, Target};
use printery_core::model::{Doc, Layout, Photo, Placement};
use printery_core::ppd;
use printery_core::text::Fonts;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The first page of an AirPrint raster (URF): its resolution, and where it's dark, in mm.
struct Page {
    dpi: u32,
    /// 1 is sRGB, 3 is Adobe RGB.
    space: u8,
    size: [f32; 2],
    /// Left, top, width, height.
    dark: [f32; 4],
}

fn read(b: &[u8]) -> Page {
    assert_eq!(&b[..8], b"UNIRAST\0");
    let number = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    let (n, space, w, h, dpi) = (b[12] as usize / 8, b[13], number(24) as usize, number(28) as usize, number(32));
    let (mut at, mut y) = (44, 0);
    let mut dark = [usize::MAX, usize::MAX, 0, 0];
    while y < h {
        let repeat = b[at] as usize + 1;
        at += 1;
        let mut line = Vec::with_capacity(w * n);
        while line.len() < w * n {
            let code = b[at] as usize;
            at += 1;
            match code {
                128 => line.resize(w * n, 255),
                0..128 => {
                    (0..=code).for_each(|_| line.extend(&b[at..at + n]));
                    at += n;
                }
                _ => {
                    line.extend(&b[at..at + n * (257 - code)]);
                    at += n * (257 - code);
                }
            }
        }
        let is_dark = |p: &[u8]| p.iter().all(|v| *v < 100);
        if let Some(x) = line.chunks(n).position(is_dark) {
            let right = line.chunks(n).rposition(is_dark).unwrap() + 1;
            dark = [dark[0].min(x), dark[1].min(y), dark[2].max(right), y + repeat];
        }
        y += repeat;
    }
    let mm = |px: usize| px as f32 / dpi as f32 * 25.4;
    let [x0, y0, x1, y1] = dark;
    Page { dpi, space, size: [mm(w), mm(h)], dark: [mm(x0), mm(y0), mm(x1 - x0), mm(y1 - y0)] }
}

fn print(name: &str, doc: Doc, media: &str) -> Page {
    let description = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/airprint.ppd");
    let printer = ppd::parse(&ppd::decode_bytes(&std::fs::read(&description).unwrap()));
    let margin_mm = cups::details("Test", &printer, OptionSource::Ppd).papers.iter().find(|p| p.id == doc.paper).unwrap().margin_mm;
    let folder: PathBuf = std::env::temp_dir().join(format!("printery-airprint-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let photo = folder.join("black.png");
    image::RgbImage::new(60, 60).save(&photo).unwrap();
    let doc = Doc { margin_mm, auto_rotate: false, photos: vec![Photo { path: photo.to_string_lossy().into_owned(), ..Default::default() }], ..doc };

    let user = BTreeMap::from([("MediaType".to_string(), media.to_string())]);
    let plan = cups::plan(&printer, &doc, &user, Colors::Screen);
    assert!(plan.mount.is_none() && plan.warnings.is_empty(), "{:?}", plan.warnings);
    let target = Target::Printer { mount: plan.mount, output: Output::Space(Space::AdobeRgb), lighter: 0.0 };
    std::fs::write(folder.join("job.pdf"), job::build_pdf(&doc, &mut Fonts::default(), plan.dpi, &target).unwrap()).unwrap();
    let mut convert = Command::new("/usr/sbin/cupsfilter");
    convert.arg("-p").arg(&description).args(["-i", "application/pdf", "-m", "image/urf"]);
    for (key, value) in &plan.options {
        convert.args(["-o", &format!("{key}={value}")]);
    }
    let out = convert.arg(folder.join("job.pdf")).output().unwrap().stdout;
    let _ = std::fs::remove_dir_all(&folder);
    read(&out)
}

fn near(got: &[f32], want: &[f32]) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.2), "got {got:?} instead of {want:?}");
}

#[test]
fn prints_have_their_size_place_and_colours() {
    let free = |x, y, w, h| vec![Placement { x, y, w, h, ..Default::default() }];
    let full = print("full", Doc { paper: "4x6".into(), layout: Layout::Borderless, ..Default::default() }, "photographic-glossy");
    near(&full.size, &[101.6, 152.4]);
    near(&full.dark, &[0.0, 0.0, 101.6, 152.4]);
    assert_eq!((full.dpi, full.space), (720, 1), "the finest quality; macOS turns the colours into sRGB");

    let one = print("free", Doc { paper: "a4".into(), layout: Layout::Free, placements: free(20.0, 30.0, 101.6, 152.4), ..Default::default() }, "photographic-glossy");
    near(&one.size, &[210.0, 297.0]);
    near(&one.dark, &[20.0, 30.0, 101.6, 152.4]);

    let lying = print("landscape", Doc { paper: "a4".into(), landscape: true, layout: Layout::Free, placements: free(15.0, 25.0, 90.0, 60.0), ..Default::default() }, "photographic-matte");
    near(&lying.dark, &[210.0 - 25.0 - 60.0, 15.0, 60.0, 90.0]);
}
