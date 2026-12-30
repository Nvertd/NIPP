# NIPP – Nvertd Image Pre-Processing

A program for Windows and Mac for the work before Lightroom or Capture One: look through photos from a memory card, mark them, rename them, copy or move them, convert infrared and ultraviolet RAWs, and export to other formats.

**This is a test version (beta).** Please try it on copies of a few photos first.

## Download

From [Releases](https://github.com/Nvertd/NIPP/releases):

- **Windows 10 or 11, 64-bit:** `NIPP-Windows.exe`. It needs no installation. Windows may warn about an unknown publisher because the program is not signed: click "More info", then "Run anyway".
- **macOS 11 or newer, Apple silicon:** `NIPP-Mac.zip`. Open it and drag NIPP into Applications. The app is not signed, so macOS blocks it the first time: open System Settings, then Privacy & Security, and click "Open Anyway". The Mac version is new and has had less testing.

## What it does

- **Home** finds memory cards and drives, shows their photos on a timeline, and tells how many were copied and where to.
- **Photos** marks photos with keep, reject, stars, colors and keywords, groups bursts and exposure brackets, and filters them. Marks go into standard XMP: inside JPEGs, and into an `.xmp` file beside all other photos.
- **File Operations** renames, copies, moves and deletes. Copies can be read back and compared with the originals. Names and folders are built from tokens such as the date or the camera.
- **UV/IR Convert** develops RAW photos from infrared, ultraviolet and full-spectrum cameras, with white balance and swapped color channels, and shows before and after. The new files note what was done to them.
- **Export** writes TIFF, PSD, PNG, JPEG and WebP, with color space, size and sharpening to choose. It can also use the JPEG that the camera put in the RAW photo.

It was made for the raw files (ARW) of the Sony A7R II and A7R VI, and opens JPEG, TIFF, PNG, PSD and WebP too. Other cameras are untested.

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
