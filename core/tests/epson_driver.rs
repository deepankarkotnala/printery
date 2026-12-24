//! Sends real jobs through macOS's and Epson's own print filters, into files instead of to the
//! printer, and checks what the printer would be told: which paper, quality and colours, and
//! where ink goes. Nothing is ever printed.
//!
//! Needs a Mac on which the Epson L8050 is set up with Epson's driver. Without it there's nothing
//! to check, and the tests say so and pass. In release mode they take about half a minute:
//! `cargo test --release -p printery-core --test epson_driver`
#![cfg(target_os = "macos")]

use printery_core::cups::{self, Colors, JobState, PaperSupport};
use printery_core::epson;
use printery_core::model::{Disc, Doc, Layout, Mode, Photo, Placement};
use printery_core::session::{PrintRequest, Session};
use std::fs::File;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FILTERS: &str = "/Library/Printers/EPSON/InkjetPrinter2/Filter";
/// Every measurement below is in pixels of the driver's photo resolution.
const DPI: f32 = 720.0;
const GLOSSY: (&str, &str) = ("EPIJ_Medi", "92");
const BEST: (&str, &str) = ("EPIJ_Qual", "306");

fn px(mm: f32) -> f32 {
    mm / 25.4 * DPI
}

fn mm(px: f32) -> f32 {
    px / DPI * 25.4
}

struct Driver {
    queue: String,
    ppd: String,
    papers: Vec<PaperSupport>,
    session: Session,
}

impl Driver {
    fn find() -> Option<Driver> {
        if cfg!(debug_assertions) {
            println!("Drawing pages takes minutes in debug mode: run this with --release.");
            return None;
        }
        let session = Session::default();
        let printers = cups::list_printers().unwrap_or_default();
        let found = printers.into_iter().find(|p| Path::new(FILTERS).exists() && session.printer_details(&p.name, false).nickname == "EPSON L8050 Series");
        if found.is_none() {
            println!("The Epson L8050 isn't set up on this Mac: nothing to check.");
        }
        let printer = found?;
        let papers = session.printer_details(&printer.name, false).papers;
        Some(Driver { ppd: printer.ppd_path?, queue: printer.name, papers, session })
    }

    fn doc(&self, paper: &str, layout: Layout) -> Doc {
        let margin_mm = self.papers.iter().find(|p| p.id == paper).unwrap().margin_mm;
        Doc { paper: paper.into(), layout, margin_mm, auto_rotate: false, ..Default::default() }
    }

    /// Renders `doc` just like the app and lets macOS turn it into the driver's pixels.
    fn raster(&self, doc: &Doc, options: &[(&str, &str)], colors: Colors, dir: &Folder) -> Raster {
        let options = options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let request = PrintRequest { printer: self.queue.clone(), options, copies: 1, colors, lighter: 0.0 };
        let job = self.session.job(doc, &request).unwrap();
        std::fs::write(dir.file("job.pdf"), job.pdf).unwrap();
        let settings: Vec<String> = job.plan.options.iter().map(|(k, v)| format!("{k}={v}")).collect();
        self.rasterise(&dir.file("job.pdf"), settings, dir)
    }

    fn rasterise(&self, pdf: &Path, settings: Vec<String>, dir: &Folder) -> Raster {
        // Epson's own step before macOS draws the page.
        let prepared = dir.file("prepared.pdf");
        run(self.filter("pdftopdf2", &settings, dir).arg(pdf), None, &prepared);
        let mut draw = Command::new("/usr/sbin/cupsfilter");
        draw.args(["-p", &self.ppd, "-i", "application/pdf", "-m", "application/vnd.cups-raster"]);
        for setting in &settings {
            draw.args(["-o", setting]);
        }
        run(draw.arg(&prepared), None, &dir.file("page.ras"));
        Raster::read(std::fs::read(dir.file("page.ras")).unwrap(), settings)
    }

    /// What Epson's driver tells the printer about a page.
    fn send(&self, page: &Raster, dir: &Folder) -> Sent {
        std::fs::write(dir.file("page.ras"), [&page.head[..], &page.pixels].concat()).unwrap();
        run(&mut self.filter("rastertoescpII", &page.settings, dir), Some(&dir.file("page.ras")), &dir.file("sent"));
        Sent::read(&std::fs::read(dir.file("sent")).unwrap())
    }

