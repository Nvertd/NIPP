//! Opens finished pictures: TIFF, PNG, PSD and WebP files. Unlike raws and
//! camera JPEGs they hold no small preview, so the picture itself is read,
//! row by row and only as much of it as is needed.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use image::{ImageBuffer, Rgb, RgbImage};

use crate::color::{self, Source, Space};
use crate::files::Form;
use crate::picture;
use crate::raw::{Picture16, share};

/// What a file says before its picture.
#[derive(Clone, Debug, Default)]
pub struct Head {
    pub width: u32,
    pub height: u32,
    pub bits: u16,
    /// Where the block with the camera's data starts.
    pub exif: Option<u64>,
    pub xmp: Option<Vec<u8>>,
    pub profile: Vec<u8>,
}

pub trait File: Read + Seek {}
impl<T: Read + Seek> File for T {}

type Result<T> = std::result::Result<T, String>;

/// The most bytes that a profile or packet may have.
const MOST: u64 = 64 << 20;
/// The longest side of a picture, in pixels.
const WIDEST: u32 = 300_000;

fn io(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::UnexpectedEof => "the file is shorter than it says".to_owned(),
        _ => e.to_string(),
    }
}

fn take(file: &mut dyn File, at: u64, len: u64) -> Result<Vec<u8>> {
    if len > MOST {
        return Err("the file is damaged".into());
    }
    file.seek(SeekFrom::Start(at)).map_err(io)?;
    let mut out = Vec::new();
    file.take(len).read_to_end(&mut out).map_err(io)?;
    if out.len() as u64 != len { Err("the file is shorter than it says".into()) } else { Ok(out) }
}

fn be16(b: &[u8]) -> u32 {
    u16::from_be_bytes([b[0], b[1]]) as u32
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// The head of a file of this form.
pub fn head(file: &mut dyn File, form: Form) -> Result<Head> {
    let head = match form {
        Form::Tiff => Tiff::open(file)?.head,
        Form::Png => png_head(file)?,
        Form::Psd => Psd::open(file)?.head,
        Form::WebP => webp_head(file)?,
        Form::Raw | Form::Jpeg => return Err("it is of another kind".into()),
    };
    if head.width == 0 || head.height == 0 || head.width.max(head.height) > WIDEST {
        return Err("the file is damaged".into());
    }
    Ok(head)
}

/// Takes in the rows of a picture, all of them or a few of each block.
struct Sink<'a> {
    width: usize,
    height: usize,
    /// So many pixels each way become one.
    step: usize,
    sums: Vec<u32>,
    counts: u32,
    out: Vec<u16>,
    /// The rows that are needed.
    wanted: Vec<bool>,
    threads: usize,
    stop: &'a AtomicBool,
}

impl Sink<'_> {
    fn size(&self) -> (usize, usize) {
        ((self.width / self.step).max(1), (self.height / self.step).max(1))
    }

    /// Whether this row is needed.
    fn wants(&self, y: usize) -> bool {
        self.wanted[y]
    }

    /// Takes two rows of each block, or all if there are only a few.
    fn want_some(&mut self) {
        let (step, blocks) = (self.step, self.size().1);
        let is_wanted = |y: usize| {
            y / step < blocks && (step <= 2 || y % step == step / 4 || y % step == step * 3 / 4)
        };
        self.wanted = (0..self.height).map(is_wanted).collect();
    }

    /// Takes one row of each block, the one that is soonest in its piece. The
    /// rows before it have to be unpacked too.
    fn want_soonest(&mut self, piece: usize) {
        let (step, blocks) = (self.step, self.size().1);
        self.wanted = vec![false; self.height];
        for block in 0..blocks {
            let rows = block * step..((block + 1) * step).min(self.height);
            if let Some(y) = rows.min_by_key(|y| y % piece) {
                self.wanted[y] = true;
            }
        }
    }

    /// Takes the next row it wants, as red, green and blue.
    fn add(&mut self, y: usize, row: &[u16]) -> Result<()> {
        if self.stop.load(Ordering::Relaxed) {
            return Err("not needed anymore".into());
        }
        if self.step == 1 {
            self.out.extend_from_slice(&row[..self.width * 3]);
            return Ok(());
        }
        let columns = self.size().0;
        let step = self.step.min(self.width);
        for (sum, block) in self.sums.as_chunks_mut::<3>().0.iter_mut().zip(row.chunks_exact(step * 3)) {
            for px in block.as_chunks::<3>().0 {
                for c in 0..3 {
                    sum[c] += px[c] as u32;
                }
            }
        }
        self.counts += step as u32;
        let is_last = (y + 1..(y / self.step + 1) * self.step).all(|y| y >= self.height || !self.wants(y));
        if is_last {
            let n = self.counts;
            self.out.extend(self.sums[..columns * 3].iter().map(|v| ((v + n / 2) / n) as u16));
            self.sums.fill(0);
            self.counts = 0;
        }
        Ok(())
    }
}

/// The picture as it is stored, made smaller by a whole number.
fn read(
    file: &mut dyn File,
    form: Form,
    step: impl Fn(&Head) -> usize,
    threads: usize,
    stop: &AtomicBool,
) -> Result<(Picture16, Head)> {
    let head = head(file, form)?;
    let (width, height) = (head.width as usize, head.height as usize);
    // 16-bit numbers of a block have to fit into their sum
    let step = step(&head).clamp(1, 200).min(width.min(height));
    let (sums, out, wanted) = (Vec::new(), Vec::new(), Vec::new());
    let mut sink = Sink { width, height, step, sums, counts: 0, out, wanted, threads, stop };
    sink.want_some();
    let (w, h) = sink.size();
    sink.sums = vec![0; w * 3];
    sink.out.reserve_exact(w * h * 3);
    match form {
        Form::Tiff => Tiff::open(file)?.rows(file, &mut sink)?,
        Form::Png => png_rows(file, &mut sink)?,
        Form::Psd => Psd::open(file)?.rows(file, &mut sink)?,
        Form::WebP => webp_rows(file, &mut sink)?,
        Form::Raw | Form::Jpeg => {}
    }
    if sink.out.len() != w * h * 3 {
        return Err("the file is damaged".into());
    }
    Ok((Picture16 { width: w, height: h, data: sink.out }, head))
}

