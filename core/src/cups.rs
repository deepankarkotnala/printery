//! Talks to the macOS print system (CUPS) through its standard command-line
//! tools — `lpstat`, `lpoptions`, `lp` — which ship with every Mac. No private
//! APIs, no Epson code: the installed Epson driver (or AirPrint) does the rest.

use crate::epson;
use crate::job::{Mount, PRINT_DPI};
use crate::layout;
use crate::model::{Doc, Mode};
use crate::paper::{self, Paper};
use crate::ppd::{self, PageSize, Ppd, PpdOption};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Rendering finer than this only takes longer.
const MAX_DPI: f32 = 720.0;

fn tool(name: &str) -> String {
    // GUI apps get a minimal PATH; this is where macOS has the CUPS tools.
    let full = ["/usr/bin", "/usr/sbin"].map(|dir| format!("{dir}/{name}"));
    full.into_iter().find(|f| Path::new(f).exists()).unwrap_or_else(|| name.to_string())
}

fn run(name: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(tool(name))
        .args(args)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .map_err(|e| format!("Could not run {name}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("{name} failed ({})", out.status) } else { err });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PrinterInfo {
    /// CUPS queue name, e.g. `EPSON_L8050_Series`.
    pub name: String,
    /// Human name, e.g. `EPSON L8050 Series`.
    pub description: String,
    pub is_default: bool,
    /// `idle`, `printing` or `disabled`.
    pub state: String,
    #[serde(skip)]
    pub ppd_path: Option<String>,
}

pub fn list_printers() -> Result<Vec<PrinterInfo>, String> {
    let default = run("lpstat", &["-d"])
        .ok()
        .and_then(|s| s.split_once(':').map(|(_, n)| n.trim().to_string()))
        .filter(|n| !n.is_empty());
    // `lpstat` exits non-zero when no printers are installed — that's an empty list.
    let text = run("lpstat", &["-l", "-p"]).unwrap_or_default();
    Ok(parse_lpstat(&text, default.as_deref()))
}

fn parse_lpstat(text: &str, default: Option<&str>) -> Vec<PrinterInfo> {
    let mut printers: Vec<PrinterInfo> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("printer ") {
            let name = rest.split_whitespace().next().unwrap_or_default().to_string();
            let state = if rest.contains("disabled") {
                "disabled"
            } else if rest.contains("now printing") {
                "printing"
            } else {
                "idle"
            };
            printers.push(PrinterInfo {
                is_default: Some(name.as_str()) == default,
                description: name.replace('_', " "),
                name,
                state: state.into(),
                ppd_path: None,
            });
        } else if let Some(p) = printers.last_mut() {
            let t = line.trim();
            if let Some(d) = t.strip_prefix("Description:") {
                if !d.trim().is_empty() {
                    p.description = d.trim().to_string();
                }
            } else if let Some(i) = t.strip_prefix("Interface:") {
                p.ppd_path = Some(i.trim().to_string());
            }
        }
    }
    printers
}

/// Where the driver options came from.
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum OptionSource {
    Ppd,
    Lpoptions,
    None,
}

pub fn load_ppd(printer: &str) -> (Ppd, OptionSource) {
    let interface = list_printers()
        .ok()
        .and_then(|ps| ps.into_iter().find(|p| p.name == printer))
        .and_then(|p| p.ppd_path)
        .filter(|p| p.ends_with(".ppd"));
    let files = interface
        .into_iter()
        .chain([format!("/etc/cups/ppd/{printer}.ppd"), format!("/private/etc/cups/ppd/{printer}.ppd")]);
    for f in files {
        if let Ok(bytes) = std::fs::read(&f) {
            return (parse_ppd(&bytes), OptionSource::Ppd);
        }
    }
    // cupsd also serves every queue's PPD on localhost.
    let url = format!("http://localhost:631/printers/{}.ppd", url_path(printer));
    if let Ok(out) = Command::new(tool("curl")).args(["-fsS", "--max-time", "3", &url]).output() {
        if out.status.success() && out.stdout.starts_with(b"*PPD-Adobe") {
            return (parse_ppd(&out.stdout), OptionSource::Ppd);
        }
    }
    match run("lpoptions", &["-p", printer, "-l"]) {
        Ok(t) if !t.trim().is_empty() => (ppd::parse_lpoptions(&t), OptionSource::Lpoptions),
        _ => (Ppd::default(), OptionSource::None),
    }
}

fn parse_ppd(bytes: &[u8]) -> Ppd {
    let mut ppd = ppd::parse(&ppd::decode_bytes(bytes));
    ppd.modes = ppd.machine_data.as_deref().and_then(epson::read_modes).unwrap_or_default();
    ppd
}

fn url_path(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Which driver option plays which part. Epson uses `EPIJ_*`; AirPrint queues
/// use the standard CUPS names.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Roles {
    pub media_type: Option<String>,
    pub quality: Option<String>,
    pub source: Option<String>,
    /// Epson "Page Setup": Standard / Borderless / CD-DVD.
    pub page_setup: Option<String>,
    /// Epson's own paper-size option, kept in step with PageSize.
    pub size_aux: Option<String>,
}

fn find_role(ppd: &Ppd, keys: &[&str], labels: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| ppd.option(k))
        .or_else(|| {
            ppd.options.iter().find(|o| {
                let l = o.label.to_lowercase();
                labels.iter().any(|w| l == *w)
            })
        })
        .map(|o| o.key.clone())
}

