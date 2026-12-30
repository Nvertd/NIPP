//! Reads what the camera saved about a photo: from Sony ARW files and from
//! JPEGs. Only the parts NIPP shows, filters by or groups with.
//!
//! Tag numbers and Sony's simple byte cipher are those documented by ExifTool.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::files::Form;
use crate::opened;
use crate::xmp::Made;

/// How much of the start of a file is read at once. In ARW files this covers
/// all camera data and the very small picture, so one short read is enough.
const HEAD: usize = 64 * 1024;
/// The same for JPEGs with a lot in front of the picture.
const LONG_HEAD: usize = 1024 * 1024;

/// How the camera was set to shoot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Drive {
    #[default]
    Unknown,
    Single,
    Continuous,
    Bracket,
    Other,
}

impl Drive {
    pub fn name(self) -> &'static str {
        match self {
            Drive::Unknown => "Not recorded",
            Drive::Single => "Single",
            Drive::Continuous => "Continuous",
            Drive::Bracket => "Exposure bracketing",
            Drive::Other => "Other bracketing",
        }
    }
}

/// A JPEG inside the photo's file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Embedded {
    pub offset: u64,
    pub len: u64,
    /// Width as stored; 0 when the file doesn't say.
    pub width: u32,
}

/// Where the sensor data of an ARW file is, and what is needed to show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    pub compression: u16,
    pub bits: u16,
    pub width: u32,
    pub height: u32,
    pub offset: u64,
    pub len: u64,
    /// Left, top, width and height of the photo within the sensor data.
    pub crop: [u32; 4],
    pub black: u16,
    pub white: u16,
    /// Red, green, green, blue.
    pub balance: [u16; 4],
    /// Points of the curve that compressed files use.
    pub curve: [u16; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub make: String,
    pub model: String,
    pub firmware: String,
    pub serial: String,
    pub lens: String,
    /// Seconds since 1970 on the camera's clock.
    pub time: Option<i64>,
    pub millis: Option<u32>,
    pub exposure: Option<f64>,
    pub aperture: Option<f64>,
    pub iso: Option<u32>,
    pub focal: Option<f64>,
    pub compensation: Option<f64>,
    pub program: Option<u16>,
    pub metering: Option<u16>,
    pub flash: Option<u16>,
    pub white_balance: Option<u16>,
    pub color_space: Option<u16>,
    pub author: String,
    pub copyright: String,
    /// From the marks other programs saved, not from the camera.
    pub title: String,
    /// Latitude and longitude in degrees, positive to the north and east.
    pub place: Option<(f64, f64)>,
    /// Meters above the sea.
    pub altitude: Option<f64>,
    /// EXIF orientation, 1 to 8.
    pub orientation: u16,
    /// Size of the upright photo.
    pub width: u32,
    pub height: u32,
    pub drive: Drive,
    /// Number of the shot within one press of the shutter, from 1.
    pub sequence: Option<u32>,
    /// All shots the camera has taken. Only for cameras where it is known to be right.
    pub shutter_count: Option<u32>,
    /// Smallest first.
    pub embedded: Vec<Embedded>,
    pub sensor: Option<Sensor>,
    /// Bits for each color, if the photo is a finished picture.
    pub bits: Option<u16>,
    /// What NIPP did to make this file.
    pub made: Option<Made>,
    /// The XMP packet in the file.
    pub xmp: Option<Vec<u8>>,
}

impl Meta {
    /// Time with fractions of a second, if there is one.
    pub fn precise_time(&self) -> Option<f64> {
        Some(self.time? as f64 + self.millis.unwrap_or(0) as f64 / 1000.0)
    }

    pub fn is_vertical(&self) -> bool {
        self.height > self.width
    }

    /// The smallest embedded picture at least `width` wide, else the largest.
    pub fn picture_for(&self, width: u32) -> Option<Embedded> {
        self.embedded.iter().find(|e| e.width >= width).or(self.embedded.last()).copied()
    }

    /// The camera's own JPEG, if it is large enough for a new file with this
    /// long edge.
    pub fn picture_of(&self, edge: u32) -> Option<Embedded> {
        self.largest_picture().filter(|e| edge > 0 && e.width >= edge)
    }

    pub fn largest_picture(&self) -> Option<Embedded> {
        self.embedded.last().copied()
    }
}

