# Printery

*Called Lustre until December 2026, as this folder still is.*

A native Apple Silicon replacement for **Epson Photo+** on macOS: borderless photo prints, multi-photo sheets, CD/DVD labels with curved text, and a photo editor. Built for the **Epson L8050**, and it works with any Epson (or other) printer that's set up in macOS.

Written in Rust with Tauri. It compiles to `arm64` machine code, so it **runs without Rosetta**. It is a clean-room re-implementation of the features, not Epson code, and Printery is not affiliated with Epson.

## What it does

| | |
|---|---|
| **Photo layouts** | Borderless, with border, 2 / 4 / 8 per sheet, index (20) |
| **Free layout** | As many photos as you like at an exact size, place and angle, set in cm, inches or mm or by dragging |
| **Paper** | 4×6, 5×7, 3.5×5 (L), 16:9 wide, 8×10, A4, Letter, A5, A6, upright or landscape; only sizes your printer supports are offered |
| **Per photo** | Copies, fill or whole photo, rotate, drag to reposition, scroll to zoom, transparency |
| **Photo editor** | Exposure, contrast, highlights, shadows, whites, blacks, white balance with a dropper, vibrance, saturation, tone curves, colour mixer, colour grading, fade, clarity, texture, dehaze, vignette, grain, blur, sharpness, spot removal, one-click looks. The photo files never change |
| **Matching colours** | Prints with the maker's measured profile for the paper, and shows on screen how the print will look |
| **CD/DVD labels** | Outer and inner printable diameter (114–120 / 18–46 mm), background photo or colour, text along the top or bottom arc, or straight |
| **Printer** | Paper type, quality and every other driver setting, shown with Epson's own names. Shows whether the printer is on, follows each print and can cancel it |
| **Quality** | Renders at the resolution the driver's print mode works from (720 dpi for photo papers), keeps every colour of iPhone and Adobe RGB photos, sends pages without lossy compression |
| **Files** | JPEG, PNG, HEIC, TIFF, WebP, BMP, GIF, and RAW from the cameras macOS knows (Sony ARW, Nikon NEF, Canon CR2 and CR3, DNG and others) |
| **Other** | Undo and redo, warnings before printing, "Save as PDF…", remembers your last session, light and dark mode |

## Build it on your Mac

Copy this folder to your Mac (skip `target/` if it exists), then in Terminal:

```bash
cd path/to/Printery
bash build-mac.sh --install
```

The first run installs Apple's command-line tools, Rust and the Tauri bundler if they're missing, which takes a while. Later builds take about five minutes. When it finishes, the script prints the app's architecture (`arm64`) and opens **/Applications/Printery.app**.

To build without installing, run `bash build-mac.sh`. The app is written to `target/aarch64-apple-darwin/release/bundle/macos/Printery.app`.

## Set up the printer once

1. Install Epson's macOS driver for the L8050 from Epson's support site.
2. In **System Settings → Printers & Scanners**, add the printer and choose **"EPSON L8050 Series"** as the driver. The L8050 has no AirPrint, so this driver is the only way to print on it. With printers that do have AirPrint, prefer the maker's driver too: AirPrint can't use a CD/DVD tray.

### macOS 28 and later

Printery is `arm64` only and relies on nothing but frameworks and command-line tools that come with macOS. Two things outside Printery matter as well:

- **Rosetta goes away in macOS 28**, except for some old games. The Epson driver runs inside the macOS print system, so it has to be native too. The L8050 driver is: in December 2026, all 136 of its programs and libraries included `arm64`. `build-mac.sh` lists them after each build, or check by hand:

  ```bash
  find /Library/Printers/EPSON -type f -perm +111 -exec lipo -archs {} \; 2>/dev/null | sort | uniq -c
  ```

- **Classic printer drivers are on their way out.** Apple's documentation says CUPS drivers "will no longer be supported in a future feature release", without saying which. The L8050 depends on its driver, because [Epson lists AirPrint as not supported](https://www.epson.co.kr/L8050) for it. So before you install a new version of macOS, check that Epson's driver works with it. Printers that do have AirPrint can be added again that way: Printery then uses the paper types and qualities AirPrint offers, without the CD/DVD tray and the maker's colours.

macOS 28 isn't out yet, so none of this could be tried on it. The AirPrint route was tested on macOS 27 with Apple's own converter and an imitation printer.

## Using it