/// The upright picture for the screen, with a long side of about `edge` or
/// more, if the file has that many pixels.
pub fn picture(
    path: &Path,
    form: Form,
    orientation: u16,
    edge: u32,
    threads: usize,
    stop: &AtomicBool,
) -> Result<RgbImage> {
    let mut file = std::fs::File::open(path).map_err(io)?;
    let step = |head: &Head| (head.width.max(head.height) / edge.max(1)).max(1) as usize;
    let (mut picture, head) = read(&mut file, form, step, threads, stop)?;
    color::convert(&mut picture, &colors(&head), Space::Srgb, threads);
    let (w, h) = (picture.width as u32, picture.height as u32);
    let eight = picture.data.iter().map(|v| ((*v as u32 + 128) / 257) as u8).collect();
    let image = RgbImage::from_raw(w, h, eight).ok_or("the file is damaged")?;
    Ok(picture::upright(image, orientation))
}

/// The whole upright picture, and the colors it is in.
pub fn whole(file: &[u8], form: Form, orientation: u16, threads: usize) -> Result<(Picture16, Source)> {
    let mut file = std::io::Cursor::new(file);
    let (picture, head) = read(&mut file, form, |_| 1, threads, &AtomicBool::new(false))?;
    Ok((upright(picture, orientation), colors(&head)))
}

/// Without a profile, or with one for something else, it counts as sRGB.
fn colors(head: &Head) -> Source {
    Source::read(&head.profile).unwrap_or(Source::Known(Space::Srgb))
}

fn upright(picture: Picture16, orientation: u16) -> Picture16 {
    use image::imageops::{flip_horizontal, flip_vertical, rotate90, rotate180, rotate270};
    if !(2..=8).contains(&orientation) {
        return picture;
    }
    let (w, h) = (picture.width as u32, picture.height as u32);
    let Some(img) = ImageBuffer::<Rgb<u16>, Vec<u16>>::from_raw(w, h, picture.data) else {
        return Picture16 { width: 0, height: 0, data: Vec::new() };
    };
    let img = match orientation {
        2 => flip_horizontal(&img),
        3 => rotate180(&img),
        4 => flip_vertical(&img),
        5 => flip_horizontal(&rotate90(&img)),
        6 => rotate90(&img),
        7 => flip_horizontal(&rotate270(&img)),
        _ => rotate270(&img),
    };
    Picture16 { width: img.width() as usize, height: img.height() as usize, data: img.into_raw() }
}

// ---- TIFF

#[derive(Default)]
struct Tiff {
    head: Head,
    big: bool,
    /// Channels in the file. Those after the colors are left out.
    samples: usize,
    /// How the numbers are meant: 0 and 1 gray, 2 RGB, 3 a list of colors.
    meaning: u32,
    compression: u32,
    /// Whether each number is stored as the difference to the one on its left.
    differs: bool,
    /// Whether each channel is stored on its own.
    apart: bool,
    /// Size of the pieces, which are as wide as the picture unless they are tiles.
    piece: (usize, usize),
    is_tiled: bool,
    offsets: Vec<u64>,
    lengths: Vec<u64>,
    palette: Vec<u16>,
}

