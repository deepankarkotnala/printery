# Printery: the guide

How to set up the printer, print, and match the colours. Download and overview: [README](../README.md).

## Set up the printer once

1. Install Epson's macOS driver for the L8050 from Epson's support site.
2. In **System Settings → Printers & Scanners**, add the printer and choose **"EPSON L8050 Series"** as the driver. The L8050 has no AirPrint, so this driver is the only way to print on it. With printers that do have AirPrint, prefer the maker's driver too: AirPrint can't use a CD/DVD tray.

### macOS 28 and later

Printery is `arm64` only and relies on nothing but frameworks and command-line tools that come with macOS. Two things outside Printery matter as well:

- **Rosetta goes away in macOS 28**, except for some old games. The Epson driver runs inside the macOS print system, so it has to be native too. The L8050 driver is: in December 2026, all 136 of its programs and libraries included `arm64`. To check yours:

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
