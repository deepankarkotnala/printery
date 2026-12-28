# How Printery works

For developers, and for anyone curious why the prints come out right.

## Build it on your Mac

In Terminal:

```bash
git clone https://github.com/deepankarkotnala/printery.git
cd printery
bash build-mac.sh --install
```

The first run installs Apple's command-line tools, Rust and the Tauri bundler if they're missing, which takes a while. Later builds take about five minutes. When it finishes, the script prints the app's architecture (`arm64`) and opens **/Applications/Printery.app**.

To build without installing, run `bash build-mac.sh`. The app is written to `target/aarch64-apple-darwin/release/bundle/macos/Printery.app`.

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

On a Mac without an L8050, `tests/ui/run.py` uses a simulated printer. Run
`tests/ui/run.py --simulate` to use it even with a printer installed. You can still
filter scenarios, for example `tests/ui/run.py --simulate printing`. The rig uses
a sample PPD and an in-memory colour profile. The interface, previews and PDF jobs
still run through the app's code. Pictures and logs go to `target/ui-tests/`.

The separate `epson_driver` tests still need the L8050 to be set up with Epson's
driver, but not switched on.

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