    /// One of Epson's filters the way the print system starts it.
    fn filter(&self, name: &str, settings: &[String], dir: &Folder) -> Command {
        let mut c = Command::new(format!("{FILTERS}/{name}.app/Contents/MacOS/{name}"));
        // Run like this it can't ask the printer anything, and would wait for an answer.
        c.arg0(&self.queue).args(["901", "printery", "test", "1", &format!("{} EPIJ_Bidi_Com=0", settings.join(" "))]);
        c.env("TMPDIR", &dir.0).env("LANG", "en_US.UTF-8").env("CHARSET", "utf-8").env("PPD", &self.ppd).env("PRINTER", &self.queue);
        c.env("CONTENT_TYPE", "application/pdf").env("DEVICE_URI", "file:/dev/null").env("CUPS_SERVERROOT", "/etc/cups").env("CUPS_DATADIR", "/usr/share/cups");
        c
    }
}

fn run(command: &mut Command, input: Option<&Path>, output: &Path) {
    let stdin = input.map_or(Stdio::null(), |f| File::open(f).unwrap().into());
    let mut child = command.stdin(stdin).stdout(File::create(output).unwrap()).stderr(Stdio::null()).spawn().unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            panic!("{command:?} hangs");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A folder for one job's files, which take up to 300 MB.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("printery-driver-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Four jobs at a time: a page takes a lot of memory.
fn side_by_side<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    static ONE_TEST_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_TEST_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for some in items.chunks(4) {
        out.extend(std::thread::scope(|s| {
            let running: Vec<_> = some.iter().map(|item| s.spawn(|| work(item))).collect();
            running.into_iter().map(|r| r.join().unwrap()).collect::<Vec<R>>()
        }));
    }
    out
}

/// A page as pixels, the way macOS hands it to the driver.
struct Raster {
    settings: Vec<String>,
    head: Vec<u8>,
    w: usize,
    h: usize,
    pixels: Vec<u8>,
}

impl Raster {
    fn read(mut file: Vec<u8>, settings: Vec<String>) -> Self {
        let pixels = file.split_off(4 + 1796);
        assert_eq!(&file[..4], b"3SaR", "an uncompressed CUPS raster");
        let number = |at: usize| u32::from_le_bytes(file[4 + at..][..4].try_into().unwrap()) as usize;
        let (w, h) = (number(372), number(376));
        assert_eq!((number(392), pixels.len()), (w * 3, w * h * 3), "one page in RGB");
        Raster { settings, head: file, w, h, pixels }
    }

    fn dark(&self, x: usize, y: usize) -> bool {
        self.pixels[(y * self.w + x) * 3 + 1] < 128
    }

    /// Left, top, right and bottom of everything dark.
    fn dark_box(&self) -> [f32; 4] {
        let mut b = [usize::MAX, usize::MAX, 0, 0];
        for y in 0..self.h {
            if let Some(x) = (0..self.w).find(|x| self.dark(*x, y)) {
                let right = (0..self.w).rev().find(|x| self.dark(*x, y)).unwrap() + 1;
                b = [b[0].min(x), b[1].min(y), b[2].max(right), y + 1];
            }
        }
        b.map(|v| v as f32)
    }

    fn clear(&mut self) {
        self.pixels.fill(255);
    }

    fn blacken(&mut self, x: std::ops::Range<usize>, y: std::ops::Range<usize>) {
        for y in y {
            self.pixels[(y * self.w + x.start) * 3..(y * self.w + x.end) * 3].fill(0);
        }
    }
}

/// What the printer would receive.
struct Sent {
    paper: u8,
    quality: u8,
    dpi: u32,
    /// How the printer treats the colours: 4 leaves them alone, 6 takes them for Adobe RGB, 19 for
    /// sRGB to be made vivid.
    color: u8,
    /// From the paper's top left corner to the first pixel that's sent.
    left: f32,
    top: f32,
    /// The bands of 16 lines that have ink, by their first line.
    bands: Vec<usize>,
}

