//! Turns a finished picture into the bytes of a TIFF, PSD, PNG, JPEG or WebP
//! file, with its color profile and photo data.

use std::io::Write;
use std::sync::Mutex;

use flate2::Compression;
use flate2::{Compress, FlushCompress, Status};

use crate::color::Space;
use crate::formats::{Detail, Format, LOSSLESS, Look, Speed, WEBP_EDGE};
use crate::metadata::{Data, Field};
use crate::raw::{Picture16, share};

/// The rows that are compressed as one piece.
const ROWS: usize = 64;

pub fn encode(picture: &Picture16, look: &Look, data: Option<&Data>, threads: usize) -> Result<Vec<u8>, String> {
    let t = &look.tuning;
    let space = look.used_space();
    match look.format {
        Format::Tiff => tiff(picture, t.tiff_deep, t.tiff_zip, space, data, threads),
        Format::Psd => psd(picture, t.psd_deep, space, data),
        Format::Png => Ok(png(picture, t.png_deep, t.png_level, space, data, threads)),
        Format::Jpeg => jpeg(picture, look, space, data),
        Format::WebP => webp(picture, look, space, data),
    }
}

fn size(picture: &Picture16) -> (u32, u32) {
    (picture.width as u32, picture.height as u32)
}

#[inline]
fn eight(v: u16) -> u8 {
    ((v as u32 + 128) / 257) as u8
}

fn eight_bits(picture: &Picture16) -> Vec<u8> {
    picture.data.iter().map(|v| eight(*v)).collect()
}

/// Does each piece on some thread and returns them in order.
fn pieces<T: Send>(count: usize, threads: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let done: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
    share(count, threads, |i| {
        let piece = work(i);
        *done[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(piece);
    });
    done.into_iter().filter_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
}

// ---- TIFF

fn tiff(
    picture: &Picture16,
    deep: bool,
    zip: bool,
    space: Space,
    data: Option<&Data>,
    threads: usize,
) -> Result<Vec<u8>, String> {
    let (w, h) = (picture.width, picture.height);
    let row = w * 3;
    let strips = pieces(h.div_ceil(ROWS), threads, |i| {
        let part = &picture.data[i * ROWS * row..((i + 1) * ROWS * row).min(picture.data.len())];
        let mut bytes = Vec::with_capacity(part.len() * if deep { 2 } else { 1 });
        for line in part.chunks_exact(row) {
            // with ZIP, each value is stored as the difference to the one on its left
            let before = |c: usize| if zip && c >= 3 { line[c - 3] } else { 0 };
            if deep {
                bytes.extend((0..row).flat_map(|c| line[c].wrapping_sub(before(c)).to_le_bytes()));
            } else {
                bytes.extend((0..row).map(|c| eight(line[c]).wrapping_sub(eight(before(c)))));
            }
        }
        if !zip {
            return bytes;
        }
        let mut out = flate2::write::ZlibEncoder::new(Vec::with_capacity(bytes.len() / 2), Compression::new(6));
        // writing to memory doesn't fail
        let _ = out.write_all(&bytes);
        out.finish().unwrap_or_default()
    });

    let total: usize = strips.iter().map(|s| s.len().next_multiple_of(2)).sum();
    if total > 4_200_000_000 {
        return Err("the TIFF would be larger than 4 GB".into());
    }
    let mut out = Vec::with_capacity(total + 100_000);
    out.extend(b"II*\0\0\0\0\0");
    let (mut offsets, mut lengths) = (Vec::new(), Vec::new());
    for strip in strips {
        offsets.push(out.len() as u32);
        lengths.push(strip.len() as u32);
        out.extend(strip);
        out.resize(out.len().next_multiple_of(2), 0);
    }
    let bits = if deep { 16 } else { 8 };
    let mut fields = vec![
        Field::long(0x100, &[w as u32]),
        Field::long(0x101, &[h as u32]),
        Field::short(0x102, &[bits; 3]),
        Field::short(0x103, &[if zip { 8 } else { 1 }]),
        Field::short(0x106, &[2]),
        Field::long(0x111, &offsets),
        Field::short(0x115, &[3]),
        Field::long(0x116, &[ROWS as u32]),
        Field::long(0x117, &lengths),
        Field::ratio(0x11a, (300, 1)),
        Field::ratio(0x11b, (300, 1)),
        Field::short(0x11c, &[1]),
        Field::short(0x128, &[2]),
        Field::short(0x13d, &[if zip { 2 } else { 1 }]),
        Field::bytes(0x8773, 7, space.profile().to_vec()),
    ];
    let start = out.len() as u32;
    out[4..8].copy_from_slice(&start.to_le_bytes());
    match data {
        Some(data) => {
            if let Some(xmp) = &data.xmp {
                fields.push(Field::bytes(0x2bc, 1, xmp.clone()));
            }
            out.extend(data.directories(size(picture), space, fields, start));
        }
        None => out.extend(crate::metadata::directory(fields, start)),
    }
    Ok(out)
}

// ---- PSD

/// Repeats become short, as PSD files want it.
fn pack(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let same = row[i..].iter().take(128).take_while(|b| **b == row[i]).count();
        if same >= 3 {
            out.extend([(257 - same) as u8, row[i]]);
            i += same;
            continue;
        }
        let start = i;
        while i < row.len() && i - start < 128 && !(i + 2 < row.len() && row[i] == row[i + 1] && row[i] == row[i + 2]) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend(&row[start..i]);
    }
}