impl Tiff {
    fn u16(&self, b: &[u8]) -> u16 {
        if self.big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) }
    }

    fn u32(&self, b: &[u8]) -> u32 {
        if self.big { be32(b) } else { le32(b) }
    }

    /// Tag, kind, count and the bytes of each entry, and the next directory.
    #[allow(clippy::type_complexity)]
    fn directory(&self, file: &mut dyn File, at: u32) -> Result<(Vec<(u16, u16, u32, [u8; 4])>, u32)> {
        let count = self.u16(&take(file, at as u64, 2)?) as u64;
        let bytes = take(file, at as u64 + 2, count * 12 + 4)?;
        let entries = bytes.chunks_exact(12).take(count as usize);
        let entries = entries.map(|e| (self.u16(e), self.u16(&e[2..]), self.u32(&e[4..]), [e[8], e[9], e[10], e[11]]));
        Ok((entries.collect(), self.u32(&bytes[count as usize * 12..])))
    }

    fn bytes(&self, file: &mut dyn File, (_, kind, count, value): &(u16, u16, u32, [u8; 4])) -> Result<Vec<u8>> {
        let size = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 13 => 4,
            _ => 8,
        } * *count as u64;
        if size <= 4 { Ok(value[..size as usize].to_vec()) } else { take(file, self.u32(value) as u64, size) }
    }

    fn numbers(&self, file: &mut dyn File, e: &(u16, u16, u32, [u8; 4])) -> Result<Vec<u32>> {
        let bytes = self.bytes(file, e)?;
        Ok(match e.1 {
            1 | 7 => bytes.iter().map(|b| *b as u32).collect(),
            3 => bytes.chunks_exact(2).map(|b| self.u16(b) as u32).collect(),
            4 | 13 => bytes.chunks_exact(4).map(|b| self.u32(b)).collect(),
            _ => Vec::new(),
        })
    }

    fn open(file: &mut dyn File) -> Result<Tiff> {
        let start = take(file, 0, 8)?;
        let mut first = Tiff { big: start.starts_with(b"MM"), ..Tiff::default() };
        match &start[..4] {
            b"II*\0" | b"MM\0*" => {}
            b"II+\0" | b"MM\0+" => return Err("TIFF files larger than 4 GB can't be opened".into()),
            _ => return Err("it is not a TIFF file".into()),
        }
        // the largest picture, as the first one can be a small preview
        let mut best: Option<Tiff> = None;
        let mut todo = vec![first.u32(&start[4..])];
        let mut why = None;
        let mut steps = 0;
        while let Some(at) = todo.pop().filter(|at| *at > 0 && steps < 32) {
            steps += 1;
            let (entries, next) = match first.directory(file, at) {
                Ok(read) => read,
                Err(e) if steps == 1 => return Err(e),
                Err(_) => continue,
            };
            todo.push(next);
            if steps == 1 {
                for e in &entries {
                    match e.0 {
                        0x2bc => first.head.xmp = first.bytes(file, e).ok(),
                        0x8773 => first.head.profile = first.bytes(file, e).unwrap_or_default(),
                        0x14a => todo.splice(0..0, first.numbers(file, e)?).for_each(drop),
                        _ => {}
                    }
                }
            }
            match first.layout(file, &entries) {
                Ok(tiff) => {
                    let area = |t: &Tiff| t.head.width as u64 * t.head.height as u64;
                    if best.as_ref().is_none_or(|b| area(&tiff) > area(b)) {
                        best = Some(tiff);
                    }
                }
                Err(e) => why = why.or(Some(e)),
            }
        }
        let mut best = best.ok_or_else(|| why.unwrap_or_else(|| "it holds no picture".into()))?;
        best.head = Head { width: best.head.width, height: best.head.height, bits: best.head.bits, ..first.head };
        best.head.exif = Some(0);
        Ok(best)
    }

    /// How the picture of a directory is stored.
    fn layout(&self, file: &mut dyn File, entries: &[(u16, u16, u32, [u8; 4])]) -> Result<Tiff> {
        let mut t = Tiff { big: self.big, samples: 1, compression: 1, meaning: 2, ..Tiff::default() };
        let (mut bits, mut rows) = (vec![1], u32::MAX);
        for e in entries {
            let one = |file: &mut dyn File| Ok::<u32, String>(self.numbers(file, e)?.first().copied().unwrap_or(0));
            match e.0 {
                0x100 => t.head.width = one(file)?,
                0x101 => t.head.height = one(file)?,
                0x102 => bits = self.numbers(file, e)?,
                0x103 => t.compression = one(file)?,
                0x106 => t.meaning = one(file)?,
                0x111 | 0x144 => t.offsets = self.numbers(file, e)?.into_iter().map(u64::from).collect(),
                0x117 | 0x145 => t.lengths = self.numbers(file, e)?.into_iter().map(u64::from).collect(),
                0x115 => t.samples = one(file)? as usize,
                0x116 => rows = one(file)?,
                0x11c => t.apart = one(file)? == 2,
                0x13d => match one(file)? {
                    1 => {}
                    2 => t.differs = true,
                    _ => return Err("TIFF files with floating-point numbers can't be opened".into()),
                },
                0x140 => t.palette = self.numbers(file, e)?.into_iter().map(|v| v as u16).collect(),
                0x142 => (t.piece.0, t.is_tiled) = (one(file)? as usize, true),
                0x143 => t.piece.1 = one(file)? as usize,
                0x153 if one(file)? == 3 => return Err("TIFF files with floating-point numbers can't be opened".into()),
                _ => {}
            }
        }
        if t.head.width == 0 || t.head.height == 0 || t.head.width.max(t.head.height) > WIDEST {
            return Err("it holds no picture".into());
        }
        t.head.bits = bits[0] as u16;
        if bits.iter().any(|b| *b != bits[0]) || !matches!(bits[0], 8 | 16) {
            return Err(format!("TIFF files with {} bits can't be opened", bits[0]));
        }
        let needed = match t.meaning {
            0 | 1 => 1,
            2 => 3,
            3 if bits[0] == 8 && t.palette.len() >= 768 => 1,
            5 => return Err("TIFF files in CMYK can't be opened".into()),
            _ => return Err("TIFF files with this kind of colors can't be opened".into()),
        };
        if t.samples < needed || t.samples > 64 {
            return Err("the file is damaged".into());
        }
        if !matches!(t.compression, 1 | 5 | 8 | 32773 | 32946) {
            return Err("TIFF files with this compression can't be opened".into());
        }
        if !t.is_tiled {
            t.piece = (t.head.width as usize, rows.min(t.head.height) as usize);
        }
        // tiles can be a little larger than the picture
        let most = WIDEST as usize;
        if t.piece.0 == 0 || t.piece.1 == 0 || t.piece.0 > most || t.piece.1 > most {
            return Err("the file is damaged".into());
        }
        let (across, down) = t.pieces();
        let count = across * down * if t.apart { t.samples } else { 1 };
        if t.lengths.is_empty() && t.compression == 1 {
            t.lengths = vec![t.piece_bytes() as u64; count];
        }
        if t.offsets.len() < count || t.lengths.len() < count {
            return Err("the file is damaged".into());
        }
        Ok(t)
    }

    fn pieces(&self) -> (usize, usize) {
        ((self.head.width as usize).div_ceil(self.piece.0), (self.head.height as usize).div_ceil(self.piece.1))
    }

    /// Bytes of one row of a piece.
    fn row_bytes(&self) -> usize {
        self.piece.0 * (self.head.bits as usize / 8) * if self.apart { 1 } else { self.samples }
    }

    fn piece_bytes(&self) -> usize {
        self.row_bytes() * self.piece.1
    }

    /// The rows of a piece, one after the other.
    fn unpack<'a>(&self, file: &'a mut dyn File, piece: usize, rows: usize) -> Result<Box<dyn Read + 'a>> {
        let (at, len) = (self.offsets[piece], self.lengths[piece]);
        file.seek(SeekFrom::Start(at)).map_err(io)?;
        let packed = BufReader::with_capacity(1 << 16, file.take(len));
        let size = self.row_bytes() * rows;
        Ok(match self.compression {
            1 => Box::new(packed),
            8 | 32946 => Box::new(flate2::bufread::ZlibDecoder::new(packed)),
            5 => Box::new(std::io::Cursor::new(unpack_lzw(packed, size)?)),
            _ => Box::new(std::io::Cursor::new(unpack_bits(packed, size)?)),
        })
    }

    fn rows(&self, file: &mut dyn File, sink: &mut Sink) -> Result<()> {
        let (across, down) = self.pieces();
        let planes = if self.apart { self.samples.min(if self.meaning == 2 { 3 } else { 1 }) } else { 1 };
        let per_plane = across * down;
        let row_bytes = self.row_bytes();
        let step = if self.apart { 1 } else { self.samples };
        let width = self.head.width as usize;
        // one piece for each row can be read as it comes, others side by side
        let is_simple = across == 1 && planes == 1;
        if is_simple && self.compression != 1 {
            if sink.step >= self.piece.1 / 2 && self.piece.1 > 1 && sink.step > 2 {
                sink.want_soonest(self.piece.1);
            }
            // several pieces at once, unless they are huge
            if sink.threads > 1 && self.piece_bytes() < 16 << 20 {
                return self.rows_at_once(file, sink);
            }
        }
        let mut line = vec![0u8; row_bytes];
        let mut numbers = vec![0u16; self.piece.0 * step];
        let mut rgb = vec![0u16; width * 3];
        for band in 0..down {
            let top = band * self.piece.1;
            let rows = if self.is_tiled { self.piece.1 } else { self.piece.1.min(self.head.height as usize - top) };
            let wanted: Vec<usize> =
                (0..rows).filter(|y| top + y < self.head.height as usize && sink.wants(top + y)).collect();
            let Some(last) = wanted.last().copied() else { continue };
            if is_simple && self.compression == 1 {
                for y in wanted {
                    file.seek(SeekFrom::Start(self.offsets[band] + (y * row_bytes) as u64)).map_err(io)?;
                    file.read_exact(&mut line).map_err(io)?;
                    self.numbers_of(&line, step, &mut numbers);
                    self.colors_of(&numbers, step, 0, 0, &mut rgb);
                    sink.add(top + y, &rgb)?;
                }
                continue;
            }
            if is_simple {
                let mut from = self.unpack(file, band, last + 1)?;
                for y in 0..=last {
                    from.read_exact(&mut line).map_err(io)?;
                    if sink.wants(top + y) {
                        self.numbers_of(&line, step, &mut numbers);
                        self.colors_of(&numbers, step, 0, 0, &mut rgb);
                        sink.add(top + y, &rgb)?;
                    }
                }
                continue;
            }
            let mut parts = Vec::with_capacity(planes * across);
            for plane in 0..planes {
                for column in 0..across {
                    let piece = plane * per_plane + band * across + column;
                    let mut bytes = vec![0; row_bytes * (last + 1)];
                    self.unpack(file, piece, last + 1)?.read_exact(&mut bytes).map_err(io)?;
                    parts.push(bytes);
                }
            }
            for y in wanted {
                for plane in 0..planes {
                    for column in 0..across {
                        let part = &parts[plane * across + column];
                        self.numbers_of(&part[y * row_bytes..(y + 1) * row_bytes], step, &mut numbers);
                        self.colors_of(&numbers, step, plane, column * self.piece.0, &mut rgb);
                    }
                }
                sink.add(top + y, &rgb)?;
            }
        }
        Ok(())
    }

    /// The same for pieces as wide as the picture, unpacked on several threads.
    fn rows_at_once(&self, file: &mut dyn File, sink: &mut Sink) -> Result<()> {
        let (rows, height, width) = (self.piece.1, self.head.height as usize, self.head.width as usize);
        let bands: Vec<usize> =
            (0..self.pieces().1).filter(|b| (b * rows..((b + 1) * rows).min(height)).any(|y| sink.wants(y))).collect();
        for some in bands.chunks(sink.threads * 2) {
            let packed: Vec<(usize, Vec<u8>)> = some
                .iter()
                .map(|band| Ok((*band, take(file, self.offsets[*band], self.lengths[*band])?)))
                .collect::<Result<_>>()?;
            type Rows = Result<Vec<(usize, Vec<u16>)>>;
            let done: Vec<Mutex<Rows>> = packed.iter().map(|_| Mutex::new(Ok(Vec::new()))).collect();
            let wanted = &sink.wanted;
            share(packed.len(), sink.threads, |i| {
                let (band, packed) = &packed[i];
                let work = || -> Rows {
                    let top = band * rows;
                    let last = (0..rows.min(height - top)).rev().find(|y| wanted[top + y]).unwrap_or(0);
                    let mut packed = std::io::Cursor::new(packed);
                    let alone = Tiff { offsets: vec![0], lengths: vec![u64::MAX], palette: self.palette.clone(), head: Head { bits: self.head.bits, ..Head::default() }, ..*self };
                    let mut from = alone.unpack(&mut packed, 0, last + 1)?;
                    let mut line = vec![0u8; self.row_bytes()];
                    let mut numbers = vec![0u16; self.piece.0 * self.samples];
                    let mut out = Vec::new();
                    for y in 0..=last {
                        from.read_exact(&mut line).map_err(io)?;
                        if wanted[top + y] {
                            let mut rgb = vec![0u16; width * 3];
                            self.numbers_of(&line, self.samples, &mut numbers);
                            self.colors_of(&numbers, self.samples, 0, 0, &mut rgb);
                            out.push((top + y, rgb));
                        }
                    }
                    Ok(out)
                };
                let result = work();
                *done[i].lock().unwrap_or_else(|e| e.into_inner()) = result;
            });
            for rows in done {
                for (y, rgb) in rows.into_inner().unwrap_or_else(|e| e.into_inner())? {
                    sink.add(y, &rgb)?;
                }
            }
        }
        Ok(())
    }

    /// The stored numbers of a row, widened to 16 bits.
    fn numbers_of(&self, line: &[u8], step: usize, out: &mut [u16]) {
        if self.head.bits == 16 {
            for (out, b) in out.iter_mut().zip(line.as_chunks::<2>().0) {
                *out = if self.big { u16::from_be_bytes(*b) } else { u16::from_le_bytes(*b) };
            }
            if self.differs {
                for i in step..out.len() {
                    out[i] = out[i].wrapping_add(out[i - step]);
                }
            }
            return;
        }
        for (out, b) in out.iter_mut().zip(line) {
            *out = *b as u16;
        }
        if self.differs {
            for i in step..out.len() {
                out[i] = (out[i] + out[i - step]) & 0xff;
            }
        }
        if self.meaning != 3 {
            out.iter_mut().for_each(|v| *v *= 257);
        }
    }

    /// Puts the numbers of a piece into the row from pixel `left` on.
    fn colors_of(&self, numbers: &[u16], step: usize, plane: usize, left: usize, rgb: &mut [u16]) {
        let pixels = numbers.chunks_exact(step);
        let out = rgb[left * 3..].as_chunks_mut::<3>().0;
        for (out, px) in out.iter_mut().zip(pixels) {
            match self.meaning {
                2 if self.apart => out[plane] = px[0],
                2 => *out = [px[0], px[1], px[2]],
                3 => *out = [0, 256, 512].map(|at| self.palette[at + (px[0] & 0xff) as usize]),
                0 => *out = [u16::MAX - px[0]; 3],
                _ => *out = [px[0]; 3],
            }
        }
    }
}