impl Sent {
    /// ESC/P-R: every command is ESC, its class, the length of what follows its name, and that name.
    fn read(data: &[u8]) -> Self {
        let start = b"\x1b(R\x06\x00\x00ESCPR";
        let mut at = data.windows(start.len()).position(|w| w == start).expect("the driver prints a page") + start.len();
        let mut commands: Vec<(String, &[u8])> = Vec::new();
        while data[at] == 0x1b && !b"@(".contains(&data[at + 1]) {
            let len = u32::from_le_bytes(data[at + 2..at + 6].try_into().unwrap()) as usize;
            commands.push((format!("{} {}", data[at + 1] as char, String::from_utf8_lossy(&data[at + 6..at + 10])), &data[at + 10..at + 10 + len]));
            at += 10 + len;
        }
        let find = |name: &str| commands.iter().find(|(n, _)| n == name).unwrap().1;
        let (quality, job) = (find("q setq"), find("j setj"));
        let offset = |i: usize| i16::from_be_bytes([job[i], job[i + 1]]) as f32;
        let bands: Vec<&[u8]> = commands.iter().filter(|(n, _)| n == "d bsnd").map(|(_, d)| *d).collect();
        // All empty bands are alike, and there's no shorter one.
        let mut short: Vec<&[u8]> = bands.iter().map(|b| &b[7..]).filter(|b| b.len() + 7 == bands.iter().map(|b| b.len()).min().unwrap()).collect();
        short.sort_unstable();
        let empty = short.chunk_by(|a, b| a == b).max_by_key(|same| same.len()).map_or(&[][..], |same| same[0]);
        Sent {
            paper: quality[0],
            quality: quality[1],
            dpi: [360, 720][job[job.len() - 2] as usize],
            color: find("p setq")[2],
            top: offset(8),
            left: offset(10),
            bands: bands.iter().filter(|b| &b[7..] != empty).map(|b| u32::from_be_bytes(b[3..7].try_into().unwrap()) as usize).collect(),
        }
    }

    /// Where ink starts and ends, in mm from the paper's top edge. Exact to 0.6 mm.
    fn ink_rows(&self) -> (f32, f32) {
        (mm(self.bands[0] as f32 + self.top), mm(self.bands[self.bands.len() - 1] as f32 + 16.0 + self.top))
    }
}

/// Asks the print system about jobs and the printer, without changing anything.
#[test]
fn the_print_system_answers() {
    let Some(d) = Driver::find() else { return };
    let finished = Command::new("lpstat").args(["-W", "completed", "-o", &d.queue]).output().unwrap().stdout;
    if let Some(id) = String::from_utf8_lossy(&finished).split_whitespace().next() {
        let job = cups::job(&d.queue, id);
        println!("{job:?}");
        assert!(matches!(job.state, JobState::Done | JobState::Cancelled | JobState::Failed), "{job:?} is over");
    }
    assert_eq!(cups::job(&d.queue, &format!("{}-999999", d.queue)).state, JobState::Unknown);
    println!("not finished: {:?}, switched on: {:?}", cups::open_jobs(&d.queue), cups::is_on(&d.queue));
}

/// A picture with something in every corner.
fn picture(dir: &Folder, w: u32, h: u32) -> Photo {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 200 / w) as u8 + 30, (y * 200 / h) as u8 + 20, ((x + y) % 97) as u8 + 60]));
    img.save(dir.file("photo.png")).unwrap();
    Photo { path: dir.file("photo.png").to_string_lossy().into_owned(), ..Default::default() }
}

fn black(dir: &Folder) -> Photo {
    image::RgbImage::new(60, 60).save(dir.file("black.png")).unwrap();
    Photo { path: dir.file("black.png").to_string_lossy().into_owned(), ..Default::default() }
}