pub fn roles(ppd: &Ppd) -> Roles {
    Roles {
        media_type: find_role(ppd, &["EPIJ_Medi", "MediaType", "media-type"], &["media type", "paper type", "type"]),
        quality: find_role(ppd, &["EPIJ_Qual", "cupsPrintQuality", "print-quality", "OutputMode"], &["print quality", "quality"]),
        source: find_role(ppd, &["EPIJ_FdSo", "InputSlot", "media-source"], &["paper source", "source"]),
        page_setup: find_role(ppd, &["EPIJ_PSrc"], &["page setup"]),
        size_aux: find_role(ppd, &["EPIJ_Size"], &[]),
    }
}

/// How each of our paper sizes is supported by this printer.
#[derive(Clone, Debug, Serialize)]
pub struct PaperSupport {
    pub id: &'static str,
    pub name: &'static str,
    /// Upright.
    pub w_mm: f32,
    pub h_mm: f32,
    pub photo: bool,
    pub supported: bool,
    pub borderless: bool,
    pub margin_mm: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct PrinterDetails {
    pub name: String,
    pub nickname: String,
    pub source: OptionSource,
    pub options: Vec<PpdOption>,
    pub sizes: Vec<PageSize>,
    pub roles: Roles,
    /// Options the app decides itself, so the UI doesn't offer them.
    pub managed: Vec<String>,
    /// Paper type → qualities the driver has for it (empty if it doesn't say).
    pub qualities: BTreeMap<String, Vec<String>>,
    pub papers: Vec<PaperSupport>,
    pub disc: bool,
}

pub fn details(name: &str, ppd: &Ppd, source: OptionSource) -> PrinterDetails {
    let roles = roles(ppd);
    let no_sizes = ppd.sizes.is_empty();
    let has_setup = |pred: fn(&str) -> bool| {
        roles
            .page_setup
            .as_ref()
            .and_then(|k| ppd.option(k))
            .is_some_and(|o| o.choices.iter().any(|c| pred(&c.label)))
    };
    let papers = paper::PAPERS
        .iter()
        .map(|p| {
            let std_size = pick_size(ppd, p, false);
            PaperSupport {
                id: p.id,
                name: p.name,
                w_mm: p.w_mm,
                h_mm: p.h_mm,
                photo: p.photo,
                supported: no_sizes || std_size.is_some(),
                borderless: can_be_borderless(ppd, p),
                margin_mm: std_size.filter(|s| !s.is_borderless()).map_or(3.0, |s| s.max_margin_mm()),
            }
        })
        .collect();
    let decided = [&roles.page_setup, &roles.size_aux].into_iter().flatten().map(String::as_str);
    let epson_only: &[&str] = if epson::is_epson(ppd) { &epson::MANAGED } else { &[] };
    let managed = ["PageSize", "PageRegion"].into_iter().chain(decided).chain(epson_only.iter().copied()).map(String::from).collect();
    let mut qualities: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for m in &ppd.modes {
        qualities.entry(m.media.clone()).or_default().push(m.quality.clone());
    }
    PrinterDetails {
        name: name.to_string(),
        nickname: ppd.nickname.clone(),
        source,
        options: ppd.options.clone(),
        sizes: ppd.sizes.clone(),
        disc: disc_size(ppd).is_some() || has_setup(paper::is_disc_label),
        roles,
        managed,
        qualities,
        papers,
    }
}

fn same_size(s: &PageSize, p: &Paper) -> bool {
    let close = |a: f32, b: f32| (a - b).abs() < 2.0;
    (close(s.w_mm, p.w_mm) && close(s.h_mm, p.h_mm)) || (close(s.w_mm, p.h_mm) && close(s.h_mm, p.w_mm))
}

/// Best driver page size for a paper; prefers the borderless variant when asked.
fn pick_size<'a>(ppd: &'a Ppd, p: &Paper, borderless: bool) -> Option<&'a PageSize> {
    let matches: Vec<&PageSize> = ppd
        .sizes
        .iter()
        .filter(|s| same_size(s, p) && !paper::is_disc_label(&s.label) && !paper::is_disc_label(&s.key))
        .collect();
    matches
        .iter()
        .find(|s| s.is_borderless() == borderless)
        .or_else(|| matches.first())
        .copied()
}

/// Whether this paper can be printed to its edges. A driver that lists borderless sizes
/// means exactly those: asked for another one, Epson's silently prints at a lower quality.
fn can_be_borderless(ppd: &Ppd, p: &Paper) -> bool {
    if ppd.sizes.iter().any(PageSize::is_borderless) {
        return pick_size(ppd, p, true).is_some_and(PageSize::is_borderless);
    }
    let setup = roles(ppd).page_setup.and_then(|k| ppd.option(&k).map(|o| choose(o, paper::is_borderless_label).is_some()));
    ppd.sizes.is_empty() || (pick_size(ppd, p, false).is_some() && setup == Some(true))
}

fn disc_size(ppd: &Ppd) -> Option<&PageSize> {
    ppd.sizes
        .iter()
        .find(|s| paper::is_disc_label(&s.label) || paper::is_disc_label(&s.key))
        .or_else(|| {
            ppd.sizes.iter().find(|s| (s.w_mm - s.h_mm).abs() < 1.0 && (115.0..=130.0).contains(&s.w_mm))
        })
}