fn psd(picture: &Picture16, deep: bool, space: Space, data: Option<&Data>) -> Result<Vec<u8>, String> {
    let (w, h) = (picture.width, picture.height);
    if w.max(h) > 30000 {
        return Err("a PSD can have at most 30,000 pixels a side".into());
    }
    let mut out = b"8BPS\0\x01\0\0\0\0\0\0\0\x03".to_vec();
    out.extend((h as u32).to_be_bytes());
    out.extend((w as u32).to_be_bytes());
    out.extend(if deep { [0, 16] } else { [0, 8] });
    out.extend([0, 3]); // RGB
    out.extend([0; 4]);

    let mut extras: Vec<u8> = Vec::new();
    let mut add = |id: u16, bytes: &[u8]| {
        extras.extend(b"8BIM");
        extras.extend(id.to_be_bytes());
        extras.extend([0, 0]);
        extras.extend((bytes.len() as u32).to_be_bytes());
        extras.extend(bytes);
        extras.resize(extras.len().next_multiple_of(2), 0);
    };
    add(1005, &[1, 44, 0, 0, 0, 1, 0, 1, 1, 44, 0, 0, 0, 1, 0, 1]); // 300 dots an inch
    add(1039, space.profile());
    if let Some(data) = data {
        add(1058, &data.block(size(picture), space));
        if let Some(xmp) = &data.xmp {
            add(1060, xmp);
        }
    }
    out.extend((extras.len() as u32).to_be_bytes());
    out.extend(extras);
    out.extend([0; 4]); // no layers

    if deep {
        out.extend([0, 0]);
        out.reserve(w * h * 6);
        for c in 0..3 {
            out.extend(picture.data[c..].iter().step_by(3).flat_map(|v| v.to_be_bytes()));
        }
        return Ok(out);
    }
    out.extend([0, 1]);
    let (mut lengths, mut packed) = (Vec::with_capacity(h * 6), Vec::with_capacity(w * h * 3));
    let mut line = Vec::with_capacity(w);
    for c in 0..3 {
        for y in 0..h {
            line.clear();
            line.extend(picture.data[y * w * 3..(y + 1) * w * 3][c..].iter().step_by(3).map(|v| eight(*v)));
            let before = packed.len();
            pack(&line, &mut packed);
            lengths.extend(((packed.len() - before) as u16).to_be_bytes());
        }
    }
    out.extend(lengths);
    out.extend(packed);
    Ok(out)
}

// ---- PNG