/// A file of which the start is kept in memory.
pub struct Source {
    file: File,
    form: Option<Form>,
    head: Vec<u8>,
    pub len: u64,
}

impl Source {
    pub fn open(path: &Path) -> io::Result<Source> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = Vec::with_capacity(HEAD.min(len as usize));
        (&mut file).take(HEAD as u64).read_to_end(&mut head)?;
        Ok(Source { file, form: Form::of(path), head, len })
    }

    /// Keeps more of the start of the file, up to `LONG_HEAD`.
    fn lengthen(&mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(self.head.len() as u64))?;
        (&mut self.file).take((LONG_HEAD - self.head.len()) as u64).read_to_end(&mut self.head)?;
        Ok(())
    }

    pub fn read(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let end = offset.checked_add(len as u64).filter(|end| *end <= self.len);
        let Some(end) = end else {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file is shorter than it says"));
        };
        if end <= self.head.len() as u64 {
            return Ok(self.head[offset as usize..end as usize].to_vec());
        }
        let mut out = vec![0; len];
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(&mut out)?;
        Ok(out)
    }
}

struct Tiff<'a> {
    source: &'a mut Source,
    base: u64,
    big: bool,
}

struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    value: [u8; 4],
}

impl Tiff<'_> {
    fn u16(&self, b: &[u8]) -> u16 {
        let b = [b[0], b[1]];
        if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) }
    }

    fn u32(&self, b: &[u8]) -> u32 {
        let b = [b[0], b[1], b[2], b[3]];
        if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }
    }

    /// The entries of a directory, and where the next one is.
    fn directory(&mut self, offset: u32) -> Option<(Vec<Entry>, u32)> {
        let at = self.base + offset as u64;
        let count = self.source.read(at, 2).ok()?;
        let count = self.u16(&count) as usize;
        if count == 0 || count > 1000 {
            return None;
        }
        let bytes = self.source.read(at + 2, count * 12).ok()?;
        let entries = bytes
            .chunks_exact(12)
            .map(|e| Entry {
                tag: self.u16(e),
                kind: self.u16(&e[2..]),
                count: self.u32(&e[4..]),
                value: [e[8], e[9], e[10], e[11]],
            })
            .collect();
        let next = self.source.read(at + 2 + count as u64 * 12, 4).map(|b| self.u32(&b)).unwrap_or(0);
        Some((entries, next))
    }

    fn bytes(&mut self, e: &Entry) -> Option<Vec<u8>> {
        let size = match e.kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        } * e.count as usize;
        if size <= 4 {
            return Some(e.value[..size].to_vec());
        }
        if size > 4 << 20 {
            return None;
        }
        let offset = self.u32(&e.value);
        self.source.read(self.base + offset as u64, size).ok()
    }

    fn numbers(&mut self, e: &Entry) -> Vec<f64> {
        let Some(b) = self.bytes(e) else { return Vec::new() };
        let ratio = |a: f64, b: f64| if b == 0.0 { f64::NAN } else { a / b };
        match e.kind {
            1 | 7 => b.iter().map(|v| *v as f64).collect(),
            3 => b.chunks_exact(2).map(|v| self.u16(v) as f64).collect(),
            8 => b.chunks_exact(2).map(|v| self.u16(v) as i16 as f64).collect(),
            4 | 13 => b.chunks_exact(4).map(|v| self.u32(v) as f64).collect(),
            9 => b.chunks_exact(4).map(|v| self.u32(v) as i32 as f64).collect(),
            5 => b.chunks_exact(8).map(|v| ratio(self.u32(v) as f64, self.u32(&v[4..]) as f64)).collect(),
            10 => {
                b.chunks_exact(8).map(|v| ratio(self.u32(v) as i32 as f64, self.u32(&v[4..]) as i32 as f64)).collect()
            }
            _ => Vec::new(),
        }
    }

    fn number(&mut self, e: &Entry) -> Option<f64> {
        self.numbers(e).first().copied().filter(|v| v.is_finite())
    }

    fn text(&mut self, e: &Entry) -> String {
        let bytes = self.bytes(e).unwrap_or_default();
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
    }
}

