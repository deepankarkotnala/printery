# Lustre

A native Apple Silicon replacement for **Epson Photo+** on macOS: borderless photo prints, multi-photo sheets and CD/DVD labels with curved text. Built for the **Epson L8050**, and it works with any Epson (or other) printer that's set up in macOS.

Written in Rust with Tauri. It compiles to `arm64` machine code, so it **runs without Rosetta**. It is a clean-room re-implementation of the features, not Epson code, and Lustre is not affiliated with Epson.

## What it does

| | |
|---|---|
| **Photo layouts** | Borderless, with border, 2 / 4 / 8 per sheet, index (20) |
| **Free layout** | As many photos as you like at an exact size, place and angle, set in cm, inches or mm or by dragging |
| **Paper** | 4×6, 5×7, 3.5×5 (L), 16:9 wide, 8×10, A4, Letter, A5, A6, upright or landscape; only sizes your printer supports are offered |
| **Per photo** | Copies, fill or whole photo, rotate, drag to reposition, scroll to zoom, brightness, contrast, saturation, sharpness, black & white, sepia, blur, transparency |
| **CD/DVD labels** | Outer and inner printable diameter (114–120 / 18–46 mm), background photo or colour, text along the top or bottom arc, or straight |
| **Printer** | Paper type, quality and every other driver setting, shown with Epson's own names |
| **Quality** | Renders at the resolution the driver's print mode works from (720 dpi for photo papers), converts iPhone Display P3 photos to sRGB, uses Epson's photo colour mode, opens HEIC |
| **Other** | Undo and redo, low-resolution warnings, "Save as PDF…", remembers your last session, light and dark mode |

## Build it on your Mac

Copy this folder to your Mac (skip `target/` if it exists), then in Terminal:

```bash
cd path/to/Lustre
bash build-mac.sh --install
```

The first run installs Apple's command-line tools, Rust and the Tauri bundler if they're missing, which takes a while. Later builds take about five minutes. When it finishes, the script prints the app's architecture (`arm64`) and opens **/Applications/Lustre.app**.

To build without installing, run `bash build-mac.sh`. The app is written to `target/aarch64-apple-darwin/release/bundle/macos/Lustre.app`.

## Set up the printer once

1. Install Epson's macOS driver for the L8050 from Epson's support site.
2. In **System Settings → Printers & Scanners**, add the printer and choose **"EPSON L8050 Series"** as the driver. Don't choose *AirPrint*: AirPrint can print photos, but it can't use the CD/DVD tray.

### macOS 28 and later

Lustre is `arm64` only and relies on nothing but frameworks and command-line tools that come with macOS. Two things outside Lustre matter as well:

- **Rosetta goes away in macOS 28**, except for some old games. The Epson driver runs inside the macOS print system, so it has to be native too. The L8050 driver is: in December 2026, all 136 of its programs and libraries included `arm64`. `build-mac.sh` lists them after each build, or check by hand:

  ```bash
  find /Library/Printers/EPSON -type f -perm +111 -exec lipo -archs {} \; 2>/dev/null | sort | uniq -c
  ```

- **Classic printer drivers are on their way out.** Apple's documentation says CUPS drivers "will no longer be supported in a future feature release", without saying which. If a macOS update breaks the Epson driver, delete the printer and add it again with **AirPrint**. Lustre then uses the paper types and qualities AirPrint offers. You lose the CD/DVD tray and Epson's own photo colour mode.

macOS 28 isn't out yet, so none of this could be tried on it. The AirPrint route was tested on macOS 27 with Apple's own converter and an imitation printer.

## Using it

- **Add photos:** use ⌘O, drag them in from Finder, or drop a whole folder. To use pictures from the Photos app, export or drag them to a folder first.
- **Photos mode:** choose a layout and paper size, then click a photo to change its copies, crop or colour. Set copies to 0 to keep a photo in the library without printing it.
- **Free layout:** drag photos to move them, their corners to resize and the round handle to turn. For exact numbers, use **Size & position** on the right. Without **Keep proportions**, width and height are independent and the photo is cropped to fit.
  - Edges snap to the margins, the page's centre and other photos. Hold ⌘ to prevent that.
  - Hold ⌥ and drag to move a photo inside its frame; ⌥ and scroll zooms it.
  - Arrow keys move by 1 mm, with ⇧ by 10 mm. Delete takes a print off the sheet.
  - **Tidy up** puts all prints side by side at the size they have.
  - If a print reaches past the dashed line, the whole job prints borderless.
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
   layout.rs  where each print goes, in mm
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

### How sizes stay exact

Pages with margins are printed 1:1. Borderless pages aren't: so that ink reaches past the paper's edge, the driver enlarges them by 3 to 7 %, depending on the paper, and prints them 0.6 to 0.8 mm low. In the free layout Lustre cancels both by drawing the page onto a slightly larger one (`borderless_mount` in `epson.rs`). Measured in the data the driver sends to the printer, prints are within 0.1 mm of the size asked. Their position on the paper also depends on how straight it feeds.

The driver has no borderless A5 or A6. Asked for one, it silently lowers the quality, so Lustre keeps a white border there and says so.

With AirPrint, the printer itself decides how much it enlarges borderless pages. Keep prints inside the dashed line if their size has to be exact.

## Project layout

```
core/      Rust engine: layout, rendering, PDF, PPD parsing, CUPS (no UI, testable anywhere)
app/       Tauri shell: commands for the UI, and the native print panel (src/macos.rs)
ui/        index.html, styles.css, app.js, free.js (the free layout); no build step. dev-mock.js is browser-only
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
cargo run --release -p lustre-core --example dry_run -- out photo.jpg a4 free:20,30,100,150 EPIJ_Medi=92   # x, y, width, height in mm
```

To work on the design without the app, open `ui/index.html?demo` in a browser. `dev-mock.js` stands in for the Rust side there. Useful URL options are `&mode=disc`, `&layout=free`, `&layout=index` and `&scroll`.

If you build through GitHub Actions instead of locally, macOS quarantines the downloaded, unsigned app. Clear the flag after copying it to Applications:

```bash
xattr -dr com.apple.quarantine /Applications/Lustre.app
```
