# NIPP – Nvertd Image Pre-Processing

A Windows program for the work before Lightroom or Capture One: look through photos from a memory card, mark them, rename them, and copy or move them.

**This is an early test version (alpha).** Features still change. Please try it on copies of a few photos first.

## Download

Get the `.exe` from [Releases](https://github.com/Nvertd/NIPP/releases). It needs no installation. Windows may warn about an unknown publisher because the program is not signed: click "More info", then "Run anyway".

## What it does

- **Home** finds memory cards and drives, shows their photos on a timeline, and tells how many were copied and where to.
- **Photos** marks photos with keep, reject, stars, colors and keywords, groups bursts and exposure brackets, and filters them. Marks go into standard XMP: into an `.xmp` file beside RAW photos, and inside JPEGs.
- **File Operations** renames, copies, moves and deletes. Copies can be read back and compared with the originals. Names and folders are built from tokens such as the date or the camera.

UV/IR conversion and export come in a later version.

It was made for the raw files (ARW) of the Sony A7R II and A7R VI, and for JPEGs. Other cameras are untested.

## Build it yourself

With [Rust](https://rustup.rs) installed:

```
cargo build --release
```

Windows builds use the `x86_64-pc-windows-gnu` target.

## Parts made by others

The font is Red Hat Display (SIL Open Font License, see `assets/RedHatDisplay-LICENSE.txt`). `libraries/regex-lite` is a copy of the regex-lite crate (MIT or Apache 2.0).
