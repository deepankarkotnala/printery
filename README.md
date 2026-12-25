<p align="center"><img src="ui/icon.png" width="112" alt="Printery app icon"></p>

<h1 align="center">Printery</h1>

<p align="center"><b>A free, open-source alternative to Epson Photo+ for Mac. Prints that look like your screen, any layout, CD/DVD labels, and a real photo editor.</b></p>

<p align="center">
  <a href="https://github.com/deepankarkotnala/printery/releases/latest"><b>⬇ Download for Mac (.dmg)</b></a> ·
  <a href="docs/GUIDE.md">Guide</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

<p align="center">
  <img alt="macOS 12 or later" src="https://img.shields.io/badge/macOS-12%2B-black">
  <img alt="Apple Silicon" src="https://img.shields.io/badge/Apple%20Silicon-native-black">
  <img alt="Rust and Tauri" src="https://img.shields.io/badge/Rust%20%2B%20Tauri-fast-orange">
  <a href="LICENSE"><img alt="GPL v3" src="https://img.shields.io/badge/license-GPLv3-blue"></a>
</p>

![Printery with six photos on an A4 sheet](docs/images/free-layout.jpg)

> Printery was started by **[Deepankar Kotnala](https://github.com/deepankarkotnala)** as a contribution to the photographers' community.

## Why Printery?

I print my photos on an Epson L8050. Epson Photo+, the app meant for it, gave me neither the features nor the stability I needed, so I built the app I wanted and made it free for everyone.

- **Exact layouts.** Any number of photos on a sheet, at the size, place and angle you choose, in cm, inches or mm.
- **Colours that match the screen.** Printery converts with Epson's own measured profile for your paper, and previews what the ink can show.
- **An editor worth using.** Curves, colour mixer, colour grading, clarity, dehaze, spot removal and one-click looks. Your files are never changed.
- **No wasted paper.** Before anything prints, you see the paper, the settings and the number of sheets, with warnings about blurred photos.
- **Native on Apple Silicon.** No Rosetta, no account, no upload.

## What it does

| | |
|---|---|
| **Layouts** | Borderless, with border, 2 / 4 / 8 per sheet, index (20), and the free layout |
| **Paper** | 4×6, 5×7, 3.5×5, 16:9 wide, 8×10, A4, Letter, A5, A6: whatever your printer supports |
| **CD/DVD labels** | Photo or colour background, text along the top or bottom arc, adjustable printable ring |
| **Printer** | Every driver setting under its readable name; shows whether the printer is on, follows each print, can cancel it |
| **Quality** | 720 dpi for photo papers, wide-gamut colour kept from iPhone and Adobe RGB photos, no lossy compression |
| **Files** | JPEG, PNG, HEIC, TIFF, WebP, BMP, GIF, and RAW from the cameras macOS knows |
| **Other** | Undo and redo, "Save as PDF…", remembers your last session, light and dark mode |

| Photo editor | CD/DVD labels |
|---|---|
| ![The photo editor](docs/images/editor.jpg) | ![A disc label with curved text](docs/images/disc.jpg) |

## Which printers work?

Printery is built for and tested with the **Epson L8050**. It uses the macOS print system, so other Epson photo printers, and other brands set up in macOS, should work too, but they haven't been tested. Tried one? [Tell us how it went](https://github.com/deepankarkotnala/printery/issues/new?template=printer_report.yml), good or bad: that is the most useful contribution there is.

Install the maker's driver first. [Setting up the printer](docs/GUIDE.md#set-up-the-printer-once) takes two steps.

## Install

1. [Download the latest `.dmg`](https://github.com/deepankarkotnala/printery/releases/latest) and drag **Printery** into **Applications**.
2. Open it once. macOS says it can't check the app, because Printery isn't notarised by Apple yet (that needs a paid developer account).
3. Go to **System Settings → Privacy & Security**, scroll down to **Security**, and click **Open Anyway**. You only do this once.

Only do this for apps you trust. All of Printery's code is here to read, each release lists the SHA-256 checksum of its download, and you can [build it yourself](docs/DEVELOPING.md#build-it-on-your-mac) instead.

**Needs** a Mac with an M-series chip (M1 or later). It is built for macOS 12 or later and tested on macOS 27.

## Roadmap

- [x] Mac app for Apple Silicon
- [ ] Notarised download that opens without extra steps
- [ ] More tested printers
- [ ] **Windows version.** Planned, not started. Layout, colour and editing are plain Rust; printing, HEIC and RAW go through macOS and need a Windows counterpart. Help is very welcome

## Under the hood

A Rust engine with a small [Tauri](https://tauri.app) shell and a plain JavaScript interface. How the colours stay exact, why the resolution matters and how it is tested without wasting paper: [docs/DEVELOPING.md](docs/DEVELOPING.md).

## See also

**[Gulal](https://github.com/deepankarkotnala/gulal)**, the sister project: a free, open-source alternative to Lightroom for Mac, for the heavier photo editing.

## Licence

© 2026 Deepankar Kotnala and contributors. Free software under the [GNU GPL v3](LICENSE) or later.

Printery is an independent project. It contains no Epson code and isn't affiliated with or endorsed by Epson. Epson and Epson Photo+ are names of Seiko Epson Corporation, used here only to describe compatibility.
