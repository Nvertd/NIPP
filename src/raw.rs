//! Develops RAW photos with LibRaw, which is built in (libraries/native).
//!
//! The rules come from the first version of the converter: always AHD, 16 bits,
//! no automatic brightening, and either LibRaw's own automatic white balance,
//! the camera's, or factors set by hand.

use std::ffi::{CStr, c_char, c_void};
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, OnceLock};

use crate::color::Space;

/// Runs LibRaw's loops on several threads.
type Run = extern "C" fn(*mut c_void, i32, extern "C" fn(*mut c_void, i32), *mut c_void);

#[repr(C)]
struct Info {
    width: i32,
    height: i32,
    flip: i32,
    left: i32,
    top: i32,
    pitch: i32,
    raw_height: i32,
    filters: u32,
    colors: i32,
    plain: i32,
    fixed_maximum: i32,
    maximum: u32,
    black: [u32; 4],
    maximum_threshold: f32,
    camera_balance: [f32; 4],
    daylight_balance: [f32; 4],
    matrix: [[f32; 4]; 3],
    raw: *const u16,
}

unsafe extern "C" {
    fn nipp_raw_open(bytes: *const u8, length: usize, error: *mut i32) -> *mut c_void;
    fn nipp_raw_close(photo: *mut c_void);
    fn nipp_raw_error(code: i32) -> *const c_char;
    fn nipp_raw_info(photo: *mut c_void, out: *mut Info);
    fn nipp_raw_develop(
        photo: *mut c_void,
        balance: i32,
        factors: *const f32,
        space: i32,
        half: i32,
        run: Run,
        context: *mut c_void,
        pixels: *mut *const u16,
        width: *mut i32,
        height: *mut i32,
    ) -> i32;
}

/// White balance of a RAW photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Balance {
    /// LibRaw's own automatic one.
    Auto,
    Camera,
    /// How much red, green and blue are raised or lowered against daylight.
    Manual([f32; 3]),
}

/// 16 bits for red, green and blue, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture16 {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u16>,
}

/// Calls `work` for each number below `count` on up to `threads` threads.
pub fn share(count: usize, threads: usize, work: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let run = || {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= count {
                return;
            }
            work(i);
        }
    };
    if threads <= 1 || count <= 1 {
        return run();
    }
    std::thread::scope(|scope| {
        for _ in 1..threads.min(count) {
            scope.spawn(run);
        }
        run();
    });
}

/// `share` for the rows of a picture, some at a time. `work` gets the number
/// of the first row and the rows.
pub fn share_rows<T: Send>(data: &mut [T], row: usize, threads: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    const ROWS: usize = 32;
    let parts: Vec<std::sync::Mutex<&mut [T]>> =
        data.chunks_mut((row * ROWS).max(1)).map(std::sync::Mutex::new).collect();
    share(parts.len(), threads, |i| {
        let mut part = parts[i].lock().unwrap_or_else(|e| e.into_inner());
        work(i * ROWS, &mut part);
    });
}

extern "C" fn run(context: *mut c_void, count: i32, body: extern "C" fn(*mut c_void, i32), data: *mut c_void) {
    struct Data(*mut c_void);
    // SAFETY: the loops only write to the rows of their own number.
    unsafe impl Sync for Data {}
    impl Data {
        fn get(&self) -> *mut c_void {
            self.0
        }
    }
    let data = Data(data);
    share(count.max(0) as usize, context as usize, |i| body(data.get(), i as i32));
}

fn error(code: i32) -> String {
    // SAFETY: LibRaw gives a fixed text for every number.
    let text = unsafe {
        let text = nipp_raw_error(code);
        if text.is_null() { String::new() } else { CStr::from_ptr(text).to_string_lossy().into_owned() }
    };
    match code {
        -100007 => "there is not enough memory to develop it".into(),
        _ => format!("LibRaw can't develop it ({text})"),
    }
}

/// An opened RAW file.
pub struct Raw<'a> {
    photo: *mut c_void,
    info: Info,
    /// LibRaw reads from the file's bytes until it is closed.
    bytes: PhantomData<&'a [u8]>,
}

impl Drop for Raw<'_> {
    fn drop(&mut self) {
        // SAFETY: opened by `open` and closed once.
        unsafe { nipp_raw_close(self.photo) };
    }
}

/// The colors at the four places of a sensor cell, 0 1 / 2 3.
struct Cell {
    /// 0 red, 1 green, 2 blue, 3 the other green.
    color: [usize; 4],
    black: [i32; 4],
}

