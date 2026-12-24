# Lustre

A native Apple Silicon replacement for **Epson Photo+** on macOS: borderless photo prints, multi-photo sheets and CD/DVD labels with curved text. Built for the **Epson L8050**, and it works with any Epson (or other) printer that's set up in macOS.

Written in Rust with Tauri. It compiles to `arm64` machine code, so it **runs without Rosetta**. It is a clean-room re-implementation of the features, not Epson code, and Lustre is not affiliated with Epson.

## What it does

| | |
|---|---|
| **Photo layouts** | Borderless, with border, 2 / 4 / 8 per sheet, index (20) |
| **Paper** | 4×6, 5×7, 3.5×5 (L), 16:9 wide, 8×10, A4, Letter, A5, A6; only sizes your printer supports are offered |
| **Per photo** | Copies, fill or whole photo, rotate, drag to reposition, scroll to zoom, brightness, contrast, saturation, black & white |
| **CD/DVD labels** | Outer and inner printable diameter (114–120 / 18–46 mm), background photo or colour, text along the top or bottom arc, or straight |
| **Printer** | Paper type, quality and every other driver setting, shown with Epson's own names |
| **Quality** | Renders at the resolution the driver's print mode works from (720 dpi for photo papers), converts iPhone Display P3 photos to sRGB, uses Epson's photo colour mode, opens HEIC |
| **Other** | Low-resolution warnings, "Save as PDF…", remembers your last session, light and dark mode |

## Build it on your Mac

Copy this folder to your Mac (skip `target/` if it exists), then in Terminal:

```bash
cd path/to/Lustre
bash build-mac.sh --install
```

The first run installs Apple's command-line tools, Rust and the Tauri bundler if they're missing, which takes a few minutes. Later builds take about a minute. When it finishes, the script prints the app's architecture (`arm64`) and opens **/Applications/Lustre.app**.

To build without installing, run `bash build-mac.sh`. The app is written to `target/aarch64-apple-darwin/release/bundle/macos/Lustre.app`.

## Set up the printer once

1. Install Epson's macOS driver for the L8050 from Epson's support site.
2. In **System Settings → Printers & Scanners**, add the printer and choose **"EPSON L8050 Series"** as the driver. Don't choose *AirPrint*: AirPrint can print photos, but it can't use the CD/DVD tray.

**The Epson driver must also be native.** Lustre itself never needs Rosetta, but the Epson driver runs inside the macOS print system. If Epson only ships it for Intel, printing will stop when Rosetta goes away, whatever app you use. `build-mac.sh` lists the architecture of every Epson driver program; each line should include `arm64`. To check by hand:

```bash
find /Library/Printers/EPSON -type f -perm +111 -exec lipo -archs {} \; 2>/dev/null | sort | uniq -c
```

If a driver program is `x86_64` only, delete the printer and add it again with **AirPrint**. Photo printing keeps working, without the CD/DVD tray.

## Using it

- **Add photos:** use ⌘O, drag them in from Finder, or drop a whole folder. To use pictures from the Photos app, export or drag them to a folder first.
- **Photos mode:** choose a layout and paper size, then click a photo to change its copies, crop or colour. Set copies to 0 to keep a photo in the library without printing it.
- **CD / DVD mode:** click a photo in the library to put it on the disc, then add text. The coloured ring is the printable area. Measure your discs; most are 116 / 43 mm.
- **Print** (⌘P) sends the job straight to the printer with the settings shown.
- **System Dialog…** (⇧⌘P) opens the standard macOS print panel with the Epson driver's own settings. Use it if a setting doesn't seem to take effect with **Print**.
- **All driver settings → Printer diagnostics…** shows what the driver reports. Copy it if something doesn't match your printer.

## How it works

```
 UI (HTML/CSS/JS in WKWebView)          edits a small JSON "document"
        │  Tauri IPC
        ▼
 core/ (Rust)
   render.rs  photo layouts + disc rendering ─┐  same code for preview (screen DPI)
   text.rs    curved text from system fonts   │  and print (360 or 720 dpi)
   imaging.rs decode, orient, P3→sRGB, resize ┘
   pdf.rs     page-exact PDF, sRGB tagged
   ppd.rs     reads the driver's PPD: Epson's numeric option codes → readable names
   cups.rs    maps paper/borderless/CD tray onto those options, runs `lp`
   epson.rs   resolution, quality and colour settings the Epson driver needs
        │
        ▼
 macOS print system (CUPS) → Epson driver → L8050
```

Epson's driver names everything with numbers (`EPIJ_PSrc=3` is "Borderless", `EPIJ_Medi=92` is a glossy paper). Lustre reads the printer's PPD file to translate those codes. It sets the structural options itself (page size, Page Setup, the CD/DVD tray and media), so they always match the layout. You choose paper type and quality.

### Why resolution matters so much

The Epson driver has a fixed set of print modes. Each is a paper type plus a quality, and works from one raster resolution. If a job doesn't fit a mode, the driver doesn't complain: it prints with a mode that does fit. On the L8050, "Ultra Glossy + High Quality" sent at the driver's default 360 dpi comes out as **plain paper, normal quality**, which ruins the photo.

| Quality | Papers | Resolution |
|---|---|---|
| Economy, Normal | plain, letterhead, envelopes | 360 dpi |
| Draft | Premium Glossy, Semigloss, Photo Paper Glossy | 360 dpi |
| Fine | plain, letterhead, envelopes | 720 dpi |
| Quality, High Quality | photo papers and discs | 720 dpi |

`epson.rs` takes the resolution from the driver's own presets and only allows qualities the driver has for that paper (read from its `ConvertTable.xml`). It also has macOS hand over Adobe RGB for photo papers and sRGB for plain paper, and tells the driver which one it got. Epson Photo+ sends the same settings.

## Project layout

```
core/      Rust engine: layout, rendering, PDF, PPD parsing, CUPS (no UI, testable anywhere)
app/       Tauri shell: commands for the UI, and the native print panel (src/macos.rs)
ui/        index.html, styles.css, app.js (no build step); dev-mock.js is browser-only
build-mac.sh
.github/workflows/build-macos.yml   optional CI build on GitHub's Apple Silicon runners
```

## Development

```bash
cargo test -p lustre-core                                       # runs on any OS
cargo run --release -p lustre-core --example render_demo -- out # sample pages as PNG + PDF
cargo tauri dev                                                 # run the app with live UI reload
```

To see what would be sent for a photo without printing it (writes `job.pdf` and `job.options`):

```bash
cargo run --release -p lustre-core --example dry_run -- out photo.jpg 4x6 borderless EPIJ_Medi=92 EPIJ_Qual=306
```

To work on the design without the app, open `ui/index.html?demo` in a browser. `dev-mock.js` stands in for the Rust side there. Useful URL options are `&mode=disc`, `&layout=index` and `&scroll`.

If you build through GitHub Actions instead of locally, macOS quarantines the downloaded, unsigned app. Clear the flag after copying it to Applications:

```bash
xattr -dr com.apple.quarantine /Applications/Lustre.app
```