fn choose(opt: &PpdOption, pred: impl Fn(&str) -> bool) -> Option<String> {
    opt.choices.iter().find(|c| pred(&c.label) || pred(&c.key)).map(|c| c.key.clone())
}

/// Who turns colours into ink.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colors {
    /// The printer, with its maker's idea of a nice photo.
    #[default]
    Printer,
    /// Printery, to match the screen, with the profile its maker measured for the paper.
    Screen,
}

/// The exact `-o key=value` options for a job.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub options: BTreeMap<String, String>,
    /// Driver page size used (also preselected in the macOS print dialog).
    pub page_size: Option<String>,
    /// Whether the sheet is printed to its edges.
    pub borderless: bool,
    /// Density to render the page at, so one pixel here is one pixel in the driver.
    pub dpi: f32,
    /// Makes up for the driver enlarging borderless pages, and puts discs in their place.
    pub mount: Option<Mount>,
    /// What was asked for, or what's possible with this paper.
    pub colors: Colors,
    /// The colour profile (a file) that says how this paper shows colours, if there is one.
    pub profile: Option<String>,
    pub warnings: Vec<String>,
}

/// Starts from the user's choices and sets everything the document dictates
/// (paper size, borderless, CD/DVD tray) so the two can't disagree, then the
/// resolution and colour settings the driver needs for that paper.
pub fn plan(ppd: &Ppd, doc: &Doc, user: &BTreeMap<String, String>, colors: Colors) -> Plan {
    let mut plan = Plan { options: BTreeMap::new(), page_size: None, borderless: false, dpi: PRINT_DPI, mount: None, colors: Colors::Printer, profile: None, warnings: Vec::new() };
    let opts = &mut plan.options;
    for (k, v) in user {
        if ppd.option(k).is_some_and(|o| o.choice(v).is_some()) {
            opts.insert(k.clone(), v.clone());
        }
    }
    let roles = roles(ppd);
    let opt = |k: &Option<String>| k.as_ref().and_then(|k| ppd.option(k));
    let disc = doc.mode == Mode::Disc;
    let paper = paper::find(&doc.paper);
    let to_edge = layout::reaches_edge(doc);
    let borderless = to_edge && paper.is_none_or(|p| can_be_borderless(ppd, p));
    if to_edge && !borderless {
        let name = paper.map_or(doc.paper.as_str(), |p| p.name);
        plan.warnings.push(format!("This printer can't print {name} to the edge: the outer {:.0} mm will stay white.", doc.margin_mm));
    }
    plan.borderless = borderless;

    // Page size.
    let size = if disc {
        disc_size(ppd)
    } else {
        paper.and_then(|p| pick_size(ppd, p, borderless))
    };
    match size {
        Some(s) => {
            plan.page_size = Some(s.key.clone());
            opts.insert("PageSize".into(), s.key.clone());
            if ppd.option("PageRegion").is_some_and(|o| o.choice(&s.key).is_some()) {
                opts.insert("PageRegion".into(), s.key.clone());
            }
        }
        None if ppd.sizes.is_empty() => {
            // No size list (AirPrint via lpoptions, or no driver): let CUPS map a custom size.
            let (w, h) = layout::paper_size(doc).unwrap_or((101.6, 152.4));
            opts.insert("media".into(), format!("Custom.{:.1}x{:.1}mm", w, h));
        }
        None => plan.warnings.push(if disc {
            "This printer's driver doesn't list a CD/DVD page size.".into()
        } else {
            format!("This printer's driver doesn't list {}.", paper.map_or(doc.paper.as_str(), |p| p.name))
        }),
    }

    // Epson "Page Setup": Standard / Borderless / CD-DVD.
    if let Some(o) = opt(&roles.page_setup) {
        let pick = if disc {
            choose(o, paper::is_disc_label)
        } else if borderless {
            choose(o, paper::is_borderless_label)
        } else {
            choose(o, |l| !paper::is_borderless_label(l) && !paper::is_disc_label(l))
        };
        if let Some(v) = pick {
            opts.insert(o.key.clone(), v);
        } else if borderless {
            plan.warnings.push("This printer doesn't offer borderless printing.".into());
        }
    }

    // Epson's duplicate paper-size option.
    if let Some(o) = opt(&roles.size_aux) {
        let pick = if disc {
            choose(o, |l| paper::is_disc_label(l) || paper::label_has(&paper::normalize(l), "12x12"))
        } else {
            paper.and_then(|p| choose(o, |l| p.aliases.iter().any(|a| paper::label_has(&paper::normalize(l), a))))
        };
        if let Some(v) = pick {
            opts.insert(o.key.clone(), v);
        }
    }

    // Paper source and media type follow the CD/DVD tray.
    if let Some(o) = opt(&roles.source) {
        let current = opts.get(&o.key).cloned().unwrap_or_else(|| o.default.clone());
        let is_disc_choice = |k: &str| o.choice(k).is_some_and(|c| paper::is_disc_label(&c.label) || paper::is_disc_label(&c.key));
        if disc {
            if let Some(v) = choose(o, paper::is_disc_label) {
                opts.insert(o.key.clone(), v);
            }
        } else if is_disc_choice(&current) {
            if let Some(c) = o.choices.iter().find(|c| !is_disc_choice(&c.key)) {
                opts.insert(o.key.clone(), c.key.clone());
            }
        }
    }
    if let Some(o) = opt(&roles.media_type) {
        let current = opts.get(&o.key).cloned().unwrap_or_else(|| o.default.clone());
        let current_is_disc = o.choice(&current).is_some_and(|c| paper::is_disc_label(&c.label));
        if disc && !current_is_disc {
            if let Some(v) = choose(o, paper::is_disc_label) {
                opts.insert(o.key.clone(), v);
            }
        } else if !disc && current_is_disc {
            opts.insert(o.key.clone(), o.default.clone());
        }
    }

    epson::complete(ppd, user, borderless, opts);
    if epson::is_epson(ppd) {
        let media = opts.get(epson::MEDIA).cloned().unwrap_or_default();
        let in_color = opts.get("EPIJ_Ink_").is_none_or(|v| v != "0");
        plan.profile = epson::paper_profile(ppd, &media).filter(|_| in_color).map(String::from);
        if colors == Colors::Screen && plan.profile.is_some() {
            epson::leave_colors_alone(ppd, opts);
            plan.colors = Colors::Screen;
        }
        plan.dpi = opts.get("Resolution").and_then(|r| epson::dpi(r)).unwrap_or(PRINT_DPI);
        if let (Some(p), Some(s)) = (paper.filter(|_| borderless), size) {
            plan.mount = Some(epson::borderless_mount(p.w_mm, p.h_mm, plan.dpi, s.borderless_scale));
        }
    } else if let Some(quality) = opt(&roles.quality) {
        // AirPrint and other drivers. A paper gets the quality its macOS preset has ("Photo on
        // Glossy Paper"), unless the user picked one.
        if let Some(media) = opt(&roles.media_type).filter(|_| !user.contains_key(&quality.key)) {
            let paper = opts.get(&media.key).unwrap_or(&media.default);
            let preset = ppd.presets.iter().filter(|p| p.get(&media.key) == Some(paper)).find_map(|p| p.get(&quality.key));
            if let Some(q) = preset.filter(|q| quality.choice(q).is_some()) {
                opts.insert(quality.key.clone(), q.clone());
            }
        }
        let mut dpi = quality.choice(opts.get(&quality.key).unwrap_or(&quality.default)).and_then(|c| c.dpi).unwrap_or(PRINT_DPI);
        while dpi > MAX_DPI {
            dpi /= 2.0;
        }
        plan.dpi = dpi;
    }
    if let Some(s) = size.filter(|_| disc) {
        let page = (s.w_mm, s.h_mm);
        let centre = if epson::is_epson(ppd) { epson::disc_centre(page) } else { (page.0 / 2.0, page.1 / 2.0) };
        plan.mount = Some(Mount::for_disc(page, centre, plan.dpi));
    }
    plan
}