impl<'a> Raw<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Raw<'a>, String> {
        let mut code = 0;
        // SAFETY: the bytes outlive the photo, `info` is filled by the call.
        unsafe {
            let photo = nipp_raw_open(bytes.as_ptr(), bytes.len(), &mut code);
            if photo.is_null() {
                return Err(error(code));
            }
            let mut info = std::mem::MaybeUninit::zeroed();
            nipp_raw_info(photo, info.as_mut_ptr());
            Ok(Raw { photo, info: info.assume_init(), bytes: PhantomData })
        }
    }

    /// The factors against daylight that `balance` comes to for this photo.
    pub fn factors(&self, balance: Balance) -> Option<[f32; 3]> {
        let day = self.info.daylight_balance;
        let used = match balance {
            Balance::Manual(f) => return Some(f),
            Balance::Camera => self.info.camera_balance.map(f64::from),
            Balance::Auto => {
                let cell = self.cell()?;
                let blocks = self.measure(&cell);
                self.automatic(&cell, &blocks, self.range(&cell, &blocks))
            }
        };
        if used[..3].iter().any(|v| *v <= 0.0) || day[..3].iter().any(|v| *v <= 0.0) {
            return None;
        }
        let f: [f64; 3] = std::array::from_fn(|c| used[c] / used[1] / (day[c] as f64 / day[1] as f64));
        // only their ratio matters, so green stays at 1 when the others fit then
        let (least, most) = (f.iter().copied().fold(f64::MAX, f64::min), f.iter().copied().fold(0.0, f64::max));
        let shift = if least < 0.25 || most > 4.0 { 1.0 / (least * most).sqrt() } else { 1.0 };
        Some(f.map(|v| (v * shift).clamp(0.25, 4.0) as f32))
    }

    fn balance(&self, balance: Balance) -> (i32, [f32; 4]) {
        match balance {
            Balance::Camera => (0, [0.0; 4]),
            Balance::Auto => (1, [0.0; 4]),
            Balance::Manual(f) => {
                let day = self.info.daylight_balance;
                let day = if day[..3].iter().all(|v| *v > 0.0) { day } else { [1.0; 4] };
                (2, std::array::from_fn(|c| day[if c == 3 { 1 } else { c }] * f[if c == 3 { 1 } else { c }]))
            }
        }
    }

    /// The whole photo, demosaiced with AHD, upright, in `space` and with its
    /// curve.
    pub fn develop(self, balance: Balance, space: Space, threads: usize) -> Result<Picture16, String> {
        let (mode, factors) = self.balance(balance);
        let (mut pixels, mut width, mut height) = (std::ptr::null(), 0, 0);
        // SAFETY: the picture stays until `self` is dropped, below.
        let linear: &[[u16; 4]] = unsafe {
            let code = nipp_raw_develop(
                self.photo,
                mode,
                factors.as_ptr(),
                space.libraw(),
                0,
                run,
                threads.max(1) as *mut c_void,
                &mut pixels,
                &mut width,
                &mut height,
            );
            if code != 0 {
                return Err(error(code));
            }
            std::slice::from_raw_parts(pixels.cast(), width as usize * height as usize)
        };
        let (w, h) = (width as usize, height as usize);
        let curve = space.raw_curve();
        let turn = Turn::new(w, h, self.info.flip);
        let mut data = vec![0u16; w * h * 3];
        share_rows(&mut data, turn.width * 3, threads, |first, rows| {
            for (i, row) in rows.chunks_exact_mut(turn.width * 3).enumerate() {
                let mut from = turn.start(first + i);
                for out in row.as_chunks_mut::<3>().0 {
                    let px = &linear[from as usize];
                    for c in 0..3 {
                        out[c] = curve[px[c] as usize];
                    }
                    from += turn.step;
                }
            }
        });
        Ok(Picture16 { width: turn.width, height: turn.height, data })
    }

    /// A quarter of the pixels, for the screen: the same arithmetic as
    /// LibRaw's half size, on several cores. Upright, sRGB.
    pub fn preview(self, balance: Balance, threads: usize) -> Result<Picture16, String> {
        if let Some(cell) = self.cell()
            && let Some(picture) = self.quick(&cell, balance, threads)
        {
            return Ok(picture);
        }
        let full = self.develop(balance, Space::Srgb, threads)?;
        let (w, h) = (full.width / 2, full.height / 2);
        let mut data = vec![0u16; w * h * 3];
        share_rows(&mut data, w * 3, threads, |first, rows| {
            for (i, row) in rows.chunks_exact_mut(w * 3).enumerate() {
                let at = (first + i) * 2 * full.width * 3;
                for (x, out) in row.iter_mut().enumerate() {
                    let a = at + x / 3 * 6 + x % 3;
                    let b = a + full.width * 3;
                    let sum: u32 = [a, a + 3, b, b + 3].iter().map(|p| full.data[*p] as u32).sum();
                    *out = (sum / 4) as u16;
                }
            }
        });
        Ok(Picture16 { width: w, height: h, data })
    }

    /// The same as `preview`, for cameras that allow it, and can be asked for
    /// again with another white balance.
    pub fn quick_preview(&self, balance: Balance, threads: usize) -> Option<Picture16> {
        self.quick(&self.cell()?, balance, threads)
    }

    // ---- the quick preview

    fn cell(&self) -> Option<Cell> {
        let i = &self.info;
        let (w, h, left, top) = (i.width as usize, i.height as usize, i.left as usize, i.top as usize);
        let inside = left + w <= i.pitch as usize && top + h <= i.raw_height as usize;
        if i.plain == 0 || !inside || w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
            return None;
        }
        let at = |row: usize, col: usize| (i.filters >> (((row << 1 & 14) + (col & 1)) << 1) & 3) as usize;
        let color = [at(0, 0), at(0, 1), at(1, 0), at(1, 1)];
        let repeats = (2..8).all(|row| (0..2).all(|col| at(row, col) == color[row % 2 * 2 + col]));
        let mut sorted = color;
        sorted.sort();
        (repeats && sorted == [0, 1, 2, 3]).then_some(Cell { color, black: i.black.map(|b| b as i32) })
    }

    fn row(&self, y: usize, columns: Range<usize>) -> &[u16] {
        let i = &self.info;
        let pitch = i.pitch as usize;
        // SAFETY: LibRaw keeps raw_height rows of pitch values.
        let raw = unsafe { std::slice::from_raw_parts(i.raw, pitch * i.raw_height as usize) };
        let start = (i.top as usize + y) * pitch + i.left as usize;
        &raw[start + columns.start..start + columns.end]
    }

    /// The brightest value and the sums of each color for squares of 8 pixels,
    /// on which LibRaw measures the white balance.
    fn measure(&self, cell: &Cell) -> Vec<Block> {
        let (w, h) = (self.info.width as usize, self.info.height as usize);
        let per_row = w.div_ceil(BLOCK);
        let mut blocks = vec![Block::default(); per_row * h.div_ceil(BLOCK)];
        let this = Shared(self);
        share_rows(&mut blocks, per_row, crate::picture::threads(), |first, rows| {
            for (i, row) in rows.chunks_exact_mut(per_row).enumerate() {
                for y in (first + i) * BLOCK..((first + i + 1) * BLOCK).min(h) {
                    let black = &cell.black[y % 2 * 2..][..2];
                    for (block, values) in row.iter_mut().zip(this.get().row(y, 0..w).chunks(BLOCK)) {
                        for pair in values.as_chunks::<2>().0 {
                            for col in 0..2 {
                                let value = (pair[col] as i32 - black[col]).max(0);
                                block.brightest = block.brightest.max(value);
                                block.sums[y % 2 * 2 + col] += value as u32;
                            }
                        }
                    }
                }
            }
        });
        blocks
    }

    /// The value that counts as white.
    fn range(&self, cell: &Cell, blocks: &[Block]) -> i32 {
        let maximum = self.info.maximum as i32 - cell.black.iter().min().copied().unwrap_or(0);
        let brightest = blocks.iter().map(|b| b.brightest).max().unwrap_or(0);
        let near = brightest as f32 > maximum as f32 * self.info.maximum_threshold;
        if self.info.fixed_maximum == 0 && brightest > 0 && brightest < maximum && near { brightest } else { maximum }
    }

    /// Evens out the average of each color, without overexposed parts.
    fn automatic(&self, cell: &Cell, blocks: &[Block], maximum: i32) -> [f64; 4] {
        let (w, h) = (self.info.width as usize, self.info.height as usize);
        let per_row = w.div_ceil(BLOCK);
        let (mut sums, mut counts) = ([0.0; 4], [0.0; 4]);
        for (i, block) in blocks.iter().enumerate() {
            if block.brightest > maximum - 25 {
                continue;
            }
            let pixels = BLOCK.min(h - i / per_row * BLOCK) * BLOCK.min(w - i % per_row * BLOCK);
            for (place, color) in cell.color.into_iter().enumerate() {
                sums[color] += block.sums[place] as f64;
                counts[color] += (pixels / 4) as f64;
            }
        }
        std::array::from_fn(|c| if sums[c] > 0.0 { counts[c] / sums[c] } else { 0.0 })
    }

    fn quick(&self, cell: &Cell, balance: Balance, threads: usize) -> Option<Picture16> {
        let blocks = self.measure(cell);
        let maximum = self.range(cell, &blocks);
        let mut used = match balance {
            Balance::Auto => self.automatic(cell, &blocks, maximum),
            Balance::Camera => self.info.camera_balance.map(f64::from),
            Balance::Manual(_) => self.balance(balance).1.map(f64::from),
        };
        if used[1] == 0.0 {
            used[1] = 1.0;
        }
        if used[3] == 0.0 {
            used[3] = used[1];
        }
        let smallest = used.iter().copied().fold(f64::MAX, f64::min);
        if maximum <= 0 || smallest <= 0.00001 {
            return None;
        }
        let scale = cell.color.map(|c| (used[c] / smallest * 65535.0 / maximum as f64) as f32);
        let (w, h) = (self.info.width as usize / 2, self.info.height as usize / 2);
        let curve = Space::Srgb.raw_curve();
        let matrix = &self.info.matrix;
        let turn = Turn::new(w, h, self.info.flip);
        let this = Shared(self);
        let mut data = vec![0u16; w * h * 3];
        share_rows(&mut data, turn.width * 3, threads, |first, rows| {
            for (i, row) in rows.chunks_exact_mut(turn.width * 3).enumerate() {
                let mut from = turn.start(first + i);
                for out in row.as_chunks_mut::<3>().0 {
                    let (y, x) = (from as usize / w * 2, from as usize % w * 2);
                    let (upper, lower) = (this.get().row(y, x..x + 2), this.get().row(y + 1, x..x + 2));
                    let cell_values = [upper[0], upper[1], lower[0], lower[1]];
                    let mut camera = [0i32; 4];
                    for p in 0..4 {
                        let value = (cell_values[p] as i32 - cell.black[p]).max(0) as f32 * scale[p];
                        camera[cell.color[p]] = (value as i32).min(65535);
                    }
                    let (r, g, b) = (camera[0] as f32, ((camera[1] + camera[3]) >> 1) as f32, camera[2] as f32);
                    for (out, m) in out.iter_mut().zip(matrix) {
                        *out = curve[((m[0] * r + m[1] * g + m[2] * b) as i32).clamp(0, 65535) as usize];
                    }
                    from += turn.step;
                }
            }
        });
        Some(Picture16 { width: turn.width, height: turn.height, data })
    }
}