/// Reads a photo's data. A file of another kind is an error; data
/// that is missing or damaged is just left out.
pub fn read(source: &mut Source) -> Result<Meta, String> {
    let mut meta = Meta { orientation: 1, ..Meta::default() };
    let start = source.read(0, 4).map_err(|e| e.to_string())?;
    if let Some(form) = source.form.filter(|f| f.is_finished()) {
        read_finished(source, form, &mut meta)?;
    } else if start.starts_with(&[0xff, 0xd8]) {
        read_jpeg(source, &mut meta);
    } else if start == *b"II*\0" || start == *b"MM\0*" {
        read_tiff(source, 0, true, &mut meta);
    } else {
        return Err("not a Sony RAW or JPEG file".into());
    }
    if matches!(meta.orientation, 5..=8) {
        (meta.width, meta.height) = (meta.height, meta.width);
    }
    meta.embedded.retain(|e| e.len > 0);
    meta.embedded.sort_by_key(|e| (e.width, e.len));
    meta.lens = meta.lens.trim_matches('-').trim().to_owned();
    Ok(meta)
}

/// A TIFF, PNG, PSD or WebP file.
fn read_finished(source: &mut Source, form: Form, meta: &mut Meta) -> Result<(), String> {
    let head = opened::head(&mut std::io::BufReader::new(&source.file), form)?;
    if let Some(at) = head.exif {
        read_tiff(source, at, false, meta);
    }
    if form == Form::Psd {
        meta.orientation = 1; // the picture in it is upright, whatever the rest says
    }
    // small pictures in it can be older than the picture itself
    meta.embedded.clear();
    (meta.width, meta.height, meta.bits) = (head.width, head.height, Some(head.bits));
    meta.xmp = head.xmp.or(meta.xmp.take());
    Ok(())
}

/// One part of a JPEG before the picture itself.
pub struct Segment {
    pub marker: u8,
    /// Where the marker starts, and where the next segment starts.
    pub start: usize,
    pub end: usize,
}

impl Segment {
    pub fn body<'a>(&self, jpeg: &'a [u8]) -> &'a [u8] {
        &jpeg[self.start + 4..self.end]
    }
}

pub const XMP_NAME: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXIF_NAME: &[u8] = b"Exif\0\0";

/// The segments at the start of a JPEG, up to the picture data. `jpeg` can be
/// just the first part of the file; a segment that is cut off is left out.
pub fn segments(jpeg: &[u8]) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut at = 2;
    while at + 4 <= jpeg.len() && jpeg[at] == 0xff {
        let marker = jpeg[at + 1];
        if marker == 0xff {
            at += 1; // padding
            continue;
        }
        if marker == 0xda {
            break;
        }
        let end = at + 2 + u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
        if end > jpeg.len() || end < at + 4 {
            break;
        }
        out.push(Segment { marker, start: at, end });
        at = end;
    }
    out
}

/// Whether the start of a JPEG holds everything before the picture itself.
fn reaches_picture(head: &[u8]) -> bool {
    let end = segments(head).last().map_or(2, |s| s.end);
    head.get(end..end + 2).is_some_and(|marker| marker == [0xff, 0xda])
}

fn read_jpeg(source: &mut Source, meta: &mut Meta) {
    if !reaches_picture(&source.head) {
        let _ = source.lengthen(); // else what is there has to do
    }
    let head = source.head.clone();
    for part in segments(&head) {
        let body = part.body(&head);
        let at = (part.start + 4) as u64;
        match part.marker {
            0xe1 if body.starts_with(EXIF_NAME) => {
                let (w, h) = (meta.width, meta.height);
                read_tiff(source, at + 6, false, meta);
                (meta.width, meta.height) = (w, h);
            }
            0xe1 if body.starts_with(XMP_NAME) => meta.xmp = Some(body[XMP_NAME.len()..].to_vec()),
            0xe2 if body.starts_with(b"MPF\0") => read_previews(source, at + 4, meta),
            0xc0..=0xcf if !matches!(part.marker, 0xc4 | 0xc8 | 0xcc) && body.len() >= 5 => {
                meta.height = u16::from_be_bytes([body[1], body[2]]) as u32;
                meta.width = u16::from_be_bytes([body[3], body[4]]) as u32;
            }
            _ => {}
        }
    }
    meta.embedded.push(Embedded { offset: 0, len: source.len, width: meta.width.max(meta.height) });
}