/// The driver quietly changes combinations it doesn't have, which ruins prints. So every one has
/// to arrive the way it was chosen.
#[test]
fn every_print_mode_arrives_as_chosen() {
    let Some(d) = Driver::find() else { return };
    use Layout::*;
    type Mode<'a> = (&'a str, Layout, &'a [(&'a str, &'a str)], Colors, (u8, u8, u32, u8));
    let (own, screen) = (Colors::Printer, Colors::Screen);
    let modes: [Mode; 20] = [
        ("a4", Borderless, &[GLOSSY, BEST], own, (0x26, 2, 720, 6)),
        ("4x6", Borderless, &[GLOSSY, BEST], own, (0x26, 2, 720, 6)),
        ("4x6", Borderless, &[GLOSSY], own, (0x26, 2, 720, 6)),
        ("4x6", Bordered, &[GLOSSY, BEST], own, (0x26, 2, 720, 6)),
        ("4x6", Borderless, &[GLOSSY, ("EPIJ_Qual", "305")], own, (0x26, 1, 720, 6)),
        ("4x6", Borderless, &[("EPIJ_Medi", "13"), BEST], own, (0x0b, 2, 720, 6)),
        ("4x6", Borderless, &[("EPIJ_Medi", "13"), ("EPIJ_Qual", "308")], own, (0x0b, 0, 360, 6)),
        ("5x7", Borderless, &[("EPIJ_Medi", "15")], own, (0x0c, 2, 720, 6)),
        ("4x6", Borderless, &[("EPIJ_Medi", "145")], own, (0x34, 2, 720, 6)),
        ("a4", Four, &[("EPIJ_Medi", "12")], own, (0x05, 2, 720, 6)),
        ("a4", Bordered, &[], own, (0x00, 1, 360, 0x13)),
        ("a5", Bordered, &[("EPIJ_Qual", "304")], own, (0x00, 2, 720, 0x13)),
        ("4x6", Borderless, &[GLOSSY, BEST, ("EPIJ_CCor", "4")], own, (0x26, 2, 720, 0)),
        ("4x6", Borderless, &[GLOSSY, BEST, ("EPIJ_CMat", "3")], own, (0x26, 2, 720, 4)),
        ("4x6", Borderless, &[GLOSSY, BEST, ("EPIJ_CMat", "1")], own, (0x26, 2, 720, 6)),
        ("4x6", Borderless, &[GLOSSY, BEST], screen, (0x26, 2, 720, 4)),
        ("a4", Four, &[("EPIJ_Medi", "145")], screen, (0x34, 2, 720, 4)),
        ("a4", Borderless, &[("EPIJ_Medi", "145"), BEST], screen, (0x34, 2, 720, 4)),
        ("5x7", Borderless, &[("EPIJ_Medi", "12")], screen, (0x05, 2, 720, 4)),
        ("a4", Bordered, &[], screen, (0x00, 1, 360, 0x13)),
    ];
    let arrived = side_by_side(&modes, |(paper, layout, options, colors, _)| {
        let dir = Folder::new();
        let doc = Doc { photos: vec![picture(&dir, 600, 900)], ..d.doc(paper, *layout) };
        let sent = d.send(&d.raster(&doc, options, *colors, &dir), &dir);
        (sent.paper, sent.quality, sent.dpi, sent.color)
    });
    for (mode, arrived) in modes.iter().zip(arrived) {
        assert_eq!(arrived, mode.4, "paper, quality, dpi and colour for {:?} on {} with {:?}", mode.1, mode.0, mode.2);
    }
}

/// How the driver enlarges and crops borderless pages, measured with patterns made for it. If a
/// new version of the driver does it differently, `borderless_mount` has to follow.
#[test]
fn borderless_pages_lie_where_the_driver_puts_them() {
    let Some(d) = Driver::find() else { return };
    let papers: Vec<&PaperSupport> = d.papers.iter().filter(|p| p.borderless).collect();
    assert_eq!(papers.len(), 7, "all sizes the L8050 has without a border");
    side_by_side(&papers, |paper| {
        let dir = Folder::new();
        let doc = Doc { photos: vec![black(&dir)], ..d.doc(paper.id, Layout::Borderless) };
        let mut page = d.raster(&doc, &[GLOSSY, BEST], Colors::Printer, &dir);
        page.clear();
        // Lines 49 rows apart move on by one row in the bands of 16, which tells the row exactly.
        const FIRST: usize = 300;
        (0..16).for_each(|k| page.blacken(0..page.w, FIRST + 49 * k..FIRST + 49 * k + 1));
        // A staircase from the left: the first step that shows tells the column.
        const STAIRS: usize = 1300;
        (0..60).for_each(|k| page.blacken(0..k, STAIRS + 32 * k..STAIRS + 32 * (k + 1)));
        let sent = d.send(&page, &dir);
        let has = |row: usize| sent.bands.contains(&(row / 16 * 16));
        let cut_top = (0..200).find(|cut| (0..16).all(|k| has(FIRST + 49 * k - cut))).expect("the lines are there");
        let step = (0..60).find(|k| has(STAIRS + 32 * k + 8 - cut_top)).expect("the staircase is there");
        let cut_left = step - 1;

        let at = (cut_left as f32 - sent.left, cut_top as f32 - sent.top);
        let mount = epson::borderless_mount(paper.w_mm, paper.h_mm, DPI, page.w as f32 / px(paper.w_mm));
        let off = (at.0 - mount.x as f32, at.1 - mount.y as f32);
        println!("{:6} paper at {at:?} of {} × {}, {off:?} from where Printery expects it", paper.id, page.w, page.h);
        assert!(off.0.abs() <= 4.0 && off.1.abs() <= 4.0, "{}: more than 0.14 mm off: {off:?}", paper.id);
        assert!(page.w.abs_diff(mount.w as usize) <= 6 && page.h.abs_diff(mount.h as usize) <= 6, "{}", paper.id);
    });
}

