# NIPP – Nvertd Image Pre-Processing

A program for Windows and Mac for the work before Lightroom or Capture One: look through photos from a memory card, mark them, rename them, copy or move them, convert infrared and ultraviolet RAWs, and export to other formats.

Current version: **1.0.0 Beta 1**

## Disclaimer

- **This is a test version (beta).** Try it on copies of a few photos first, and keep a backup of your originals.
- **Cameras:** tested with the raw files (ARW) of the Sony A7R II and A7R VI. Other Sony Alpha cameras should work, but are untested. JPEG, TIFF, PNG, PSD and WebP open too.
- **Mac:** the Mac version is new and has had less testing. It has had automatic tests only, not yet with real memory cards or real raw photos.

## Installation

Download from [Releases](https://github.com/Nvertd/NIPP/releases), under Assets.

**Windows 10 or 11, 64-bit**

1. Download `NIPP-Windows.exe`.
2. Double-click it. Nothing needs to be installed.
3. If Windows warns about an unknown publisher, click "More info", then "Run anyway". The warning appears because the program is not signed.

**macOS 11 or newer, Apple silicon**

1. Download `NIPP-Mac.zip`.
2. Open it and drag NIPP into Applications.
3. The app is not signed, so macOS blocks it the first time: open System Settings, then Privacy & Security, and click "Open Anyway".

## What it does

- **Home** finds memory cards and drives, shows their photos on a timeline, and tells how many were copied and where to.
- **Photos** marks photos with keep, reject, stars, colors and keywords, groups bursts and exposure brackets, and filters them. Marks go into standard XMP: inside JPEGs, and into an `.xmp` file beside all other photos.
- **File Operations** renames, copies, moves and deletes. Copies can be read back and compared with the originals. Names and folders are built from tokens such as the date or the camera.
- **UV/IR Convert** develops RAW photos from infrared, ultraviolet and full-spectrum cameras, with white balance and swapped color channels, and shows before and after. The new files note what was done to them.
- **Export** writes TIFF, PSD, PNG, JPEG and WebP, with color space, size and sharpening to choose. It can also use the JPEG that the camera put in the RAW photo.

## What is new

1.0.0 Beta 1 is the first beta and the first version for Mac. Since Alpha 21.2 it also has:

- A token for the export format in file and folder names
- Colored After WB and After swap buttons
- A fuller export summary in UV/IR Convert, with the size and the photo data
- A tidier Export page, with some explanations shown on hover

## What comes next

- Opening and saving AVIF, HEIC and JPEG XL, and saving DNG
- Raw exports with colors closer to Sony's own JPEGs
- Finding focus stacks and panoramas

Plans can change.

## Build it yourself

With [Rust](https://rustup.rs) installed:

```
cargo build --release
```

Windows builds use the `x86_64-pc-windows-gnu` target. LibRaw and libwebp are included ready-made for 64-bit Windows (GNU) and Linux in `libraries/native`; `build.sh` there makes them again from their sources. On a Mac, `mac/build.sh` fetches those sources and makes the app.

## License

Copyright (C) 2026 Nvertd. NIPP is open source under the [GNU Affero General Public License 3.0](LICENSE): anyone may use, change and share it, as long as shared versions come with their source under the same license.

## Parts made by others

These keep their own licenses.

The font is Red Hat Display (SIL Open Font License, see `assets/RedHatDisplay-LICENSE.txt`). `libraries/regex-lite` is a copy of the regex-lite crate (MIT or Apache 2.0), and `libraries/jpeg-encoder` is a changed copy of the jpeg-encoder crate (licenses beside it). [LibRaw](https://www.libraw.org) opens the RAW photos and [libwebp](https://chromium.googlesource.com/webm/libwebp) opens and writes WebP; their licenses are in `libraries/native/licenses`.