/// Cameras store a preview after the main picture (the MPF standard).
fn read_previews(source: &mut Source, base: u64, meta: &mut Meta) {
    let Ok(start) = source.read(base, 8) else { return };
    let mut tiff = Tiff { source, base, big: start.starts_with(b"MM") };
    let first = tiff.u32(&start[4..]);
    let Some((entries, _)) = tiff.directory(first) else { return };
    let Some(list) = entries.iter().find(|e| e.tag == 0xb002).and_then(|e| tiff.bytes(e)) else { return };
    for item in list.chunks_exact(16).skip(1) {
        let (kind, len, offset) = (tiff.u32(item), tiff.u32(&item[4..]), tiff.u32(&item[8..]));
        // 0x010001 and 0x010002 are previews, VGA and Full HD class
        let width = match kind & 0xff_ffff {
            0x01_0001 => 640,
            0x01_0002 => 1616,
            _ => continue,
        };
        if offset > 0 && base + offset as u64 + len as u64 <= tiff.source.len {
            meta.embedded.push(Embedded { offset: base + offset as u64, len: len as u64, width });
        }
    }
}

fn read_tiff(source: &mut Source, base: u64, is_raw: bool, meta: &mut Meta) {
    let Ok(start) = source.read(base, 8) else { return };
    let mut tiff = Tiff { source, base, big: start.starts_with(b"MM") };
    let mut next = tiff.u32(&start[4..]);
    for index in 0..8 {
        if next == 0 {
            break;
        }
        let Some((entries, following)) = tiff.directory(next) else { break };
        next = following;
        read_main(&mut tiff, &entries, index, is_raw, meta);
    }
}

fn read_main(tiff: &mut Tiff, entries: &[Entry], index: usize, is_raw: bool, meta: &mut Meta) {
    let (mut jpeg_at, mut jpeg_len, mut width) = (0, 0, 0);
    for e in entries {
        match e.tag {
            0x0100 => width = tiff.number(e).unwrap_or(0.0) as u32,
            0x0201 => jpeg_at = tiff.number(e).unwrap_or(0.0) as u64,
            0x0202 => jpeg_len = tiff.number(e).unwrap_or(0.0) as u64,
            _ if index > 0 => {}
            0x010f => meta.make = tiff.text(e),
            0x0110 => meta.model = tiff.text(e),
            0x0112 => meta.orientation = tiff.number(e).filter(|v| (1.0..=8.0).contains(v)).unwrap_or(1.0) as u16,
            0x0131 => meta.firmware = tiff.text(e),
            0x013b => meta.author = tiff.text(e),
            0x8298 => meta.copyright = tiff.text(e),
            0x02bc => meta.xmp = tiff.bytes(e),
            0x014a if is_raw => {
                for sub in tiff.numbers(e) {
                    if let Some((sub, _)) = tiff.directory(sub as u32) {
                        read_sensor(tiff, &sub, meta);
                    }
                }
            }
            0x8769 => {
                let at = tiff.number(e).unwrap_or(0.0) as u32;
                if let Some((sub, _)) = tiff.directory(at) {
                    read_exposure(tiff, &sub, meta);
                }
            }
            0x8825 => {
                let at = tiff.number(e).unwrap_or(0.0) as u32;
                if let Some((sub, _)) = tiff.directory(at) {
                    read_place(tiff, &sub, meta);
                }
            }
            _ => {}
        }
    }
    if jpeg_at > 0 && jpeg_len > 0 && tiff.base + jpeg_at + jpeg_len <= tiff.source.len {
        // the first directory holds the preview, the second a tiny picture
        let width = match (width, index) {
            (0, 0) => 1616,
            (0, 1) => 160,
            (w, _) => w,
        };
        meta.embedded.push(Embedded { offset: tiff.base + jpeg_at, len: jpeg_len, width });
    }
}

fn read_place(tiff: &mut Tiff, entries: &[Entry], meta: &mut Meta) {
    let mut degrees = |value: u16, side: u16, other_side: &str| {
        let find = |tag| entries.iter().find(|e| e.tag == tag);
        let parts = tiff.numbers(find(value)?);
        let sum: f64 = parts.iter().zip([1.0, 60.0, 3600.0]).map(|(part, by)| part / by).sum();
        let is_other = find(side).is_some_and(|e| tiff.text(e).eq_ignore_ascii_case(other_side));
        (!parts.is_empty() && sum.is_finite()).then_some(if is_other { -sum } else { sum })
    };
    let (latitude, longitude) = (degrees(2, 1, "S"), degrees(4, 3, "W"));
    meta.place = latitude.zip(longitude);
    if let Some(e) = entries.iter().find(|e| e.tag == 6) {
        let is_below = entries.iter().any(|e| e.tag == 5 && e.value[0] == 1);
        meta.altitude = tiff.number(e).filter(|v| v.is_finite()).map(|v| if is_below { -v } else { v });
    }
}