/// LibRaw measures white balance on squares of this many pixels.
const BLOCK: usize = 8;

#[derive(Clone, Copy, Default)]
struct Block {
    brightest: i32,
    sums: [u32; 4], // for each place in a cell
}

/// Reading the sensor's values from several threads is fine.
struct Shared<'a, 'b>(&'a Raw<'b>);
// SAFETY: only `row` is used through it, which reads what nothing changes.
unsafe impl Sync for Shared<'_, '_> {}
impl<'a, 'b> Shared<'a, 'b> {
    fn get(&self) -> &'a Raw<'b> {
        self.0
    }
}

/// Which pixel of the stored picture each pixel of the upright one is.
struct Turn {
    width: usize,
    height: usize,
    first: i64,
    /// From one pixel to the one right of it.
    step: i64,
    row: i64,
}

impl Turn {
    /// `flip` as LibRaw has it: 1 mirrors left and right, 2 top and bottom, 4
    /// swaps rows and columns first.
    fn new(w: usize, h: usize, flip: i32) -> Turn {
        let at = |row: i64, col: i64| {
            let (mut row, mut col) = if flip & 4 != 0 { (col, row) } else { (row, col) };
            if flip & 2 != 0 {
                row = h as i64 - 1 - row;
            }
            if flip & 1 != 0 {
                col = w as i64 - 1 - col;
            }
            row * w as i64 + col
        };
        let first = at(0, 0);
        let (width, height) = if flip & 4 != 0 { (h, w) } else { (w, h) };
        Turn { width, height, first, step: at(0, 1) - first, row: at(1, 0) - first }
    }