- **Add photos:** use ⌘O, drag them in from Finder, or drop a whole folder. To use pictures from the Photos app, export or drag them to a folder first. macOS develops RAW files with its standard settings; if a folder has a photo both as RAW and as JPEG, only the JPEG is added.
- **Missing photos:** if a photo was moved or renamed, or its disk isn't connected, it keeps its place and its edits and is marked **Missing**. It comes back by itself when the disk does. Otherwise select it and click **Find photo…**; others from the same folder are found along with it.
- **Photos mode:** choose a layout and paper size, then click a photo to change its copies, crop or colour. Set copies to 0 to keep a photo in the library without printing it.
- **Free layout:** drag photos to move them, their corners to resize and the round handle to turn. For exact numbers, use **Size & position** on the right. Without **Keep proportions**, width and height are independent and the photo is cropped to fit.
  - Edges snap to the margins, the page's centre and other photos. Hold ⌘ to prevent that.
  - Hold ⌥ and drag to move a photo inside its frame; ⌥ and scroll zooms it.
  - Arrow keys move by 1 mm, with ⇧ by 10 mm. Delete takes a print off the sheet.
  - **Tidy up** puts all prints side by side at the size they have.
  - If a print reaches past the dashed line, the whole job prints borderless.
- **Editing:** double-click a photo, or select it and click **Edit**. Every slider has a number you can type, and a double-click resets it. **Before**, or holding \\, shows the photo without edits. **Copy to all photos** copies everything except spots.
  - Zoom with a pinch, ⌘ and scroll, or a double-click; Z switches between the whole photo and 100%.
  - **Remove spots:** click a spot or paint over a scratch. If the cover doesn't fit, drag its dashed outline somewhere else. [ and ] change the brush size.
  - The squares in the corners of the histogram mark areas without any detail: blue for solid black, red for bare white.
- **Colours that match the screen:** see below.
- **CD / DVD mode:** click a photo in the library to put it on the disc, then add text. The coloured ring is the printable area. Measure your discs; most are 116 / 43 mm.
- **Paper type** is remembered for each paper size. A size you haven't used yet takes over the type you're using.
- **Print** (⌘P) first shows the paper, the settings and the number of sheets, and warns about blurred or missing photos and a printer that's off. Nothing is sent until you confirm.
- The dot at the top is green while the printer answers. During a print it says what it's waiting for, and **Cancel print** stops it.
- **System Dialog…** (⇧⌘P) opens the standard macOS print panel with the Epson driver's own settings. Use it if a setting doesn't seem to take effect with **Print**.
- **All driver settings → Printer diagnostics…** shows what the driver reports. Copy it if something doesn't match your printer.

## Making prints look like the screen

1. Under **Printer**, keep **Colours** on **Match screen**. Printery then converts the colours with Epson's profile for the paper type and turns the driver's own colour adjustment off. **Epson look** leaves the colours to the printer instead, as Epson Photo+ does.
2. Click **Match screen to paper…** and follow the steps once. Screen brightness never changes the print, only how it compares: next to a screen that is brighter than paper, every print looks dark.
3. Turn on **Print preview** to see what ink on that paper can show. Very vivid colours get calmer.

If you'd rather keep a bright screen, raise **Print brightness**. It lightens the print only.

Epson supplies one measured profile for all its glossy papers and one for matte ones. Other makers' papers come close but not exact; the paper type closest to yours is the best choice. Plain paper has no profile, so the printer always converts its colours itself. The system print dialog does that too.

## How it works

```
 UI (HTML/CSS/JS in WKWebView)          edits a small JSON "document"
        │  Tauri IPC
        ▼
 core/ (Rust)
   imaging.rs decode, orient, resize
   color.rs   colour profiles in, ProPhoto RGB inside, screen or printer colours out
   develop.rs the photo editor's engine; heal.rs removes spots; editor.rs shows the photo
   layout.rs  where each print goes, in mm
   render.rs  photo layouts + disc rendering ─┐  same code for preview (screen DPI)
   text.rs    curved text from system fonts   ┘  and print (360 or 720 dpi)
   session.rs what the UI can ask for; the app and the UI tests both use it
   job.rs     turns the sheets into a print job
   paper_profile.rs  Epson's measured colours for a paper
   pdf.rs     page-exact PDF without lossy compression
   ppd.rs     reads the driver's PPD: Epson's numeric option codes → readable names
   cups.rs    maps paper/borderless/CD tray onto those options, runs `lp`, follows the job
   epson.rs   resolution, quality and colour settings the Epson driver needs
        │
        ▼
 macOS print system (CUPS) → Epson driver → L8050
```

Epson's driver names everything with numbers (`EPIJ_PSrc=3` is "Borderless", `EPIJ_Medi=92` is a glossy paper). Printery reads the printer's PPD file to translate those codes. It sets the structural options itself (page size, Page Setup, the CD/DVD tray and media), so they always match the layout. You choose paper type and quality.

### Why resolution matters so much

The Epson driver has a fixed set of print modes. Each is a paper type plus a quality, and works from one raster resolution. If a job doesn't fit a mode, the driver doesn't complain: it prints with a mode that does fit. On the L8050, "Ultra Glossy + High Quality" sent at the driver's default 360 dpi comes out as **plain paper, normal quality**, which ruins the photo.

| Quality | Papers | Resolution |
|---|---|---|
| Economy, Normal | plain, letterhead, envelopes | 360 dpi |
| Draft | Premium Glossy, Semigloss, Photo Paper Glossy | 360 dpi |
| Fine | plain, letterhead, envelopes | 720 dpi |
| Quality, High Quality | photo papers and discs | 720 dpi |