fn read_exposure(tiff: &mut Tiff, entries: &[Entry], meta: &mut Meta) {
    for e in entries {
        let number = |tiff: &mut Tiff| tiff.number(e);
        let code = |tiff: &mut Tiff| tiff.number(e).map(|v| v as u16);
        match e.tag {
            0x829a => meta.exposure = number(tiff).filter(|v| *v > 0.0),
            0x829d => meta.aperture = number(tiff).filter(|v| *v > 0.0),
            0x8822 => meta.program = code(tiff),
            0x8827 => meta.iso = meta.iso.or(number(tiff).map(|v| v as u32).filter(|v| *v > 0 && *v != 65535)),
            // the full number when it doesn't fit the older tag
            0x8832 => meta.iso = number(tiff).map(|v| v as u32).filter(|v| *v > 0).or(meta.iso),
            0x9003 => meta.time = parse_time(&tiff.text(e)),
            0x9204 => meta.compensation = number(tiff),
            0x9207 => meta.metering = code(tiff),
            0x9209 => meta.flash = code(tiff),
            0x920a => meta.focal = number(tiff).filter(|v| *v > 0.0),
            0x9291 => meta.millis = parse_fraction(&tiff.text(e)),
            0xa001 => meta.color_space = code(tiff),
            0xa403 => meta.white_balance = code(tiff),
            0xa431 => meta.serial = tiff.text(e),
            0xa434 => meta.lens = tiff.text(e),
            0x927c if meta.make.eq_ignore_ascii_case("sony") => read_sony(tiff, e, meta),
            _ => {}
        }
    }
}

/// Sony's own data, of which NIPP needs how the shots of a burst are counted.
fn read_sony(tiff: &mut Tiff, e: &Entry, meta: &mut Meta) {
    let mut at = tiff.u32(&e.value);
    if tiff.source.read(tiff.base + at as u64, 12).is_ok_and(|b| b.starts_with(b"SONY")) {
        at += 12;
    }
    let Some((entries, _)) = tiff.directory(at) else { return };
    for e in &entries {
        match e.tag {
            0xb049 => {
                meta.drive = match tiff.number(e).map(|v| v as u32) {
                    Some(0) => Drive::Single,
                    Some(2) => Drive::Continuous,
                    Some(5) => Drive::Bracket,
                    Some(6 | 8) => Drive::Other,
                    _ => Drive::Unknown,
                }
            }
            0xb04a => meta.sequence = tiff.number(e).map(|v| v as u32).filter(|v| *v > 0 && *v != 65535),
            // Its place differs between cameras. A camera is only listed once
            // it was checked, as a wrong count would tear bursts apart.
            0x9050 if meta.model == "ILCE-7RM2" => {
                if let Some(b) = tiff.bytes(e).filter(|b| b.len() >= 0x3e) {
                    let b: Vec<u8> = b[0x3a..0x3e].iter().map(|b| decipher(*b)).collect();
                    meta.shutter_count = Some(u32::from_le_bytes([b[0], b[1], b[2], 0])).filter(|v| *v > 0);
                }
            }
            _ => {}
        }
    }
}

/// Undoes Sony's cipher, in which a byte b below 249 becomes b³ mod 249.
fn decipher(byte: u8) -> u8 {
    (2..=247u8).find(|b| (*b as u32).pow(3) % 249 == byte as u32).unwrap_or(byte)
}