fn png(picture: &Picture16, deep: bool, level: u8, space: Space, data: Option<&Data>, threads: usize) -> Vec<u8> {
    let (w, h) = (picture.width, picture.height);
    let bytes_per_pixel = if deep { 6 } else { 3 };
    let line = |y: usize| -> Vec<u8> {
        let row = &picture.data[y * w * 3..(y + 1) * w * 3];
        if deep { row.iter().flat_map(|v| v.to_be_bytes()).collect() } else { row.iter().map(|v| eight(*v)).collect() }
    };
    let count = h.div_ceil(ROWS);
    // each piece is compressed on its own and ends on a whole byte, so they
    // can simply follow each other
    let parts = pieces(count, threads, |i| {
        let rows = i * ROWS..((i + 1) * ROWS).min(h);
        let mut above = if i == 0 { vec![0; w * bytes_per_pixel] } else { line(rows.start - 1) };
        let mut plain = Vec::with_capacity(rows.len() * (w * bytes_per_pixel + 1));
        for y in rows {
            let here = line(y);
            filter(&here, &above, bytes_per_pixel, &mut plain);
            above = here;
        }
        (squeeze(&plain, level, i + 1 == count), checksum(&plain), plain.len())
    });

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [(w as u32).to_be_bytes(), (h as u32).to_be_bytes()].concat();
    header.extend([if deep { 16 } else { 8 }, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    let mut profile = space.name().as_bytes().to_vec();
    profile.extend([0, 0, 0x78, 0xda]);
    profile.extend(squeeze(space.profile(), 9, true));
    profile.extend(checksum(space.profile()).to_be_bytes());
    chunk(&mut out, b"iCCP", &profile);
    chunk(&mut out, b"pHYs", &[0, 0, 0x2e, 0x23, 0, 0, 0x2e, 0x23, 1]);
    if let Some(data) = data {
        chunk(&mut out, b"eXIf", &data.block(size(picture), space));
        if let Some(xmp) = &data.xmp {
            chunk(&mut out, b"iTXt", &[b"XML:com.adobe.xmp\0\0\0\0\0", &xmp[..]].concat());
        }
    }
    let mut sum = 1u32;
    for (i, (part, check, length)) in parts.into_iter().enumerate() {
        sum = joined(sum, check, length);
        let mut body = if i == 0 { vec![0x78, 0xda] } else { Vec::new() };
        body.extend(part);
        if i + 1 == count {
            body.extend(sum.to_be_bytes());
        }
        chunk(&mut out, b"IDAT", &body);
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(name);
    out.extend(body);
    let mut crc = flate2::Crc::new();
    crc.update(&out[start..]);
    out.extend(crc.sum().to_be_bytes());
}

/// Raw deflate. Pieces that aren't the last end so that another can follow.
fn squeeze(plain: &[u8], level: u8, is_last: bool) -> Vec<u8> {
    let mut zip = Compress::new(Compression::new(level.clamp(1, 9) as u32), false);
    let mut out = Vec::with_capacity(plain.len() / 2 + 1000);
    let flush = if is_last { FlushCompress::Finish } else { FlushCompress::Full };
    loop {
        let read = zip.total_in() as usize;
        let status = zip.compress_vec(&plain[read..], &mut out, flush);
        let all_read = zip.total_in() as usize == plain.len();
        match status {
            Ok(Status::StreamEnd) => return out,
            Ok(_) if !is_last && all_read && out.len() < out.capacity() => return out,
            _ => out.reserve(out.capacity().max(4096)),
        }
    }
}

const BASE: u32 = 65521;

/// Adler-32.
fn checksum(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for part in bytes.chunks(5552) {
        for v in part {
            a += *v as u32;
            b += a;
        }
        a %= BASE;
        b %= BASE;
    }
    b << 16 | a
}

/// The checksum of two pieces that follow each other, the second `length` long.
fn joined(first: u32, second: u32, length: usize) -> u32 {
    let base = BASE as u64;
    let rest = length as u64 % base;
    let (a1, b1) = ((first & 0xffff) as u64, (first >> 16) as u64);
    let (a2, b2) = ((second & 0xffff) as u64, (second >> 16) as u64);
    let a = (a1 + a2 + base - 1) % base;
    let b = (rest * a1 + b1 + b2 + base - rest) % base;
    (b << 16 | a) as u32
}

/// Stores a row as differences to its neighbors, in the way that gives the
/// smallest numbers.
fn filter(here: &[u8], above: &[u8], step: usize, out: &mut Vec<u8>) {
    let paeth = |a: u8, b: u8, c: u8| {
        let (ia, ib, ic) = (a as i32, b as i32, c as i32);
        let p = ia + ib - ic;
        let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
        if pa <= pb && pa <= pc {
            a
        } else if pb <= pc {
            b
        } else {
            c
        }
    };
    let n = here.len();
    let try_ = |kind: u8| -> Vec<u8> {
        let mut row = Vec::with_capacity(n);
        for i in 0..step.min(n) {
            let guess = if kind == 1 { 0 } else { above[i] };
            row.push(here[i].wrapping_sub(guess));
        }
        let (left, corner) = (&here[..n.saturating_sub(step)], &above[..n.saturating_sub(step)]);
        let rest = here[step.min(n)..].iter().zip(&above[step.min(n)..]).zip(left.iter().zip(corner));
        match kind {
            1 => row.extend(rest.map(|((v, _), (a, _))| v.wrapping_sub(*a))),
            2 => row.extend(rest.map(|((v, b), _)| v.wrapping_sub(*b))),
            _ => row.extend(rest.map(|((v, b), (a, c))| v.wrapping_sub(paeth(*a, *b, *c)))),
        }
        row
    };
    let weigh = |row: &Vec<u8>| row.iter().map(|v| (*v as i8).unsigned_abs() as u64).sum::<u64>();
    let best = [1u8, 2, 4].map(|k| (k, try_(k))).into_iter().min_by_key(|(_, row)| weigh(row));
    if let Some((kind, row)) = best {
        out.push(kind);
        out.extend(row);
    }
}

// ---- JPEG

/// A camera's JPEG with its picture untouched. Only the photo data is new.
/// `space` is for one without a color profile.
pub fn jpeg_as_it_is(jpeg: &[u8], orientation: u16, space: Option<Space>, data: Option<&Data>) -> Result<Vec<u8>, String> {
    let segments = crate::exif::segments(jpeg);
    let frame = segments.iter().find(|s| matches!(s.marker, 0xc0..=0xc2)).map(|s| s.body(jpeg));
    let Some(&[_, h1, h0, w1, w0, ..]) = frame else {
        return Err("the camera's embedded JPEG can't be read".into());
    };
    let size = (u16::from_be_bytes([w1, w0]) as u32, u16::from_be_bytes([h1, h0]) as u32);
    let mut out = vec![0xff, 0xd8];
    let mut add = |marker: u8, parts: &[&[u8]]| {
        let length = 2 + parts.iter().map(|p| p.len()).sum::<usize>();
        // a segment holds at most 64 KB
        if let Ok(length) = u16::try_from(length) {
            out.extend([0xff, marker]);
            out.extend(length.to_be_bytes());
            parts.iter().for_each(|p| out.extend(*p));
        }
    };
    // which way is up has to be said even without the other photo data
    let nothing = Data::default();
    let known = space.unwrap_or(Space::Srgb);
    let exif = data.unwrap_or(&nothing).turned_block(size, known, orientation.clamp(1, 8));
    add(0xe1, &[b"Exif\0\0", &exif]);
    if let Some(xmp) = data.and_then(|d| d.xmp.as_ref()) {
        add(0xe1, &[crate::exif::XMP_NAME, xmp]);
    }
    if let Some(space) = space {
        add(0xe2, &[b"ICC_PROFILE\0\x01\x01", space.profile()]);
    }
    // the camera's own data and its list of previews are only true in the raw
    for s in &segments {
        let body = s.body(jpeg);
        if s.marker != 0xe1 && !(s.marker == 0xe2 && body.starts_with(b"MPF\0")) {
            add(s.marker, &[body]);
        }
    }
    let picture = segments.last().map_or(2, |s| s.end);
    out.extend(&jpeg[picture..]);
    Ok(out)
}

fn jpeg(picture: &Picture16, look: &Look, space: Space, data: Option<&Data>) -> Result<Vec<u8>, String> {
    if picture.width.max(picture.height) > 65535 {
        return Err("a JPEG can have at most 65,535 pixels a side".into());
    }
    let pixels = eight_bits(picture);
    let t = &look.tuning;
    let at = |quality: u8| -> Result<Vec<u8>, String> {
        let problem = |e: jpeg_encoder::EncodingError| format!("the JPEG couldn't be made ({e})");
        let mut out = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
        encoder.set_sampling_factor(match t.jpeg_detail {
            Detail::Full => jpeg_encoder::SamplingFactor::R_4_4_4,
            Detail::Half => jpeg_encoder::SamplingFactor::R_4_2_2,
            Detail::Quarter => jpeg_encoder::SamplingFactor::R_4_2_0,
        });
        encoder.set_optimized_huffman_tables(true);
        encoder.set_density(jpeg_encoder::PixelDensity { density: (300, 300), unit: jpeg_encoder::PixelDensityUnit::Inches });
        if let Some(data) = data {
            let exif = data.block(size(picture), space);
            // a segment holds at most 64 KB
            if exif.len() < 65000 {
                encoder.add_app_segment(1, [b"Exif\0\0", &exif[..]].concat()).map_err(problem)?;
            }
            if let Some(xmp) = data.xmp.as_ref().filter(|x| x.len() < 65000) {
                encoder.add_app_segment(1, [crate::exif::XMP_NAME, &xmp[..]].concat()).map_err(problem)?;
            }
        }
        encoder.add_icc_profile(space.profile()).map_err(problem)?;
        encoder
            .encode(&pixels, picture.width as u16, picture.height as u16, jpeg_encoder::ColorType::Rgb)
            .map_err(problem)?;
        Ok(out)
    };
    if !t.jpeg_limit {
        return at(t.jpeg_quality.clamp(1, 100));
    }
    // the best quality that fits
    let most = (t.jpeg_mb.max(0.1) as f64 * 1e6) as usize;
    let (mut low, mut high) = (1u8, 100u8);
    let mut best = None;
    let mut quality = 90;
    while low <= high {
        let file = at(quality)?;
        if file.len() <= most {
            low = quality + 1;
            best = Some(file);
        } else {
            high = quality - 1;
        }
        quality = low.midpoint(high);
    }
    best.ok_or_else(|| {
        format!("it doesn't fit into {} MB, even at the lowest quality", crate::formats::short(t.jpeg_mb))
    })
}

// ---- WebP

unsafe extern "C" {
    fn nipp_webp(
        rgb: *const u8,
        width: i32,
        height: i32,
        quality: f32,
        lossless: i32,
        length: *mut usize,
        error: *mut i32,
    ) -> *mut u8;
    fn nipp_webp_free(data: *mut u8);
}

fn webp(picture: &Picture16, look: &Look, space: Space, data: Option<&Data>) -> Result<Vec<u8>, String> {
    let (w, h) = size(picture);
    if w.max(h) > WEBP_EDGE {
        return Err("a WebP can have at most 16,383 pixels a side".into());
    }
    let pixels = eight_bits(picture);
    let quality = look.tuning.webp_quality;
    let lossless = match look.tuning.webp_speed {
        _ if quality < LOSSLESS => -1,
        Speed::Fast => 1,
        Speed::Medium => 4,
        Speed::Smallest => 8,
    };
    let (mut length, mut error) = (0, 0);
    // SAFETY: the pixels are width x height x 3 bytes, and the result is
    // copied before it is freed.
    let body = unsafe {
        let made = nipp_webp(pixels.as_ptr(), w as i32, h as i32, quality as f32, lossless, &mut length, &mut error);
        if made.is_null() {
            return Err(match error {
                1 | 2 => "there is not enough memory to make the WebP".into(),
                _ => format!("the WebP couldn't be made (libwebp's error {error})"),
            });
        }
        let body = std::slice::from_raw_parts(made, length).to_vec();
        nipp_webp_free(made);
        body
    };
    // libwebp gives RIFF, WEBP and the picture. The longer kind of file has a
    // header first, which says that there is a profile and photo data.
    let mut out = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
    let xmp = data.and_then(|d| d.xmp.as_ref());
    out.push(0x20 | if data.is_some() { 8 } else { 0 } | if xmp.is_some() { 4 } else { 0 });
    out.extend([0; 3]);
    out.extend(&(w - 1).to_le_bytes()[..3]);
    out.extend(&(h - 1).to_le_bytes()[..3]);
    let part = |out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]| {
        out.extend(name);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out.resize(out.len().next_multiple_of(2), 0);
    };
    part(&mut out, b"ICCP", space.profile());
    out.extend(body.get(12..).ok_or("the WebP couldn't be made")?);
    if let Some(data) = data {
        part(&mut out, b"EXIF", &data.block((w, h), space));
    }
    if let Some(xmp) = xmp {
        part(&mut out, b"XMP ", xmp);
    }
    let length = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&length.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::decode_jpeg;

    fn sample() -> Picture16 {
        let (width, height) = (150, 131);
        let data = (0..width * height)
            .flat_map(|i| {
                let (x, y) = (i % width, i / width);
                [(x * 430) as u16, (y * 490) as u16, ((x ^ y) * 250) as u16]
            })
            .collect();
        Picture16 { width, height, data }
    }

    fn with(format: Format) -> Look {
        Look { format, ..Look::default() }
    }

    #[test]
    fn png_is_read_back_exactly() {
        let picture = sample();
        for deep in [true, false] {
            for threads in [1, 3] {
                let mut look = with(Format::Png);
                look.set_deep(deep);
                let mut data = Data::default();
                data.xmp = Some(b"<x/>".to_vec());
                let file = encode(&picture, &look, Some(&data), threads);
                let back = image::load_from_memory(&file.unwrap()).unwrap();
                if deep {
                    assert_eq!(back.into_rgb16().into_raw(), picture.data);
                } else {
                    assert_eq!(back.into_rgb8().into_raw(), eight_bits(&picture));
                }
            }
        }
    }

    #[test]
    fn jpeg_is_close_and_fits_its_limit() {
        let picture = sample();
        let mut look = with(Format::Jpeg);
        look.tuning.jpeg_quality = 100;
        let file = encode(&picture, &look, None, 1).unwrap();
        let back = decode_jpeg(&file).unwrap();
        let off = back.as_raw().iter().zip(eight_bits(&picture)).map(|(a, b)| a.abs_diff(b) as u64).sum::<u64>();
        assert!(off / (150 * 131 * 3) < 4, "{off}");
        look.tuning.jpeg_limit = true;
        look.tuning.jpeg_mb = 0.0;
        // 0.1 MB is the least that can be asked for
        assert!(encode(&picture, &look, None, 1).unwrap().len() <= 100_000);
    }

    #[test]
    fn a_copied_jpeg_keeps_its_picture() {
        let from = jpeg(&sample(), &with(Format::Jpeg), Space::Srgb, None).unwrap();
        let new = jpeg_as_it_is(&from, 6, None, None).unwrap();
        let pixels = |file: &[u8]| crate::picture::decode_jpeg(file).unwrap();
        assert_eq!(pixels(&new), pixels(&from));
        let path = std::env::temp_dir().join(format!("nipp-copied-{}.jpg", std::process::id()));
        std::fs::write(&path, &new).unwrap();
        let meta = crate::exif::read(&mut crate::exif::Source::open(&path).unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(meta.orientation, 6);
        assert!(jpeg_as_it_is(&from[..20], 1, None, None).is_err());
    }

    #[test]
    fn repeats_are_packed_and_unpacked() {
        let unpack = |packed: &[u8]| {
            let (mut out, mut i) = (Vec::new(), 0);
            while i < packed.len() {
                let n = packed[i] as i8 as i32;
                if n >= 0 {
                    out.extend(&packed[i + 1..i + 2 + n as usize]);
                    i += 2 + n as usize;
                } else {
                    out.extend(std::iter::repeat_n(packed[i + 1], (1 - n) as usize));
                    i += 2;
                }
            }
            out
        };
        let rows: [Vec<u8>; 5] =
            [vec![7; 1000], (0..=255).collect(), vec![1, 1, 2, 2, 2, 3], vec![5], [vec![0; 200], (0..200).collect()].concat()];
        for row in rows {
            let mut packed = Vec::new();
            pack(&row, &mut packed);
            assert_eq!(unpack(&packed), row);
        }
    }

    #[test]
    fn checksums_of_pieces_join() {
        let all: Vec<u8> = (0..20000u32).map(|v| (v * 7) as u8).collect();
        let (a, b) = all.split_at(7001);
        assert_eq!(joined(checksum(a), checksum(b), b.len()), checksum(&all));
    }
}