/// Where a black print ends up on the paper, in mm: left, top, width, height.
fn on_paper(d: &Driver, doc: &Doc, options: &[(&str, &str)], colors: Colors, dir: &Folder) -> [f32; 4] {
    let page = d.raster(doc, options, colors, dir);
    let [x0, y0, x1, y1] = page.dark_box();
    let sent = d.send(&page, dir);
    let p = d.papers.iter().find(|p| p.id == doc.paper).unwrap();
    // Pages with margins begin at the margin; on borderless ones the paper lies somewhere inside.
    let (left, top) = if sent.left < 0.0 {
        let m = epson::borderless_mount(p.w_mm, p.h_mm, DPI, page.w as f32 / px(p.w_mm));
        (-(m.x as f32), -(m.y as f32))
    } else {
        (sent.left, sent.top)
    };
    [mm(x0 + left), mm(y0 + top), mm(x1 - x0), mm(y1 - y0)]
}

#[test]
fn free_prints_have_their_exact_size_and_place() {
    let Some(d) = Driver::find() else { return };
    let cases = [
        ("a4", false, [20.0, 30.0, 100.0, 150.0]),
        ("a4", false, [40.0, 60.0, 35.0, 45.0]), // a passport photo
        ("a4", false, [0.0, 0.0, 101.6, 152.4]),
        ("a4", false, [108.4, 144.6, 101.6, 152.4]),
        ("a4", true, [15.0, 25.0, 90.0, 60.0]),
        ("4x6", false, [10.0, 10.0, 50.0, 70.0]),
        ("4x6", false, [0.0, 0.0, 60.0, 90.0]),
        ("5x7", false, [0.0, 20.0, 80.0, 60.0]),
        ("3.5x5", false, [28.9, 37.0, 60.0, 90.0]),
        ("letter", false, [115.9, 0.0, 100.0, 80.0]),
    ];
    side_by_side(&cases, |(paper, landscape, asked)| {
        let dir = Folder::new();
        let [x, y, w, h] = *asked;
        let placements = vec![Placement { x, y, w, h, ..Default::default() }];
        let doc = Doc { landscape: *landscape, photos: vec![black(&dir)], placements, ..d.doc(paper, Layout::Free) };
        let got = on_paper(&d, &doc, &[GLOSSY, BEST], Colors::Printer, &dir);
        // Landscape pages are turned a quarter clockwise on their way to the printer.
        let want = if *landscape { [210.0 - y - h, x, h, w] } else { *asked };
        println!("{paper:6} asked {want:?}, got {got:.2?}");
        // Prints that end at the paper's edge go on past it, so only what's inside counts.
        let p = d.papers.iter().find(|p| p.id == *paper).unwrap();
        let ends = |b: [f32; 4]| [b[0].max(0.0), b[1].max(0.0), (b[0] + b[2]).min(p.w_mm), (b[1] + b[3]).min(p.h_mm)];
        for (g, w) in ends(got).iter().zip(ends(want)) {
            assert!((g - w).abs() < 0.2, "{paper}: asked {want:?}, got {got:?}");
        }
    });
}