fn read_sensor(tiff: &mut Tiff, entries: &[Entry], meta: &mut Meta) {
    let mut s = Sensor {
        compression: 0,
        bits: 14,
        width: 0,
        height: 0,
        offset: 0,
        len: 0,
        crop: [0; 4],
        black: 512,
        white: 16383,
        balance: [1024; 4],
        curve: [8000, 10400, 12900, 14100],
    };
    let mut corner = [0; 2];
    let mut size = [0; 2];
    for e in entries {
        let n = |tiff: &mut Tiff| -> Vec<u32> { tiff.numbers(e).into_iter().map(|v| v.max(0.0) as u32).collect() };
        match e.tag {
            0x0100 => s.width = n(tiff).first().copied().unwrap_or(0),
            0x0101 => s.height = n(tiff).first().copied().unwrap_or(0),
            0x0102 => s.bits = n(tiff).first().copied().unwrap_or(14) as u16,
            0x0103 => s.compression = n(tiff).first().copied().unwrap_or(0) as u16,
            0x0111 => s.offset = n(tiff).first().copied().unwrap_or(0) as u64,
            0x0117 => s.len = n(tiff).first().copied().unwrap_or(0) as u64,
            0x7010 => {
                if let [a, b, c, d] = n(tiff)[..] {
                    s.curve = [a, b, c, d].map(|v| v as u16);
                }
            }
            0x7310 => s.black = n(tiff).first().copied().unwrap_or(512) as u16,
            0x7313 => {
                if let [a, b, c, d] = n(tiff)[..] {
                    s.balance = [a, b, c, d].map(|v| v.clamp(1, 65535) as u16);
                }
            }
            0x787f => s.white = n(tiff).first().copied().unwrap_or(16383) as u16,
            // Sony's crop, else the usual one
            0x74c7 | 0xc61f if corner == [0; 2] => {
                if let [x, y] = n(tiff)[..] {
                    corner = [x, y];
                }
            }
            0x74c8 | 0xc620 if size == [0; 2] => {
                if let [w, h] = n(tiff)[..] {
                    size = [w, h];
                }
            }
            _ => {}
        }
    }
    if s.width == 0 || s.height == 0 {
        return;
    }
    if size == [0; 2] && (s.width, s.height) == (8000, 5320) {
        // the A7R II doesn't say; measured against its previews
        (corner, size) = ([8, 8], [7952, 5304]);
    }
    let fits = |at: u32, size: u32, all: u32| size > 0 && at.checked_add(size).is_some_and(|end| end <= all);
    if !fits(corner[0], size[0], s.width) || !fits(corner[1], size[1], s.height) {
        (corner, size) = ([0; 2], [s.width, s.height]);
    }
    s.crop = [corner[0], corner[1], size[0], size[1]];
    (meta.width, meta.height) = (size[0], size[1]);
    meta.sensor = Some(s);
}

/// "2026:12:27 16:24:25" as seconds since 1970, without any time zone.
fn parse_time(text: &str) -> Option<i64> {
    let mut parts = text.split([':', ' ', '-', 'T']).map(|p| p.parse::<i64>().ok());
    let mut next = || parts.next().flatten();
    let (y, m, d) = (next()?, next()?, next()?);
    let (h, min, s) = (next()?, next()?, next()?);
    let valid = y > 0 && (1..=12).contains(&m) && (1..=31).contains(&d);
    valid.then(|| days_from_date(y, m, d) * 86400 + h * 3600 + min * 60 + s)
}

fn parse_fraction(text: &str) -> Option<u32> {
    let digits: String = text.trim().chars().take_while(char::is_ascii_digit).collect();
    let value: f64 = format!("0.{digits}").parse().ok()?;
    (!digits.is_empty()).then_some((value * 1000.0).round() as u32)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn days_from_date(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year = y - era * 400;
    let day = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + year * 365 + year / 4 - year / 100 + day - 719468
}

/// Year, month and day of a day since 1970-01-01.
pub fn date_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(days_from_date(1970, 1, 1), 0);
        assert_eq!(days_from_date(2026, 12, 27), 20814);
        for days in (-800..40000).step_by(13) {
            let (y, m, d) = date_from_days(days);
            assert_eq!(days_from_date(y, m, d), days);
        }
    }

    #[test]
    fn camera_times() {
        assert_eq!(parse_time("2026:12:27 16:24:25"), Some(20814 * 86400 + 16 * 3600 + 24 * 60 + 25));
        assert_eq!(parse_time("    :  :     :  :  "), None);
        assert_eq!(parse_time("0000:00:00 00:00:00"), None);
        assert_eq!(parse_fraction("314"), Some(314));
        assert_eq!(parse_fraction("05"), Some(50));
        assert_eq!(parse_fraction(""), None);
    }

    #[test]
    fn the_cipher_is_undone() {
        // 0 to 1 and a few others share a value, so only the usual ones
        for b in (2..=81u8).chain(85..=164).chain(168..=247) {
            assert_eq!(decipher(((b as u32).pow(3) % 249) as u8), b);
        }
    }
}