    fn start(&self, y: usize) -> i64 {
        self.first + y as i64 * self.row
    }
}

/// LibRaw's usual curve: a power of 0.45 that starts with a straight part.
pub fn libraw_curve() -> &'static [u16] {
    static CURVE: LazyLock<Vec<u16>> = LazyLock::new(|| {
        const POWER: f64 = 0.45;
        const SLOPE: f64 = 4.5;
        // where the two parts meet, found by halving as LibRaw does
        let (mut low, mut high) = (0.0f64, 1.0f64);
        let mut end = 0.0f64;
        for _ in 0..48 {
            end = (low + high) / 2.0;
            if ((end / SLOPE).powf(-POWER) - 1.0) / POWER - 1.0 / end > -1.0 {
                high = end;
            } else {
                low = end;
            }
        }
        let offset = end * (1.0 / POWER - 1.0);
        (0..0x10000)
            .map(|i| {
                let x = i as f64 / 65536.0;
                let y = if x < end / SLOPE { x * SLOPE } else { x.powf(POWER) * (1.0 + offset) - offset };
                (65536.0 * y) as u16
            })
            .collect()
    });
    &CURVE
}

/// Megabytes of memory for one photo of this many pixels while it is
/// developed and written.
pub fn memory_mb(megapixels: f32) -> f32 {
    // LibRaw's four values a pixel, the sensor's own, the result, and the file
    megapixels * 17.0
}