/// The preview shows the whole photo, so none of it may be cut off by the driver's enlargement.
#[test]
fn borderless_photos_keep_their_edges() {
    let Some(d) = Driver::find() else { return };
    let cases = [("4x6", Colors::Printer), ("4x6", Colors::Screen), ("a4", Colors::Screen), ("5x7", Colors::Printer)];
    side_by_side(&cases, |(paper, colors)| {
        let dir = Folder::new();
        let p = d.papers.iter().find(|p| p.id == *paper).unwrap();
        // White, with a black line of 1 mm all around, 1 mm away from the edge.
        const PER_MM: f32 = 20.0;
        let (w, h) = ((p.w_mm * PER_MM) as u32, (p.h_mm * PER_MM) as u32);
        let line = |x: u32, y: u32| [x, y, w - 1 - x, h - 1 - y].into_iter().min().unwrap() as f32 / PER_MM;
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([if (1.0..2.0).contains(&line(x, y)) { 0 } else { 255 }; 3]));
        img.save(dir.file("frame.png")).unwrap();
        let photo = Photo { path: dir.file("frame.png").to_string_lossy().into_owned(), ..Default::default() };
        let got = on_paper(&d, &Doc { photos: vec![photo], ..d.doc(paper, Layout::Borderless) }, &[GLOSSY, BEST], *colors, &dir);
        println!("{paper:6} line from {got:.2?}");
        for (g, w) in got.iter().zip([1.0, 1.0, p.w_mm - 2.0, p.h_mm - 2.0]) {
            assert!((g - w).abs() < 0.2, "{paper}: the line is at {got:?}");
        }
    });
}

/// The driver's page for discs is as large as A4, but it only lets ink through where the tray
/// holds the disc.
#[test]
fn disc_labels_land_on_the_disc() {
    let Some(d) = Driver::find() else { return };
    let (cx, cy) = epson::disc_centre((210.0, 297.0));
    let dir = Folder::new();
    let label = |background: &str| Doc { mode: Mode::Disc, disc: Disc { background: background.into(), ..Default::default() }, ..d.doc("a4", Layout::Borderless) };

    let mut page = d.raster(&label("#000000"), &[], Colors::Printer, &dir);
    let sent = d.send(&page, &dir);
    assert_eq!((sent.paper, sent.quality, sent.dpi), (0x5b, 2, 720));
    let [x0, y0, x1, y1] = page.dark_box();
    let middle = (mm((x0 + x1) / 2.0 + sent.left), mm((y0 + y1) / 2.0 + sent.top));
    assert!((middle.0 - cx).abs() < 0.1 && (middle.1 - cy).abs() < 0.1, "the label's middle is at {middle:?}");
    // All of it gets through: 116 mm, give or take a band.
    let (from, to) = sent.ink_rows();
    assert!((from - (cy - 58.0)).abs() < 0.7 && (to - (cy + 58.0)).abs() < 0.7, "ink from {from} to {to} mm");
    assert_eq!(sent.bands.len(), (sent.bands[sent.bands.len() - 1] - sent.bands[0]) / 16 + 1, "without gaps");

    // The driver's own idea of where the disc is: everything black, and what comes out.
    page.blacken(0..page.w, 0..page.h);
    let (from, to) = d.send(&page, &dir).ink_rows();
    assert!(((from + to) / 2.0 - cy).abs() < 0.4 && (118.0..124.0).contains(&(to - from)), "the disc reaches from {from} to {to} mm");
    // Across, in strips next to its middle: ink just inside the left and right edges, none outside.
    let strips = [(0.0, cx - 62.0), (0.0, cx - 59.0), (cx + 62.0, 208.0), (cx + 59.0, 208.0)];
    let width = page.w;
    let x = |v: f32| ((px(v) - sent.left).max(0.0) as usize).min(width);
    page.clear();
    for (k, (from, to)) in strips.iter().enumerate() {
        let y = (px(cy - 6.0 + 3.0 * k as f32) - sent.top) as usize;
        page.blacken(x(*from)..x(*to), y..y + 40);
    }
    let bands = d.send(&page, &dir).bands;
    let seen = |k: usize| bands.contains(&((px(cy - 6.0 + 3.0 * k as f32) - sent.top) as usize / 16 * 16 + 16));
    assert_eq!([0, 1, 2, 3].map(seen), [false, true, false, true], "the disc's left and right edges");
}