/// Sends a PDF to the queue; returns the CUPS job id (e.g. `EPSON_L8050_Series-42`).
pub fn submit(printer: &str, file: &Path, title: &str, copies: u32, options: &BTreeMap<String, String>) -> Result<String, String> {
    let copies = copies.clamp(1, 99).to_string();
    let file = file.to_string_lossy();
    let pairs: Vec<String> = options.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let mut args: Vec<&str> = vec!["-d", printer, "-n", &copies, "-t", title];
    for p in &pairs {
        args.push("-o");
        args.push(p);
    }
    args.push(&file);
    let out = run("lp", &args)?;
    // "request id is EPSON_L8050_Series-42 (1 file(s))"
    out.split("request id is ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .map(str::to_string)
        .ok_or_else(|| format!("Unexpected reply from lp: {}", out.trim()))
}

/// How a job's title starts, to know Printery's own ones.
pub const JOB_PREFIX: &str = "Printery - ";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    /// Not sent to the printer yet, or not all of it.
    Waiting,
    Printing,
    Done,
    Cancelled,
    Failed,
    /// The print system doesn't know it any more.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Job {
    /// As `lp` reports it, e.g. `EPSON_L8050_Series-42`.
    pub id: String,
    pub state: JobState,
    /// What it's waiting for or why it failed, in words.
    pub problem: Option<String>,
}

pub fn job(printer: &str, id: &str) -> Job {
    let number = id.rsplit('-').next().unwrap_or_default();
    let answer = ask(printer, "Get-Job-Attributes", &format!("ATTR integer job-id {number}")).unwrap_or_default();
    let found = parse_jobs(printer, &answer).pop().map(|(job, _)| job);
    found.unwrap_or(Job { id: id.into(), state: JobState::Unknown, problem: None })
}

/// Printery's jobs that aren't finished, also those from the last time it ran.
pub fn open_jobs(printer: &str) -> Vec<Job> {
    let answer = ask(printer, "Get-Jobs", "ATTR boolean my-jobs true\nATTR keyword which-jobs not-completed").unwrap_or_default();
    parse_jobs(printer, &answer).into_iter().filter(|(_, title)| title.starts_with(JOB_PREFIX)).map(|(job, _)| job).collect()
}

pub fn cancel(id: &str) -> Result<(), String> {
    run("cancel", &[id]).map(|_| ())
}