/// How many photos to work on at once on this PC, for photos of this size.
pub fn suggested_at_once(megapixels: f32) -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    let cores = *CORES.get_or_init(|| std::thread::available_parallelism().map_or(2, |n| n.get()));
    let half = (cores / 2).max(1);
    let fits = crate::system::free_memory_mb().map_or(half, |mb| (mb * 0.7 / memory_mb(megapixels.max(24.0))) as usize);
    half.min(fits.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_finds_every_corner() {
        // 1 2 3 / 4 5 6 as it is stored
        let read = |flip: i32| {
            let t = Turn::new(3, 2, flip);
            let v: Vec<Vec<i64>> =
                (0..t.height).map(|y| (0..t.width).map(|x| t.start(y) + x as i64 * t.step + 1).collect()).collect();
            v
        };
        assert_eq!(read(0), [[1, 2, 3], [4, 5, 6]]);
        assert_eq!(read(3), [[6, 5, 4], [3, 2, 1]]);
        // turned right, and turned left
        assert_eq!(read(6), [[4, 1], [5, 2], [6, 3]]);
        assert_eq!(read(5), [[3, 6], [2, 5], [1, 4]]);
    }

    #[test]
    fn work_is_shared_without_gaps() {
        let mut rows = vec![0usize; 7 * 101];
        share_rows(&mut rows, 7, 4, |first, part| {
            for (i, row) in part.chunks_exact_mut(7).enumerate() {
                row.fill(first + i);
            }
        });
        assert!(rows.chunks(7).enumerate().all(|(y, row)| row.iter().all(|v| *v == y)));
    }

    #[test]
    fn damaged_files_are_refused() {
        assert!(Raw::open(b"not a photo at all").is_err());
        assert!(Raw::open(&[]).is_err());
    }
}

#[cfg(test)]
mod real {
    use super::*;

    /// Compares with files that another program made with LibRaw. Run by hand:
    /// NIPP_RAWS holds pairs of a RAW file and raw 16-bit values.
    #[test]
    #[ignore]
    fn same_as_libraw_itself() {
        for line in std::env::var("NIPP_RAWS").unwrap().split(';') {
            let p: Vec<&str> = line.split(',').collect();
            let bytes = std::fs::read(p[0]).unwrap();
            let balance = if p[2] == "cam" { Balance::Camera } else { Balance::Auto };
            let t = std::time::Instant::now();
            let raw = Raw::open(&bytes).unwrap();
            let opened = t.elapsed();
            println!("{} factors {:?} {:?}", p[0], raw.factors(Balance::Camera), raw.factors(Balance::Auto));
            let out = if p[3] == "half" {
                raw.preview(balance, 4).unwrap()
            } else {
                raw.develop(balance, Space::from_key(p[3]), 4).unwrap()
            };
            println!("{}x{} open {opened:?} all {:?}", out.width, out.height, t.elapsed());
            let want = std::fs::read(p[1]).unwrap();
            let want: Vec<u16> = want.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
            if want.len() != out.data.len() {
                println!("another size");
                continue;
            }
            let edge = |i: usize| {
                let (x, y) = (i / 3 % out.width, i / 3 / out.width);
                x < 8 || y < 8 || x + 8 >= out.width || y + 8 >= out.height
            };
            let inside = want.iter().zip(&out.data).enumerate().filter(|(i, _)| !edge(*i));
            let mut steps = [0usize; 6];
            inside.for_each(|(_, (a, b))| steps[(a.abs_diff(*b) as usize).max(1).ilog(4).min(5) as usize * (a != b) as usize] += 1);
            println!("away from the edges: {steps:?}");
            let off = want.iter().zip(&out.data).filter(|(a, b)| a != b).count();
            let most = want.iter().zip(&out.data).map(|(a, b)| a.abs_diff(*b)).max();
            println!("{off} of {} differ, at most {most:?}", want.len());
        }
    }
}