/// The LZW of TIFF files, until `size` bytes are there.
fn unpack_lzw(mut packed: impl BufRead, size: usize) -> Result<Vec<u8>> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    if size as u64 > 4 << 30 {
        return Err("the file is damaged".into());
    }
    let mut out: Vec<u8> = Vec::with_capacity(size);
    // where each code's bytes are in what was unpacked, and how many
    let mut codes: Vec<(usize, usize)> = Vec::with_capacity(4096);
    let mut before: Option<(usize, usize)> = None;
    let (mut bits, mut held, mut width) = (0u32, 0u32, 9);
    let mut input = Vec::new();
    packed.read_to_end(&mut input).map_err(io)?;
    for byte in input {
        bits = bits << 8 | byte as u32;
        held += 8;
        if held < width {
            continue;
        }
        held -= width;
        let code = (bits >> held) as usize & ((1 << width) - 1);
        bits &= (1 << held) - 1;
        if code == CLEAR {
            codes.clear();
            (before, width) = (None, 9);
            continue;
        }
        if code == END || out.len() >= size {
            break;
        }
        let at = out.len();
        if code < CLEAR {
            out.push(code as u8);
        } else if let Some(&(from, len)) = codes.get(code - 258) {
            (0..len).for_each(|i| out.push(out[from + i]));
        } else if let (Some((from, len)), true) = (before, code == 258 + codes.len()) {
            // the bytes before and their first one again
            (0..len).for_each(|i| out.push(out[from + i]));
            out.push(out[from]);
        } else {
            return Err("the file is damaged".into());
        }
        if let Some((from, len)) = before
            && codes.len() < 4096 - 258
        {
            codes.push((from, len + 1)); // the next byte follows it already
        }
        before = Some((at, out.len() - at));
        width = match 258 + codes.len() {
            0..511 => 9,
            511..1023 => 10,
            1023..2047 => 11,
            _ => 12,
        };
    }
    Ok(out)
}