/// Asks the print system about its jobs in its own language, IPP. `lpstat` doesn't tell a
/// finished job from one that failed.
fn ask(printer: &str, operation: &str, question: &str) -> Result<String, String> {
    let request = format!(
        "{{\nOPERATION {operation}\nGROUP operation-attributes-tag\nATTR charset attributes-charset utf-8\n\
         ATTR language attributes-natural-language en\nATTR uri printer-uri $uri\nATTR name requesting-user-name $user\n{question}\n\
         ATTR keyword requested-attributes job-id,job-name,job-state,job-printer-state-reasons,job-printer-state-message\n}}\n"
    );
    let fail = |e: std::io::Error| format!("Could not run ipptool: {e}");
    let mut child = Command::new(tool("ipptool"))
        .args(["-tv", &format!("ipp://localhost/printers/{}", url_path(printer)), "/dev/stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(fail)?;
    child.stdin.take().expect("it's piped").write_all(request.as_bytes()).map_err(fail)?;
    let out = child.wait_with_output().map_err(fail)?;
    // It repeats the request first.
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split_once("RECEIVED:").map(|(_, answer)| answer.to_string()).unwrap_or_default())
}

/// The jobs in an answer of `ipptool`, with their titles.
fn parse_jobs(printer: &str, answer: &str) -> Vec<(Job, String)> {
    let read = |part: &str| {
        // "    job-state (enum) = processing"
        let values: BTreeMap<&str, &str> = part
            .lines()
            .filter_map(|l| l.trim().split_once(" (")?.1.split_once(") = ").map(|(_, v)| (l.trim().split(' ').next().unwrap_or_default(), v.trim())))
            .collect();
        let state = match *values.get("job-state")? {
            "completed" => JobState::Done,
            "canceled" => JobState::Cancelled,
            "aborted" => JobState::Failed,
            "processing" => JobState::Printing,
            _ => JobState::Waiting,
        };
        let value = |name: &str| values.get(name).copied().unwrap_or_default();
        let over = matches!(state, JobState::Done | JobState::Cancelled);
        let problem = if over { None } else { problem(value("job-printer-state-reasons"), value("job-printer-state-message")) };
        Some((Job { id: format!("{printer}-{}", values.get("job-id")?), state, problem }, value("job-name").to_string()))
    };
    answer.split("-- separator --").filter_map(read).collect()
}

/// What keeps a printer from going on. The print system has fixed names for the usual reasons
/// and sometimes a message of its own.
fn problem(reasons: &str, message: &str) -> Option<String> {
    const KNOWN: [(&str, &str); 12] = [
        ("media-jam", "Paper is stuck in the printer"),
        ("media-empty", "The printer is out of paper"),
        ("media-needed", "The printer is out of paper"),
        ("input-tray-missing", "The printer’s paper tray is missing"),
        ("cover-open", "A cover of the printer is open"),
        ("door-open", "A cover of the printer is open"),
        ("marker-supply-empty", "The printer is out of ink"),
        ("paused", "The printer is paused in System Settings → Printers & Scanners"),
        ("offline", "Printer is off or not connected"),
        ("shutdown", "Printer is off or not connected"),
        ("timed-out", "Printer is off or not connected"),
        ("connecting-to-device", "Connecting to the printer…"),
    ];
    let known = KNOWN.iter().find(|(name, _)| reasons.split(',').any(|r| r.trim().starts_with(name)));
    known.map(|(_, words)| words.to_string()).or_else(|| Some(message.to_string()).filter(|m| !m.is_empty()))
}

/// Whether the printer is switched on and connected right now. That takes macOS up to four
/// seconds to find out. `None` if there's no telling, as with printers that have a fixed address.
pub fn is_on(printer: &str) -> Option<bool> {
    let device = run("lpstat", &["-v", printer]).ok()?.lines().next()?.split_once(": ")?.1.to_string();
    let (kind, _) = device.split_once("://")?;
    if !["dnssd", "usb"].contains(&kind) {
        return None;
    }
    let seen = run("lpinfo", &["--timeout", "4", "--include-schemes", kind, "-v"]).ok()?;
    Some(lists_device(&seen, &device))
}

/// Whether a list from `lpinfo` has this device. What follows a "?" is how to talk to it.
fn lists_device(list: &str, device: &str) -> bool {
    let plain = |d: &str| d.split('?').next().unwrap_or_default().trim_end_matches('/').to_string();
    list.lines().filter_map(|l| l.split_once(' ')).any(|(_, d)| plain(d) == plain(device))
}

/// Everything useful for debugging a printer setup, as plain text.
pub fn diagnostics(printer: &str) -> String {
    let mut out = String::new();
    let mut section = |title: &str, body: String| {
        out.push_str(&format!("## {title}\n{}\n\n", body.trim_end()));
    };
    section("lpstat -l -p", run("lpstat", &["-l", "-p", printer]).unwrap_or_else(|e| e));
    section("lpoptions -l", run("lpoptions", &["-p", printer, "-l"]).unwrap_or_else(|e| e));
    let (ppd, source) = load_ppd(printer);
    let mut s = format!("source: {source:?}\nnickname: {}\n", ppd.nickname);
    for o in &ppd.options {
        s.push_str(&format!("{} / {} [{}] default={}\n", o.key, o.label, o.group, o.default));
        for c in &o.choices {
            s.push_str(&format!("    {} = {}\n", c.key, c.label));
        }
    }
    for z in &ppd.sizes {
        s.push_str(&format!(
            "size {} / {}: {:.1} x {:.1} mm, margins {:?}\n",
            z.key, z.label, z.w_mm, z.h_mm, z.margins_mm
        ));
    }
    section("Parsed driver options", s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Layout;
    use crate::ppd::SAMPLE_EPSON;

    fn epson() -> Ppd {
        ppd::parse(SAMPLE_EPSON)
    }

    #[test]
    fn lpstat_parsing() {
        let text = "printer EPSON_L8050_Series is idle.  enabled since Mon Oct 20 10:00:00 2026\n\tForm mounted:\n\tDescription: EPSON L8050 Series\n\tInterface: /private/etc/cups/ppd/EPSON_L8050_Series.ppd\nprinter Office disabled since Mon -\n\tDescription: \n";
        let ps = parse_lpstat(text, Some("EPSON_L8050_Series"));
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].description, "EPSON L8050 Series");
        assert!(ps[0].is_default);
        assert_eq!(ps[0].ppd_path.as_deref(), Some("/private/etc/cups/ppd/EPSON_L8050_Series.ppd"));
        assert_eq!(ps[1].state, "disabled");
        assert_eq!(ps[1].description, "Office");
    }

    #[test]
    fn jobs_and_what_became_of_them() {
        // As `ipptool` answers on macOS 27, shortened.
        let answer = |state: &str, reasons: &str, message: &str| format!(" 218 bytes in response
        status-code = successful-ok (successful-ok)
        attributes-charset (charset) = utf-8
        job-name (nameWithoutLanguage) = Printery - 2 photos on a4
        job-id (integer) = 64
        job-state (enum) = {state}
        job-state-reasons (keyword) = processing-to-stop-point
        job-printer-state-message (textWithoutLanguage) = {message}
        job-printer-state-reasons (keyword) = {reasons}
");
        let read = |state: &str, reasons: &str, message: &str| {
            let (job, title) = parse_jobs("EPSON", &answer(state, reasons, message)).pop().unwrap();
            assert_eq!((job.id.as_str(), title.starts_with(JOB_PREFIX)), ("EPSON-64", true));
            (job.state, job.problem)
        };
        let says = |text: &str| Some(text.to_string());
        assert_eq!(read("completed", "none", ""), (JobState::Done, None));
        assert_eq!(read("canceled", "none", "Unable to write print data: Broken pipe"), (JobState::Cancelled, None));
        assert_eq!(read("aborted", "none", "Filter failed"), (JobState::Failed, says("Filter failed")));
        assert_eq!(read("processing", "none", ""), (JobState::Printing, None));
        assert_eq!(read("processing", "connecting-to-device,offline-report", "").1, says("Printer is off or not connected"));
        assert_eq!(read("processing", "media-empty-error", "x").1, says("The printer is out of paper"));
        assert_eq!(read("pending", "paused", "").0, JobState::Waiting);

        let two = format!("{}        -- separator --\n{}", answer("pending", "none", ""), answer("processing", "none", "").replace("Printery - 2 photos on a4", "Letter (draft) = final"));
        let titles: Vec<String> = parse_jobs("EPSON", &two).into_iter().map(|(_, t)| t).collect();
        assert_eq!(titles, ["Printery - 2 photos on a4", "Letter (draft) = final"]);
        assert!(parse_jobs("EPSON", " 72 bytes in response\n        status-code = client-error-not-found (gone)\n").is_empty());
    }

    #[test]
    fn printers_that_are_on() {
        let list = "network dnssd://EPSON%20L8050%20Series._pdl-datastream._tcp.local./\ndirect usb://EPSON/L8050?serial=123\n";
        assert!(lists_device(list, "dnssd://EPSON%20L8050%20Series._pdl-datastream._tcp.local./?bidi"));
        assert!(lists_device(list, "usb://EPSON/L8050?serial=123"));
        assert!(!lists_device(list, "dnssd://EPSON%20L8050%20Series%20(2)._pdl-datastream._tcp.local./?bidi"));
        assert!(!lists_device("", "usb://EPSON/L8050"));
    }

    #[test]
    fn roles_found() {
        let r = roles(&epson());
        assert_eq!(r.media_type.as_deref(), Some("EPIJ_Medi"));
        assert_eq!(r.quality.as_deref(), Some("EPIJ_Qual"));
        assert_eq!(r.source.as_deref(), Some("EPIJ_FdSo"));
        assert_eq!(r.page_setup.as_deref(), Some("EPIJ_PSrc"));
        assert_eq!(r.size_aux.as_deref(), Some("EPIJ_Size"));
    }

    #[test]
    fn borderless_4x6_plan() {
        let doc = Doc { paper: "4x6".into(), layout: Layout::Borderless, ..Default::default() };
        let mut user = BTreeMap::new();
        user.insert("EPIJ_Medi".to_string(), "92".to_string());
        user.insert("EPIJ_Qual".to_string(), "306".to_string());
        user.insert("Bogus".to_string(), "1".to_string());
        let p = plan(&epson(), &doc, &user, Colors::Printer);
        assert_eq!(p.options.get("PageSize").map(String::as_str), Some("EPKG.NMgn"));
        assert_eq!(p.options.get("EPIJ_PSrc").map(String::as_str), Some("3"));
        assert_eq!(p.options.get("EPIJ_Size").map(String::as_str), Some("74"));
        assert_eq!(p.options.get("EPIJ_Medi").map(String::as_str), Some("92"));
        assert_eq!(p.options.get("EPIJ_Qual").map(String::as_str), Some("306"));
        assert_eq!(p.options.get("Resolution").map(String::as_str), Some("720x720dpi"));
        assert_eq!(p.options.get("APCustomColorMatchingProfile").map(String::as_str), Some("AdobeRGB"));
        assert_eq!(p.dpi, 720.0);
        let mount = p.mount.expect("makes up for the driver's enlargement, so the photo keeps its edges");
        assert_eq!((mount.w, mount.h, mount.page_mm), (3053, 4579, (101.6, 152.4)));
        assert!(!p.options.contains_key("Bogus"));
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn bordered_a4_plan() {
        let doc = Doc { paper: "a4".into(), layout: Layout::Four, ..Default::default() };
        let p = plan(&epson(), &doc, &BTreeMap::new(), Colors::Printer);
        assert_eq!(p.options.get("PageSize").map(String::as_str), Some("A4"));
        assert_eq!(p.options.get("PageRegion").map(String::as_str), Some("A4"));
        assert_eq!(p.options.get("EPIJ_PSrc").map(String::as_str), Some("2"));
        assert_eq!(p.options.get("EPIJ_Size").map(String::as_str), Some("1"));
        assert_eq!(p.options.get("EPIJ_Bdls").map(String::as_str), Some("0"));
        assert_eq!(p.dpi, 360.0, "plain paper, normal quality");
    }

    #[test]
    fn free_layout_keeps_margins_unless_a_print_reaches_the_edge() {
        let glossy = BTreeMap::from([("EPIJ_Medi".to_string(), "92".to_string())]);
        let doc = |paper: &str, x: f32| Doc {
            paper: paper.into(),
            layout: Layout::Free,
            photos: vec![Default::default()],
            placements: vec![crate::model::Placement { x, y: 20.0, w: 50.0, h: 50.0, ..Default::default() }],
            ..Default::default()
        };
        let inside = plan(&epson(), &doc("4x6", 10.0), &glossy, Colors::Printer);
        assert_eq!((inside.page_size.as_deref(), inside.options["EPIJ_PSrc"].as_str()), (Some("EPKG"), "2"));
        assert_eq!((inside.borderless, inside.dpi, inside.mount), (false, 720.0, None), "printed as it is");

        let edge = plan(&epson(), &doc("4x6", 0.0), &glossy, Colors::Printer);
        assert_eq!((edge.page_size.as_deref(), edge.options["EPIJ_PSrc"].as_str()), (Some("EPKG.NMgn"), "3"));
        let mount = edge.mount.expect("makes up for the driver's enlargement");
        assert!(edge.borderless && edge.dpi == 720.0 && mount.w == 3053 && edge.warnings.is_empty());

        // The driver has no borderless A5, and would quietly lower the quality.
        let a5 = plan(&epson(), &doc("a5", 0.0), &glossy, Colors::Printer);
        assert_eq!((a5.page_size.as_deref(), a5.options["EPIJ_PSrc"].as_str(), a5.mount), (Some("A5"), "2", None));
        assert_eq!(a5.warnings.len(), 1);
    }

    #[test]
    fn disc_plan_switches_tray_and_back() {
        let doc = Doc { mode: Mode::Disc, ..Default::default() };
        let p = plan(&epson(), &doc, &BTreeMap::new(), Colors::Printer);
        assert_eq!(p.options.get("PageSize").map(String::as_str), Some("A4.ManuCDR"));
        assert_eq!(p.options.get("EPIJ_PSrc").map(String::as_str), Some("25"));
        assert_eq!(p.options.get("EPIJ_FdSo").map(String::as_str), Some("2"));
        assert_eq!(p.options.get("EPIJ_Medi").map(String::as_str), Some("26"));
        assert_eq!(p.options.get("EPIJ_Size").map(String::as_str), Some("43"));
        assert_eq!(p.options.get("EPIJ_Qual").map(String::as_str), Some("306"), "the only quality for discs");
        assert_eq!(p.options.get("Resolution").map(String::as_str), Some("720x720dpi"));
        let mount = p.mount.expect("the disc has its place on the tray's page");
        assert_eq!((mount.x, mount.y, mount.w, mount.h), (423, 211, 5952, 8418));
        assert_eq!(epson::disc_centre((120.0, 120.0)), (60.0, 60.0), "some drivers have a page the size of the disc");

        // Back to photos with stale disc choices remembered: they get reset.
        let photos = Doc::default();
        let p2 = plan(&epson(), &photos, &p.options, Colors::Printer);
        assert_eq!(p2.options.get("EPIJ_FdSo").map(String::as_str), Some("11"));
        assert_eq!(p2.options.get("EPIJ_Medi").map(String::as_str), Some("0"));
    }

    #[test]
    fn details_for_epson() {
        let d = details("EPSON_L8050_Series", &epson(), OptionSource::Ppd);
        assert!(d.disc);
        let a4 = d.papers.iter().find(|p| p.id == "a4").unwrap();
        assert!(a4.supported && a4.borderless);
        assert!((a4.margin_mm - 3.0).abs() < 0.1);
        let letter = d.papers.iter().find(|p| p.id == "letter").unwrap();
        assert!(!letter.supported);
        let d5x7 = d.papers.iter().find(|p| p.id == "5x7").unwrap();
        assert!(!d5x7.supported, "only sizes with a PageSize entry count");
        let a5 = d.papers.iter().find(|p| p.id == "a5").unwrap();
        assert!(a5.supported && !a5.borderless, "the driver lists borderless sizes, and A5 isn't one");
        assert!(d.managed.iter().any(|k| k == "Resolution"));
    }

    /// Shortened from what macOS writes for an AirPrint photo printer.
    const SAMPLE_AIRPRINT: &str = r#"*PPD-Adobe: "4.3"
*APAirPrint: True
*NickName: "EPSON L8050 Series-AirPrint"
*OpenUI *cupsPrintQuality/Quality: PickOne
*DefaultcupsPrintQuality: Normal
*cupsPrintQuality Normal: "<</cupsInteger1 4 /HWResolution[360 360]>>setpagedevice"
*cupsPrintQuality High: "<</cupsInteger1 5 /HWResolution[720 720]>>setpagedevice"
*CloseUI: *cupsPrintQuality
*OpenUI *PageSize/Media Size: PickOne
*DefaultPageSize: A4
*PageSize 4x6: "<</PageSize[288.0000 432.0000]/ImagingBBox null/Orientation 0>>setpagedevice"
*PageSize 4x6.Fullbleed: "<</PageSize[288.0000 432.0000]/ImagingBBox null/Orientation 0>>setpagedevice"
*PageSize A5: "<</PageSize[419.5276 595.2756]/ImagingBBox null/Orientation 0>>setpagedevice"
*CloseUI: *PageSize
*PaperDimension 4x6: "288.0000 432.0000"
*ImageableArea 4x6: "8.5039 8.5039 279.4961 423.4961"
*PaperDimension 4x6.Fullbleed: "288.0000 432.0000"
*ImageableArea 4x6.Fullbleed: "0.0000 0.0000 288.0000 432.0000"
*PaperDimension A5: "419.5276 595.2756"
*ImageableArea A5: "8.5039 8.5039 411.0236 586.7717"
*OpenUI *MediaType/MediaType: PickOne
*MediaType stationery: ""
*MediaType photographic-high-gloss: ""
*MediaType any/Any: ""
*DefaultMediaType: any
*CloseUI: *MediaType
*APPrinterPreset Photo_on_High_Gloss_Paper/Photo on High Gloss Paper: "
	*cupsPrintQuality High
	*Duplex None
	*MediaType photographic-high-gloss
	com.apple.print.preset.quality high
	"
*End
"#;

    #[test]
    fn airprint_photos_get_the_best_quality_and_its_resolution() {
        let ppd = ppd::parse(SAMPLE_AIRPRINT);
        let user = |list: &[(&str, &str)]| list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let doc = Doc { paper: "4x6".into(), layout: Layout::Borderless, ..Default::default() };
        let glossy = ("MediaType", "photographic-high-gloss");
        let p = plan(&ppd, &doc, &user(&[glossy]), Colors::Printer);
        assert_eq!(p.options, user(&[("PageSize", "4x6.Fullbleed"), glossy, ("cupsPrintQuality", "High")]));
        assert_eq!((p.dpi, p.mount.is_none(), p.warnings.len()), (720.0, true, 0));
        let p = plan(&ppd, &doc, &user(&[glossy, ("cupsPrintQuality", "Normal")]), Colors::Printer);
        assert_eq!((p.dpi, p.options["cupsPrintQuality"].as_str()), (360.0, "Normal"), "the user's choice counts");
        assert_eq!(plan(&ppd, &doc, &BTreeMap::new(), Colors::Printer).dpi, 360.0);

        let d = details("Epson", &ppd, OptionSource::Ppd);
        let label = d.options.iter().find(|o| o.key == "MediaType").unwrap().choice(glossy.1).unwrap().label.as_str();
        assert_eq!((label, d.roles.quality.as_deref()), ("Photographic high gloss", Some("cupsPrintQuality")));
        let paper = |id| d.papers.iter().find(|p| p.id == id).map(|p| (p.supported, p.borderless)).unwrap();
        assert_eq!((paper("4x6"), paper("a5"), paper("letter")), ((true, true), (true, false), (false, false)));
    }

    #[test]
    fn matching_the_screen_needs_a_profile_for_the_paper() {
        let doc = Doc { paper: "4x6".into(), layout: Layout::Borderless, ..Default::default() };
        let on = |media: &str, colors| plan(&epson(), &doc, &BTreeMap::from([("EPIJ_Medi".to_string(), media.to_string())]), colors);
        let p = on("92", Colors::Screen);
        assert_eq!((p.colors, p.profile.as_deref()), (Colors::Screen, Some("/Profiles/Ultra Glossy.icc")));
        // The numbers have to arrive as they are, but on the same paper and in the same quality.
        assert_eq!(p.options.get("EPIJ_CMat").map(String::as_str), Some("3"));
        assert_eq!(p.options.get("APCustomColorMatchingProfile").map(String::as_str), Some("AdobeRGB"));
        let photo = on("92", Colors::Printer);
        assert_eq!((photo.colors, photo.profile), (Colors::Printer, p.profile));
        for key in ["EPIJ_Medi", "EPIJ_Qual", "Resolution", "PageSize"] {
            assert_eq!(photo.options.get(key), p.options.get(key), "{key}");
        }
        assert_eq!(on("12", Colors::Screen).profile.as_deref(), Some("/Profiles/Matte.icc"));
        // "Standard" isn't a paper, so nothing changes on plain paper.
        let plain = on("0", Colors::Screen);
        assert_eq!((plain.colors, &plain.profile, &plain.options), (Colors::Printer, &None, &on("0", Colors::Printer).options));
    }

    #[test]
    fn no_driver_info_means_custom_media() {
        let p = plan(&Ppd::default(), &Doc::default(), &BTreeMap::new(), Colors::Printer);
        assert_eq!(p.options.get("media").map(String::as_str), Some("Custom.101.6x152.4mm"));
        assert_eq!(p.dpi, PRINT_DPI);
    }
}
