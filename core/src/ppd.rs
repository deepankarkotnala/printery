//! Reads the printer's PPD (PostScript Printer Description) file: every driver
//! option with human-readable labels, plus exact page sizes and printable areas.
//!
//! Epson's macOS driver names options with numeric codes (`EPIJ_Medi 92`), so the
//! labels in the PPD are the only way to show "Premium Photo Paper Glossy" etc.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Choice {
    pub key: String,
    pub label: String,
    /// The resolution that comes with this choice, as with AirPrint's qualities.
    #[serde(skip)]
    pub dpi: Option<f32>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PpdOption {
    pub key: String,
    pub label: String,
    pub group: String,
    pub default: String,
    pub choices: Vec<Choice>,
}

impl PpdOption {
    pub fn choice(&self, key: &str) -> Option<&Choice> {
        self.choices.iter().find(|c| c.key == key)
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PageSize {
    pub key: String,
    pub label: String,
    pub w_mm: f32,
    pub h_mm: f32,
    /// Unprintable margins in mm: left, bottom, right, top.
    pub margins_mm: [f32; 4],
    /// How much the driver enlarges borderless pages so ink reaches past the paper's edge.
    pub borderless_scale: f32,
}

impl PageSize {
    pub fn is_borderless(&self) -> bool {
        self.margins_mm.iter().all(|m| *m < 0.3) || crate::paper::is_borderless_label(&self.label) || crate::paper::is_borderless_label(&self.key)
    }

    pub fn max_margin_mm(&self) -> f32 {
        self.margins_mm.iter().cloned().fold(0.0, f32::max)
    }
}

/// A paper + quality pair the Epson driver really has a print mode for.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PrintMode {
    pub media: String,
    pub quality: String,
    /// The driver's own ranking: 0 = draft … 2 = best.
    pub level: i64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Ppd {
    pub nickname: String,
    pub options: Vec<PpdOption>,
    pub sizes: Vec<PageSize>,
    /// The driver's built-in presets ("Photo on Epson Ultra Glossy", …): option → choice.
    pub presets: Vec<BTreeMap<String, String>>,
    /// Colour profiles that come with the driver: name → file.
    pub profiles: Vec<(String, String)>,
    /// Folder with Epson's data files for this printer model, if the PPD names one.
    pub machine_data: Option<String>,
    /// Filled in from `machine_data`; empty when the driver doesn't say.
    pub modes: Vec<PrintMode>,
}

impl Ppd {
    pub fn option(&self, key: &str) -> Option<&PpdOption> {
        self.options.iter().find(|o| o.key == key)
    }
}

const PT_TO_MM: f32 = 25.4 / 72.0;

/// PPDs are Latin-1 or UTF-8.
pub fn decode_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// One `*Keyword Option/Translation: Value` statement.
struct Stmt<'a> {
    keyword: &'a str,
    option: &'a str,
    translation: &'a str,
    value: String,
}

fn statements(text: &str) -> Vec<Stmt<'_>> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix('*') else { continue };
        if rest.starts_with('%') || rest.starts_with("End") {
            continue;
        }
        let (head, value) = match rest.find(':') {
            Some(i) => (&rest[..i], rest[i + 1..].trim()),
            None => (rest, ""),
        };
        let mut value = value.to_string();
        // Quoted values may run over several lines.
        if value.starts_with('"') && (value.len() == 1 || !value[1..].contains('"')) {
            for next in lines.by_ref() {
                value.push('\n');
                value.push_str(next);
                if next.contains('"') {
                    break;
                }
            }
        }
        let (keyword, spec) = match head.find(char::is_whitespace) {
            Some(i) => (&head[..i], head[i..].trim()),
            None => (head, ""),
        };
        let (option, translation) = match spec.find('/') {
            Some(i) => (&spec[..i], &spec[i + 1..]),
            None => (spec, ""),
        };
        out.push(Stmt { keyword, option, translation, value });
    }
    out
}