/// PackBits, as TIFF and PSD files use it.
fn unpack_bits(mut packed: impl Read, size: usize) -> Result<Vec<u8>> {
    let mut input = Vec::new();
    packed.read_to_end(&mut input).map_err(io)?;
    let mut out = Vec::with_capacity(size.min(input.len() * 64));
    let mut rest = &input[..];
    while let [n, following @ ..] = rest
        && out.len() < size
    {
        rest = following;
        match *n as i8 {
            -128 => {}
            n if n >= 0 => {
                let count = (n as usize + 1).min(rest.len());
                out.extend_from_slice(&rest[..count]);
                rest = &rest[count..];
            }
            n => {
                let [value, following @ ..] = rest else { break };
                out.resize(out.len() + (1 - n as isize) as usize, *value);
                rest = following;
            }
        }
    }
    Ok(out)
}

// ---- PNG

const XMP_IN_PNG: &[u8] = b"XML:com.adobe.xmp\0";

fn png_head(file: &mut dyn File) -> Result<Head> {
    let start = take(file, 0, 33)?;
    if !start.starts_with(b"\x89PNG\r\n\x1a\n") || &start[12..16] != b"IHDR" {
        return Err("it is not a PNG file".into());
    }
    let mut head = Head { width: be32(&start[16..]), height: be32(&start[20..]), ..Head::default() };
    head.bits = if start[24] == 16 { 16 } else { 8 };
    let mut at = 33;
    // photo data can also follow the picture, but then it isn't looked for
    while let Ok(part) = take(file, at, 8) {
        let len = be32(&part) as u64;
        match &part[4..] {
            b"IDAT" | b"IEND" => break,
            b"eXIf" => head.exif = Some(at + 8),
            b"iCCP" => {
                let body = take(file, at + 8, len)?;
                let zipped = body.iter().position(|b| *b == 0).and_then(|end| body.get(end + 2..)).unwrap_or_default();
                let mut profile = Vec::new();
                let unzipped = flate2::read::ZlibDecoder::new(zipped).take(MOST).read_to_end(&mut profile);
                head.profile = if unzipped.is_ok() { profile } else { Vec::new() };
            }
            b"iTXt" => {
                let body = take(file, at + 8, len)?;
                if let Some([zipped, _, rest @ ..]) = body.strip_prefix(XMP_IN_PNG) {
                    // language and translated name, both mostly empty
                    let text = rest.splitn(3, |b| *b == 0).nth(2).unwrap_or_default();
                    let mut packet = text.to_vec();
                    if *zipped == 1 {
                        packet.clear();
                        let unzipped = flate2::read::ZlibDecoder::new(text).take(MOST).read_to_end(&mut packet);
                        unzipped.map_err(io)?;
                    }
                    head.xmp = Some(packet);
                }
            }
            _ => {}
        }
        at += len + 12;
    }
    Ok(head)
}