`epson.rs` takes the resolution from the driver's own presets and only allows qualities the driver has for that paper (read from its `ConvertTable.xml`). It also has macOS hand over Adobe RGB for photo papers and sRGB for plain paper, and tells the driver which one it got. With **Epson look**, these are the settings Epson Photo+ sends.

### How colours stay exact

Photos are kept in ProPhoto RGB with 16 bits per channel, the space Lightroom works in, and edited in 32-bit floating point in a single step. Only the finished page is converted: to Display P3 for the screen, to Adobe RGB for Epson's driver, or to ink values with the paper's profile. Colours the target can't show get less vivid but keep their hue and lightness.

Checked against Apple's ColorSync with 20,000 colours per combination of spaces: typically 0.01 ΔE 2000 apart, 0.3 at worst (differences below 1 can't be seen). From photo file to the data for Epson's driver, colours within Adobe RGB are typically off by 0.02, and 0.06 at worst.

For **Match screen** the page carries ink values that are labelled Adobe RGB, so macOS passes them on untouched, and the driver's colour setting is "Off (No Color Adjustment)". White is always bare paper, and shadows are compressed to the darkest black the ink can do instead of being cut off.

### How sizes stay exact

Pages with margins are printed 1:1. Borderless pages aren't: so that ink reaches past the paper's edge, the driver enlarges them by 3 to 7 %, depending on the paper, and prints them 0.6 to 0.8 mm low. A photo would lose 3 mm at the sides and up to 5 mm at the bottom that way. Printery cancels both by drawing the page onto a slightly larger one (`borderless_mount` in `epson.rs`), so what the preview shows is what lands on the paper. Measured in the data the driver sends to the printer, prints are within 0.1 mm of the size asked. Their position on the paper also depends on how straight it feeds.

The driver's page for discs is as large as A4, with the disc's centre 74.9 mm from the left and 67.5 mm from the top. The driver lets no ink through anywhere else, and Epson Photo+ uses the same place.

The driver has no borderless A5 or A6. Asked for one, it silently lowers the quality, so Printery keeps a white border there and says so.

With AirPrint, the printer itself decides how much it enlarges borderless pages. Keep prints inside the dashed line if their size has to be exact.

## Project layout

```
core/      Rust engine: colour, editing, layout, rendering, PDF, PPD parsing, CUPS (no UI, testable anywhere)
app/       Tauri shell: commands for the UI, and the native print panel (src/macos.rs)
ui/        index.html, styles.css, app.js, free.js (the free layout), edit.js (the photo editor); no build step. dev-mock.js is browser-only
tests/     drives the interface, compares it with the app's commands, starts the built app
build-mac.sh
.github/workflows/build-macos.yml   optional CI build on GitHub's Apple Silicon runners
```

## Tests

`bash tests/run.sh` runs everything in about two minutes. None of it prints: jobs go through macOS's and Epson's own print filters into files.

| | |
|---|---|
| `cargo test -p printery-core --lib` | The engine by itself. Runs on any OS |
| `cargo test --release -p printery-core --test epson_driver` | What Epson's driver tells the printer: paper, quality and colours of every print mode, exact sizes and places, borderless edges, disc labels |
| `cargo test --release -p printery-core --test airprint` | Printing without Epson's driver, through macOS's AirPrint converter |
| `cargo test --release -p printery-core --test colorsync` | Colours against Apple's ColorSync |
| `tests/ui/run.py` | The interface with the app's real code, in a WebKit window off the screen. Add a word to run only some: `tests/ui/run.py printing` |
| `tests/commands.py` | That the interface and the app agree on their commands |
| `bash tests/app.sh` | Starts the built app with settings of its own |

The driver and interface tests need the L8050 to be set up with Epson's driver, but not switched on. Pictures and logs go to `target/ui-tests/`.

## Development

```bash
cargo run --release -p printery-core --example render_demo -- out # sample pages as PNG + PDF
cargo tauri dev                                                 # run the app with live UI reload
```

To see what would be sent for a photo without printing it (writes `job.pdf` and `job.options`):

```bash
cargo run --release -p printery-core --example dry_run -- out photo.jpg 4x6 borderless EPIJ_Medi=92 EPIJ_Qual=306
cargo run --release -p printery-core --example dry_run -- out photo.jpg a4 free:20,30,100,150 EPIJ_Medi=92   # x, y, width, height in mm
cargo run --release -p printery-core --example dry_run -- out photo.jpg 4x6 screen EPIJ_Medi=92                  # colours that match the screen
```

To work on the design without the app, open `ui/index.html?demo` in a browser. `dev-mock.js` stands in for the Rust side there. Useful URL options are `&mode=disc`, `&layout=free`, `&layout=index` and `&scroll`.

If you build through GitHub Actions instead of locally, macOS quarantines the downloaded, unsigned app. Clear the flag after copying it to Applications:

```bash
xattr -dr com.apple.quarantine /Applications/Printery.app
```