/// Translation strings may embed bytes as `<E4>` hex.
fn translate(s: &str) -> String {
    if !s.contains('<') {
        return s.trim().to_string();
    }
    let mut bytes = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let hex: String = chars.by_ref().take_while(|&c| c != '>').filter(|c| !c.is_whitespace()).collect();
            if hex.len().is_multiple_of(2) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                for i in (0..hex.len()).step_by(2) {
                    bytes.push(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(b'?'));
                }
                continue;
            }
            bytes.push(b'<');
            bytes.extend_from_slice(hex.as_bytes());
            bytes.push(b'>');
        } else {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    decode_bytes(&bytes).trim().to_string()
}

fn unquote(v: &str) -> &str {
    v.trim().trim_matches('"').trim()
}

fn nums(v: &str) -> Vec<f32> {
    unquote(v).split_whitespace().filter_map(|n| n.parse().ok()).collect()
}

pub fn parse(text: &str) -> Ppd {
    let stmts = statements(text);
    let mut ppd = Ppd::default();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut defaults: HashMap<&str, String> = HashMap::new();
    let mut group = String::from("General");
    let mut dims: HashMap<&str, (f32, f32)> = HashMap::new();
    let mut areas: HashMap<&str, [f32; 4]> = HashMap::new();
    let mut size_labels: HashMap<&str, String> = HashMap::new();
    let mut size_order: Vec<&str> = Vec::new();
    let mut scales: HashMap<&str, f32> = HashMap::new();
    let (mut driver_dir, mut machine) = (None, None);

    for s in &stmts {
        match s.keyword {
            "NickName" | "ModelName" if ppd.nickname.is_empty() || s.keyword == "NickName" => {
                ppd.nickname = unquote(&s.value).to_string();
            }
            "OpenGroup" => {
                let v = s.value.trim();
                group = translate(v.split_once('/').map_or(v, |(_, t)| t));
            }
            "CloseGroup" => group = String::from("General"),
            "EPIJDriverBasePath" => driver_dir = Some(unquote(&s.value)),
            "EPIJMachineBundleName" => machine = Some(unquote(&s.value)),
            "APPrinterPreset" => ppd.presets.push(preset(&s.value)),
            "cupsICCProfile" => ppd.profiles.push((translate(s.translation), unquote(&s.value).to_string())),
            "OpenUI" | "JCLOpenUI" => {
                let key = s.option.trim_start_matches('*').to_string();
                let label = if s.translation.is_empty() { key.clone() } else { translate(s.translation) };
                index.insert(key.clone(), ppd.options.len());
                ppd.options.push(PpdOption { key, label, group: group.clone(), default: String::new(), choices: Vec::new() });
            }
            "PaperDimension" => {
                if let [w, h, ..] = nums(&s.value)[..] {
                    dims.insert(s.option, (w, h));
                }
            }
            "ImageableArea" => {
                if let [a, b, c, d, ..] = nums(&s.value)[..] {
                    areas.insert(s.option, [a, b, c, d]);
                }
            }
            kw if kw.starts_with("Default") && s.option.is_empty() => {
                defaults.insert(&kw[7..], s.value.trim().to_string());
            }
            kw if !s.option.is_empty() && !kw.contains('.') => {
                if let Some(&i) = index.get(kw) {
                    let label = if s.translation.is_empty() { readable(s.option) } else { translate(s.translation) };
                    let opt = &mut ppd.options[i];
                    if opt.choice(s.option).is_none() {
                        opt.choices.push(Choice { key: s.option.to_string(), label: label.clone(), dpi: hw_resolution(&s.value) });
                    }
                    if kw == "PageSize" && !size_labels.contains_key(s.option) {
                        size_labels.insert(s.option, label);
                        size_order.push(s.option);
                        if let Some(scale) = borderless_scale(&s.value) {
                            scales.insert(s.option, scale);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    for opt in &mut ppd.options {
        opt.default = defaults
            .get(opt.key.as_str())
            .cloned()
            .filter(|d| opt.choice(d).is_some())
            .or_else(|| opt.choices.first().map(|c| c.key.clone()))
            .unwrap_or_default();
    }

    for key in size_order {
        let Some(&(w, h)) = dims.get(key) else { continue };
        let [llx, lly, urx, ury] = areas.get(key).copied().unwrap_or([0.0, 0.0, w, h]);
        ppd.sizes.push(PageSize {
            key: key.to_string(),
            label: size_labels.get(key).cloned().unwrap_or_else(|| key.to_string()),
            w_mm: w * PT_TO_MM,
            h_mm: h * PT_TO_MM,
            margins_mm: [llx * PT_TO_MM, lly * PT_TO_MM, (w - urx).max(0.0) * PT_TO_MM, (h - ury).max(0.0) * PT_TO_MM],
            borderless_scale: scales.get(key).copied().unwrap_or(1.0),
        });
    }
    if let (Some(dir), Some(machine)) = (driver_dir, machine) {
        ppd.machine_data = Some(format!("{dir}/Machine/{machine}/Contents/Resources"));
    }
    ppd
}

/// A preset's body is a list of `*Option choice` lines.
fn preset(value: &str) -> BTreeMap<String, String> {
    value
        .lines()
        .filter_map(|l| l.trim().strip_prefix('*')?.split_once(' '))
        .map(|(k, v)| (k.to_string(), v.trim().trim_matches('"').to_string()))
        .collect()
}

/// `<</PageSize[595 842]/cupsBorderlessScalingFactor 1.03>>setpagedevice` → 1.03
fn borderless_scale(code: &str) -> Option<f32> {
    let rest = code.split("cupsBorderlessScalingFactor").nth(1)?.trim_start();
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
    rest[..end].parse().ok().filter(|s| (1.0..1.2).contains(s))
}

/// `<</cupsInteger1 5 /HWResolution[720 720]>>setpagedevice` → 720
fn hw_resolution(code: &str) -> Option<f32> {
    code.split_once("HWResolution[").and_then(|(_, numbers)| crate::epson::dpi(numbers))
}

/// AirPrint names choices the printer has no label for by keyword: `photographic-high-gloss`.
fn readable(key: &str) -> String {
    let mut label = key.to_string();
    if key.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
        label = label.replace('-', " ");
        label[..1].make_ascii_uppercase();
    }
    label
}

/// Fallback when the PPD file can't be read: `lpoptions -l` lists options and
/// choice keywords (no choice labels, no sizes).
pub fn parse_lpoptions(text: &str) -> Ppd {
    let mut ppd = Ppd::default();
    for line in text.lines() {
        let Some((head, choices)) = line.split_once(':') else { continue };
        let (key, label) = head.split_once('/').unwrap_or((head, head));
        let mut opt = PpdOption {
            key: key.trim().to_string(),
            label: label.trim().to_string(),
            group: "General".into(),
            default: String::new(),
            choices: Vec::new(),
        };
        for c in choices.split_whitespace() {
            let k = c.trim_start_matches('*');
            if c.starts_with('*') {
                opt.default = k.to_string();
            }
            opt.choices.push(Choice { key: k.to_string(), label: readable(k), dpi: None });
        }
        if opt.default.is_empty() {
            opt.default = opt.choices.first().map(|c| c.key.clone()).unwrap_or_default();
        }
        ppd.options.push(opt);
    }
    ppd
}

#[cfg(any(test, feature = "test-printer"))]
pub(crate) const SAMPLE_EPSON: &str = r#"*PPD-Adobe: "4.3"
*NickName: "EPSON L8050 Series"
*EPIJDriverBasePath: "/Library/Printers/EPSON/InkjetPrinter2"
*EPIJMachineBundleName: "EP22C0604W.data"
*cupsICCProfile ..1/EPSON L8050 Series Standard: "/Profiles/Standard.icc"
*cupsICCProfile ..2/EPSON L8050 Series Ultra Glossy: "/Profiles/Ultra Glossy.icc"
*cupsICCProfile ..7/EPSON L8050 Series Matte: "/Profiles/Matte.icc"
*APPrinterPreset Preset_0_1_3_0/Photo on Plain paper: "
*EPIJ_Medi 0
*EPIJ_Qual 304
*Resolution 720x720dpi
com.apple.print.preset.quality high"
*fr.APPrinterPreset Preset_0_1_3_0/Photo sur papier ordinaire: ""
*End
*APPrinterPreset Preset_12_1_3_0/Photo on Epson Matte: "
*EPIJ_Medi 12
*EPIJ_Qual 306
*Resolution 720x720dpi
com.apple.print.preset.quality high"
*End
*APPrinterPreset Preset_92_1_3_0/Photo on Epson Ultra Glossy: "
*EPIJ_Medi 92
*EPIJ_Ink_ 1
*EPIJ_Mode 3
*EPIJ_Qual 306
*Resolution 720x720dpi
com.apple.print.preset.quality high"
*End
*APPrinterPreset PresetGeneral_0_1_3_1/Color on Plain paper: "
*EPIJ_Medi 0
*EPIJ_Qual 303
*Resolution 360x360dpi
com.apple.print.preset.quality mid"
*End
*OpenGroup: General/General
*OpenUI *PageSize/Paper Size: PickOne
*OrderDependency: 10 AnySetup *PageSize
*DefaultPageSize: A4
*PageSize A4/A4: "<</PageSize[595 842]/ImagingBBox null>>setpagedevice"
*PageSize A4.NMgn/A4 (Borderless): "<</PageSize[595 842]>>setpagedevice"
*PageSize EPKG/10 x 15 cm (4 x 6 in): "<</PageSize[288 432]>>setpagedevice"
*PageSize EPKG.NMgn/10 x 15 cm (4 x 6 in) (Borderless): "<</PageSize[288 432]/cupsBorderlessScalingFactor 1.06>>
setpagedevice"
*End
*PageSize A5/A5: "<</PageSize[420 595]>>setpagedevice"
*PageSize A4.ManuCDR/A4 (Disc<2F>ID Card Tray): "<</PageSize[595.20 841.80]/ImagingBBox null>>setpagedevice"
*CloseUI: *PageSize
*OpenUI *PageRegion: PickOne
*DefaultPageRegion: A4
*PageRegion A4/A4: ""
*PageRegion EPKG/10 x 15 cm (4 x 6 in): ""
*CloseUI: *PageRegion
*DefaultImageableArea: A4
*ImageableArea A4/A4: "8.5 8.5 586.5 833.5"
*ImageableArea A4.NMgn/A4 (Borderless): "0 0 595 842"
*ImageableArea EPKG/10 x 15 cm (4 x 6 in): "8.5 8.5 279.5 423.5"
*ImageableArea EPKG.NMgn: "0 0 288 432"
*ImageableArea A5: "8.5 8.5 411.5 586.5"
*ImageableArea A4.ManuCDR/A4 (Disc<2F>ID Card Tray): "8.40 8.39 586.80 833.40"
*PaperDimension A4/A4: "595 842"
*PaperDimension A4.NMgn: "595 842"
*PaperDimension EPKG: "288 432"
*PaperDimension EPKG.NMgn: "288 432"
*PaperDimension A5: "420 595"
*PaperDimension A4.ManuCDR/A4 (Disc<2F>ID Card Tray): "595.20 841.80"
*CloseGroup: General
*OpenGroup: EPIJ/Epson Settings
*OpenUI *EPIJ_PSrc/Page Setup: PickOne
*DefaultEPIJ_PSrc: 2
*EPIJ_PSrc 2/Standard: ""
*EPIJ_PSrc 3/Borderless: ""
*EPIJ_PSrc 25/Disc<2F>ID Card Tray: ""
*CloseUI: *EPIJ_PSrc
*OpenUI *EPIJ_Size/Paper Size: PickOne
*DefaultEPIJ_Size: 1
*EPIJ_Size 1/A4: ""
*EPIJ_Size 74/10 x 15 cm (4 x 6 in): ""
*EPIJ_Size 76/13 x 18 cm (5 x 7 in): ""
*EPIJ_Size 23/A5: ""
*EPIJ_Size 43/12 x 12 cm: ""
*CloseUI: *EPIJ_Size
*OpenUI *EPIJ_Medi/Media Type: PickOne
*DefaultEPIJ_Medi: 0
*EPIJ_Medi 0/Plain paper: ""
*EPIJ_Medi 145/Photo Paper Glossy: ""
*EPIJ_Medi 92/Epson Ultra Glossy: ""
*EPIJ_Medi 13/Epson Premium Glossy: ""
*EPIJ_Medi 12/Epson Matte: ""
*EPIJ_Medi 26/Disc Label: ""
*CloseUI: *EPIJ_Medi
*OpenUI *EPIJ_FdSo/Paper Source: PickOne
*DefaultEPIJ_FdSo: 11
*EPIJ_FdSo 11/Rear Paper Feed: ""
*EPIJ_FdSo 2/CD/DVD Tray: ""
*CloseUI: *EPIJ_FdSo
*OpenUI *EPIJ_Qual/Print Quality: PickOne
*DefaultEPIJ_Qual: 303
*EPIJ_Qual 302/Economy: ""
*EPIJ_Qual 303/Normal: ""
*EPIJ_Qual 308/Draft: ""
*EPIJ_Qual 304/Fine: ""
*EPIJ_Qual 305/Quality: ""
*EPIJ_Qual 306/High Quality: ""
*CloseUI: *EPIJ_Qual
*OpenUI *EPIJ_Ink_/Grayscale: PickOne
*DefaultEPIJ_Ink_: 1
*EPIJ_Ink_ 1/Off: ""
*EPIJ_Ink_ 0/On: ""
*CloseUI: *EPIJ_Ink_
*OpenUI *EPIJ_CMat/Color Settings: PickOne
*DefaultEPIJ_CMat: 0
*EPIJ_CMat 0/Manual Settings: ""
*EPIJ_CMat 1/PhotoEnhance: ""
*EPIJ_CMat 3/Off (No Color Adjustment): ""
*CloseUI: *EPIJ_CMat
*OpenUI *EPIJ_CCor/Mode: PickOne
*DefaultEPIJ_CCor: 12
*EPIJ_CCor 12/EPSON Vivid: ""
*EPIJ_CCor 3/EPSON Vivid: ""
*EPIJ_CCor 4/EPSON Standard: ""
*EPIJ_CCor 6/Adobe RGB: ""
*CloseUI: *EPIJ_CCor
*OpenUI *EPIJ_UEpL/EPSON Color LUT: PickOne
*DefaultEPIJ_UEpL: 0
*EPIJ_UEpL 0/Normal: ""
*EPIJ_UEpL 1/APF LUT: ""
*CloseUI: *EPIJ_UEpL
*OpenUI *EPIJ_OSColMat/ColorMatching: PickOne
*DefaultEPIJ_OSColMat: 1
*EPIJ_OSColMat 1/Vendor Color Matching: ""
*EPIJ_OSColMat 2/ColorSync Matching: ""
*CloseUI: *EPIJ_OSColMat
*OpenUI *EPIJ_HdofClSp/Use Generic RGB: PickOne
*DefaultEPIJ_HdofClSp: 1
*EPIJ_HdofClSp 0/Off: ""
*EPIJ_HdofClSp 1/On: ""
*CloseUI: *EPIJ_HdofClSp
*OpenUI *EPIJ_OSCMProf/CustomColorMatchingProfile: PickOne
*DefaultEPIJ_OSCMProf: 0
*EPIJ_OSCMProf 0/None: ""
*EPIJ_OSCMProf 1/sRGB: ""
*EPIJ_OSCMProf 2/AdobeRGB: ""
*CloseUI: *EPIJ_OSCMProf
*OpenUI *EPIJ_Bdls/Borderless: PickOne
*DefaultEPIJ_Bdls: 0
*EPIJ_Bdls 0/Off: ""
*EPIJ_Bdls 1/On: ""
*CloseUI: *EPIJ_Bdls
*OpenUI *MediaType/MediaType: PickOne
*DefaultMediaType: 0
*MediaType 0/Plain paper: ""
*MediaType 145/Photo Paper Glossy: ""
*MediaType 92/Epson Ultra Glossy: ""
*MediaType 13/Epson Premium Glossy: ""
*MediaType 12/Epson Matte: ""
*MediaType 26/Disc Label: ""
*CloseUI: *MediaType
*OpenUI *Resolution/Resolution: PickOne
*DefaultResolution: 360x360dpi
*Resolution 180x180dpi/180x180dpi: "<</HWResolution[180 180]>>setpagedevice"
*Resolution 360x360dpi/360x360dpi: "<</HWResolution[360 360]>>setpagedevice"
*Resolution 720x720dpi/720x720dpi: "<</HWResolution[720 720]>>setpagedevice"
*CloseUI: *Resolution
*OpenUI *EPIJ_Hori/Mirror Image: Boolean
*DefaultEPIJ_Hori: 0
*EPIJ_Hori 0/Off: ""
*EPIJ_Hori 1/On: ""
*CloseUI: *EPIJ_Hori
*fr.EPIJ_Hori 1/Miroir: ""
*CloseGroup: EPIJ
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_options_labels_and_sizes() {
        let ppd = parse(SAMPLE_EPSON);
        assert_eq!(ppd.nickname, "EPSON L8050 Series");
        let medi = ppd.option("EPIJ_Medi").unwrap();
        assert_eq!(medi.label, "Media Type");
        assert_eq!(medi.group, "Epson Settings");
        assert_eq!(medi.default, "0");
        assert_eq!(medi.choice("92").unwrap().label, "Epson Ultra Glossy");
        let hori = ppd.option("EPIJ_Hori").unwrap();
        assert_eq!(hori.choices.len(), 2, "localized lines are ignored");
        assert_eq!(ppd.option("PageSize").unwrap().choices.len(), 6, "multi-line value consumed");

        let kg = ppd.sizes.iter().find(|s| s.key == "EPKG").unwrap();
        assert!((kg.w_mm - 101.6).abs() < 0.1 && (kg.h_mm - 152.4).abs() < 0.1);
        assert!(!kg.is_borderless());
        assert!((kg.max_margin_mm() - 3.0).abs() < 0.05);
        assert!(ppd.sizes.iter().find(|s| s.key == "EPKG.NMgn").unwrap().is_borderless());
    }

    #[test]
    fn parses_presets_and_borderless_scale() {
        let ppd = parse(SAMPLE_EPSON);
        assert_eq!(ppd.presets.len(), 4, "localized preset lines are ignored");
        let glossy = ppd.presets.iter().find(|p| p["EPIJ_Medi"] == "92").unwrap();
        assert_eq!(glossy["EPIJ_Qual"], "306");
        assert_eq!(glossy["Resolution"], "720x720dpi");
        let scale = |key: &str| ppd.sizes.iter().find(|s| s.key == key).unwrap().borderless_scale;
        assert_eq!(scale("EPKG.NMgn"), 1.06);
        assert_eq!(scale("EPKG"), 1.0);
        assert_eq!(
            ppd.machine_data.as_deref(),
            Some("/Library/Printers/EPSON/InkjetPrinter2/Machine/EP22C0604W.data/Contents/Resources")
        );
    }

    #[test]
    fn hex_translations() {
        assert_eq!(translate("Papier gl<C3A9>"), "Papier glé");
    }

    #[test]
    fn lpoptions_fallback() {
        let ppd = parse_lpoptions("EPIJ_Qual/Print Quality: 301 302 *303 307\nPageSize/Media Size: Letter *A4\n");
        assert_eq!(ppd.option("EPIJ_Qual").unwrap().default, "303");
        assert_eq!(ppd.option("PageSize").unwrap().choices.len(), 2);
    }
}