fn png_rows(file: &mut dyn File, sink: &mut Sink) -> Result<()> {
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    let bad = |e: png::DecodingError| format!("the PNG can't be read ({e})");
    let mut decoder = png::Decoder::new(BufReader::with_capacity(1 << 18, file));
    decoder.set_transformations(png::Transformations::EXPAND);
    decoder.set_limits(png::Limits { bytes: 1 << 30 });
    let mut reader = decoder.read_info().map_err(bad)?;
    let (color, depth) = reader.output_color_type();
    let channels = color.samples();
    let deep = depth == png::BitDepth::Sixteen;
    let mut rgb = vec![0u16; sink.width * 3];
    let mut add = |sink: &mut Sink, y: usize, row: &[u8]| -> Result<()> {
        let value = |i: usize| -> u32 { if deep { be16(&row[i * 2..]) } else { row[i] as u32 * 257 } };
        for (x, out) in rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let at = x * channels;
            let mut px = if channels < 3 { [value(at); 3] } else { [value(at), value(at + 1), value(at + 2)] };
            if channels % 2 == 0 {
                // what can be seen through is white
                let part = value(at + channels - 1);
                px = px.map(|v| (v as u64 * part as u64 / 65535) as u32 + 65535 - part);
            }
            *out = px.map(|v| v as u16);
        }
        sink.add(y, &rgb)
    };
    if reader.info().interlaced {
        let mut all = vec![0; reader.output_buffer_size().ok_or("the PNG is too large")?];
        let row = reader.next_frame(&mut all).map_err(bad)?.line_size;
        for y in (0..sink.height).filter(|y| sink.wants(*y)).collect::<Vec<_>>() {
            add(sink, y, all.get(y * row..(y + 1) * row).ok_or("the file is damaged")?)?;
        }
        return Ok(());
    }
    for y in 0..sink.height {
        let row = reader.next_row().map_err(bad)?.ok_or("the file is shorter than it says")?;
        if sink.wants(y) {
            add(sink, y, row.data())?;
        }
    }
    Ok(())
}

// ---- PSD

struct Psd {
    head: Head,
    /// For pictures wider or higher than 30,000 pixels.
    is_large: bool,
    channels: usize,
    is_gray: bool,
    is_packed: bool,
    /// Where the picture starts.
    start: u64,
}

impl Psd {
    fn open(file: &mut dyn File) -> Result<Psd> {
        let start = take(file, 0, 26)?;
        if !start.starts_with(b"8BPS") {
            return Err("it is not a PSD file".into());
        }
        let is_large = be16(&start[4..]) == 2;
        let bits = be16(&start[22..]) as u16;
        let mut psd = Psd {
            head: Head { height: be32(&start[14..]), width: be32(&start[18..]), bits, ..Head::default() },
            is_large,
            channels: be16(&start[12..]) as usize,
            is_gray: matches!(be16(&start[24..]), 1 | 8),
            is_packed: false,
            start: 0,
        };
        if !matches!(bits, 8 | 16) {
            return Err(format!("PSD files with {bits} bits can't be opened"));
        }
        if !matches!(be16(&start[24..]), 1 | 3 | 8) {
            return Err("only PSD files in RGB and grayscale can be opened".into());
        }
        if psd.channels < if psd.is_gray { 1 } else { 3 } {
            return Err("the file is damaged".into());
        }
        let mut at = 26 + 4 + be32(&take(file, 26, 4)?) as u64;
        let end = at + 4 + be32(&take(file, at, 4)?) as u64;
        at += 4;
        while at + 12 <= end {
            let part = take(file, at, 7)?;
            if !part.starts_with(b"8BIM") {
                break;
            }
            let id = be16(&part[4..]);
            let name = (1 + part[6] as u64).next_multiple_of(2);
            let len = be32(&take(file, at + 6 + name, 4)?) as u64;
            let body = at + 10 + name;
            match id {
                1039 => psd.head.profile = take(file, body, len)?,
                1058 => psd.head.exif = Some(body),
                1060 => psd.head.xmp = Some(take(file, body, len)?),
                1057 if len > 4 && take(file, body + 4, 1)? == [0] => {
                    return Err("it was saved without \"Maximize Compatibility\", so only Photoshop can show it".into());
                }
                _ => {}
            }
            at = body + len.next_multiple_of(2);
        }
        let layers = if is_large {
            let b = take(file, end, 8)?;
            8 + ((be32(&b) as u64) << 32 | be32(&b[4..]) as u64)
        } else {
            4 + be32(&take(file, end, 4)?) as u64
        };
        let at = end.checked_add(layers).ok_or("the file is damaged")?;
        psd.is_packed = match be16(&take(file, at, 2)?) {
            0 => false,
            1 => true,
            _ => return Err("PSD files with this compression can't be opened".into()),
        };
        psd.start = at + 2;
        Ok(psd)
    }

    fn rows(&self, file: &mut dyn File, sink: &mut Sink) -> Result<()> {
        let (w, h) = (sink.width, sink.height);
        let size = self.head.bits as usize / 8;
        let row_bytes = w * size;
        // where each row of each channel is
        let mut ends: Vec<u64> = Vec::new();
        if self.is_packed {
            let each = if self.is_large { 4 } else { 2 };
            let table = take(file, self.start, (self.channels * h * each) as u64)?;
            let mut at = self.start + table.len() as u64;
            ends.push(at);
            ends.extend(table.chunks_exact(each).map(|b| {
                at += if self.is_large { be32(b) } else { be16(b) } as u64;
                at
            }));
        }
        let colors = if self.is_gray { 1 } else { 3 };
        let mut rgb = vec![0u16; w * 3];
        for y in 0..h {
            if !sink.wants(y) {
                continue;
            }
            for c in 0..colors {
                let row = c * h + y;
                let bytes = if self.is_packed {
                    let packed = take(file, ends[row], ends[row + 1] - ends[row])?;
                    unpack_bits(&packed[..], row_bytes)?
                } else {
                    take(file, self.start + (row * row_bytes) as u64, row_bytes as u64)?
                };
                if bytes.len() < row_bytes {
                    return Err("the file is damaged".into());
                }
                for (out, b) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(bytes.chunks_exact(size)) {
                    let value = if size == 2 { be16(b) as u16 } else { b[0] as u16 * 257 };
                    if self.is_gray { *out = [value; 3] } else { out[c] = value }
                }
            }
            sink.add(y, &rgb)?;
        }
        Ok(())
    }
}

// ---- WebP

unsafe extern "C" {
    fn WebPGetInfo(data: *const u8, size: usize, width: *mut i32, height: *mut i32) -> i32;
    fn WebPDecodeRGBInto(data: *const u8, size: usize, out: *mut u8, out_size: usize, row: i32) -> *mut u8;
    fn WebPDecodeRGBAInto(data: *const u8, size: usize, out: *mut u8, out_size: usize, row: i32) -> *mut u8;
}

fn webp_head(file: &mut dyn File) -> Result<Head> {
    let start = take(file, 0, 30)?;
    if !start.starts_with(b"RIFF") || &start[8..12] != b"WEBP" {
        return Err("it is not a WebP file".into());
    }
    let mut head = Head { bits: 8, ..Head::default() };
    let mut at = 12;
    while let Ok(part) = take(file, at, 8) {
        let (len, body) = (le32(&part[4..]) as u64, at + 8);
        match &part[..4] {
            b"VP8 " | b"VP8L" if head.width == 0 => {
                // the size, as the kind of file without a longer header has it
                let b = take(file, body, len.min(32))?;
                let b14 = |v: u32| v & 0x3fff;
                (head.width, head.height) = match (&part[..4], b.len()) {
                    (b"VP8 ", 10..) => (b14(le32(&b[6..])), b14(le32(&b[6..]) >> 16)),
                    (_, 5..) => (b14(le32(&b[1..])) + 1, b14(le32(&b[1..]) >> 14) + 1),
                    _ => return Err("the file is damaged".into()),
                };
            }
            b"ANMF" => return Err("animated WebP files can't be opened".into()),
            b"ICCP" => head.profile = take(file, body, len)?,
            b"XMP " => head.xmp = Some(take(file, body, len)?),
            // some programs put the name in front that JPEGs have there
            b"EXIF" if len > 6 => {
                let is_named = take(file, body, 6)? == b"Exif\0\0";
                head.exif = Some(if is_named { body + 6 } else { body });
            }
            _ => {}
        }
        at = body + len.next_multiple_of(2);
    }
    Ok(head)
}

fn webp_rows(file: &mut dyn File, sink: &mut Sink) -> Result<()> {
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(io)?;
    let (mut w, mut h) = (0, 0);
    // SAFETY: the pointers and lengths belong together
    let good = unsafe { WebPGetInfo(bytes.as_ptr(), bytes.len(), &mut w, &mut h) } != 0;
    if !good || (w as usize, h as usize) != (sink.width, sink.height) {
        return Err("the file is damaged".into());
    }
    let has_alpha = &bytes[12..16] == b"VP8X" && bytes[20] & 0x10 != 0
        || &bytes[12..16] == b"VP8L" && bytes.get(24).is_some_and(|b| b & 0x10 != 0);
    let channels = if has_alpha { 4 } else { 3 };
    let row = sink.width * channels;
    let mut out = vec![0u8; row * sink.height];
    let decode = if has_alpha { WebPDecodeRGBAInto } else { WebPDecodeRGBInto };
    // SAFETY: `out` has room for all rows
    let made = unsafe { decode(bytes.as_ptr(), bytes.len(), out.as_mut_ptr(), out.len(), row as i32) };
    if made.is_null() {
        return Err("the file is damaged".into());
    }
    drop(bytes);
    let mut rgb = vec![0u16; sink.width * 3];
    for y in 0..sink.height {
        if !sink.wants(y) {
            continue;
        }
        let pixels = out[y * row..(y + 1) * row].chunks_exact(channels);
        for (to, px) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
            let part = if has_alpha { px[3] as u32 } else { 255 };
            *to = [px[0], px[1], px[2]].map(|v| ((v as u32 * part + 255 * (255 - part)) * 257 / 255) as u16);
        }
        sink.add(y, &rgb)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::{Format, LOSSLESS, Look};
    use crate::write;

    const SIZE: (usize, usize) = (130, 150);

    fn sample() -> Picture16 {
        let (width, height) = SIZE;
        let at = |x: usize, y: usize| [x * 500, y * 430, (x * y * 7) % 65536].map(|v| v as u16);
        let data = (0..height).flat_map(|y| (0..width).flat_map(move |x| at(x, y))).collect();
        Picture16 { width, height, data }
    }

    fn near(a: &Picture16, b: &Picture16, most: u16) {
        assert_eq!((a.width, a.height), (b.width, b.height));
        let worst = a.data.iter().zip(&b.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= most, "{worst}");
    }

    #[test]
    fn what_nipp_writes_can_be_opened() {
        for (format, form) in
            [(Format::Tiff, Form::Tiff), (Format::Png, Form::Png), (Format::Psd, Form::Psd), (Format::WebP, Form::WebP)]
        {
            for deep in [true, false] {
                let mut look = Look { format, space: Space::ProPhoto, ..Look::default() };
                look.tuning.webp_quality = LOSSLESS;
                look.set_deep(deep);
                let deep = deep && form != Form::WebP;
                let mut data = crate::metadata::Data::default();
                data.xmp = Some(b"<x:xmpmeta/>".to_vec());
                let file = write::encode(&sample(), &look, Some(&data), 2).unwrap();
                let (back, colors) = whole(&file, form, 1, 2).unwrap();
                near(&back, &sample(), if deep { 0 } else { 129 });
                assert_eq!(colors, Source::Known(look.used_space()), "{format:?}");
                let head = head(&mut std::io::Cursor::new(&file), form).unwrap();
                assert_eq!(head.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]), "{format:?}");
                assert_eq!(head.bits, if deep { 16 } else { 8 });
                let at = head.exif.unwrap() as usize;
                assert!(file[at..].starts_with(b"II*\0"), "{format:?}");
                // no byte that is missing or wrong may do more than fail
                for cut in (0..file.len()).step_by(97) {
                    let _ = whole(&file[..cut], form, 1, 1);
                    let mut bad = file.clone();
                    bad[cut] ^= 0x55;
                    let _ = whole(&bad, form, 1, 2);
                }
            }
        }
    }

    #[test]
    fn smaller_pictures_are_the_middle_of_their_blocks() {
        let look = Look { format: Format::Tiff, ..Look::default() };
        let file = write::encode(&sample(), &look, None, 1).unwrap();
        let mut file = std::io::Cursor::new(&file);
        let (small, _) = read(&mut file, Form::Tiff, |_| 10, 1, &AtomicBool::new(false)).unwrap();
        assert_eq!((small.width, small.height), (13, 15));
        // red grows by 500 each pixel, green by 430 each row
        assert_eq!(small.data[3], 14 * 500 + 250);
        assert!(small.data[13 * 3 + 1].abs_diff(14 * 430 + 215) <= 430);
        let stopped = AtomicBool::new(true);
        assert!(read(&mut file, Form::Tiff, |_| 1, 1, &stopped).is_err());
    }

    /// Opens files made by other programs, and writes them as plain ones to
    /// compare. Run by hand: NIPP_IN is their folder, NIPP_OUT another one.
    #[test]
    #[ignore]
    fn files_from_elsewhere() {
        let out = std::path::PathBuf::from(std::env::var("NIPP_OUT").unwrap());
        for entry in std::fs::read_dir(std::env::var("NIPP_IN").unwrap()).unwrap().flatten() {
            let path = entry.path();
            let Some(form) = Form::of(&path).filter(|f| f.is_finished()) else { continue };
            let t = std::time::Instant::now();
            let name = entry.file_name().to_string_lossy().into_owned();
            let small = picture(&path, form, 1, 160, 1, &AtomicBool::new(false)).map(|p| p.dimensions());
            let (first, t) = (t.elapsed(), std::time::Instant::now());
            match whole(&std::fs::read(&path).unwrap(), form, 1, 4) {
                Ok((p, colors)) => {
                    let known = if let Source::Known(space) = colors { space.name() } else { "other" };
                    println!("{name}: {small:?} {first:.0?}, {}x{} {:.0?} {known}", p.width, p.height, t.elapsed());
                    let mut ppm = format!("P6 {} {} 65535\n", p.width, p.height).into_bytes();
                    ppm.extend(p.data.iter().flat_map(|v| v.to_be_bytes()));
                    std::fs::write(out.join(format!("{name}.ppm")), ppm).unwrap();
                }
                Err(why) => println!("{name}: {why}"),
            }
        }
    }

    /// The packing TIFF writers use, to test unpacking it.
    fn pack_lzw(plain: &[u8]) -> Vec<u8> {
        let (mut out, mut bits, mut held) = (Vec::new(), 0u64, 0);
        let mut put = |code: usize, width: u32| {
            bits = bits << width | code as u64;
            held += width;
            while held >= 8 {
                held -= 8;
                out.push((bits >> held) as u8);
                bits &= (1 << held) - 1;
            }
        };
        let width = |next: usize| if next < 512 { 9 } else if next < 1024 { 10 } else if next < 2048 { 11 } else { 12 };
        let mut codes = std::collections::HashMap::new();
        put(256, 9);
        let mut now: Vec<u8> = Vec::new();
        let code_of = |codes: &std::collections::HashMap<Vec<u8>, usize>, s: &[u8]| {
            if s.len() == 1 { s[0] as usize } else { codes[s] }
        };
        for b in plain {
            let mut longer = now.clone();
            longer.push(*b);
            if longer.len() == 1 || codes.contains_key(&longer) {
                now = longer;
                continue;
            }
            let next = 258 + codes.len();
            put(code_of(&codes, &now), width(next));
            codes.insert(longer, next);
            if next == 4093 {
                put(256, 12);
                codes.clear();
            }
            now = vec![*b];
        }
        let next = 258 + codes.len();
        put(code_of(&codes, &now), width(next));
        put(257, width(next + 1));
        put(0, 7);
        out
    }

    #[test]
    fn packed_rows_come_back() {
        let plain: Vec<u8> = (0..60_000u32).map(|i| ((i / 7) * (i % 13) % 251) as u8).chain([9; 3000]).collect();
        assert_eq!(unpack_lzw(&pack_lzw(&plain)[..], plain.len()).unwrap(), plain);
        let packed = [2, 1, 2, 3, 253, 7, 128, 0, 5];
        assert_eq!(unpack_bits(&packed[..], 100).unwrap(), [1, 2, 3, 7, 7, 7, 7, 5]);
    }
}
