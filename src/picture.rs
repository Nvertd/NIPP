//! Decoding and shrinking pictures.

use image::RgbImage;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// Copies smaller than this are not made by `Levels`.
const SMALLEST_LEVEL: u32 = 320;

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
}

pub fn decode_jpeg(bytes: &[u8]) -> Result<RgbImage, String> {
    let options =
        DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB).set_max_width(65535).set_max_height(65535);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let pixels = decoder.decode().map_err(|e| format!("the picture is damaged ({e:?})"))?;
    let (w, h) = decoder.dimensions().ok_or("the picture has no size")?;
    RgbImage::from_raw(w as u32, h as u32, pixels).ok_or_else(|| "the picture is incomplete".into())
}

/// Turns a picture upright. `orientation` is the EXIF number.
pub fn upright(img: RgbImage, orientation: u16) -> RgbImage {
    use image::imageops::{flip_horizontal, flip_vertical, rotate90, rotate180, rotate270};
    match orientation {
        2 => flip_horizontal(&img),
        3 => rotate180(&img),
        4 => flip_vertical(&img),
        5 => rotate90(&flip_vertical(&img)),
        6 => rotate90(&img),
        7 => rotate270(&flip_vertical(&img)),
        8 => rotate270(&img),
        _ => img,
    }
}

/// Splits rows of `width` pixels between threads. `work` gets the number of
/// the first row and the rows.
pub fn in_bands(pixels: &mut [u8], width: usize, work: impl Fn(usize, &mut [u8]) + Sync) {
    let row = width * 3;
    let rows = pixels.len() / row.max(1);
    let band = rows.div_ceil(threads()).max(1);
    std::thread::scope(|scope| {
        for (i, part) in pixels.chunks_mut((band * row).max(1)).enumerate() {
            let work = &work;
            scope.spawn(move || work(i * band, part));
        }
    });
}

/// Averages the pixels under each new pixel. `to` must not be larger.
pub fn shrink(img: &RgbImage, to: (u32, u32)) -> RgbImage {
    let from = img.dimensions();
    if from == to {
        return img.clone();
    }
    let (w, new_w) = (from.0 as usize, to.0 as usize);
    let edges = |from: u32, to: u32| -> Vec<usize> {
        (0..=to as usize).map(|i| (i * from as usize).div_ceil(to as usize)).collect()
    };
    let (cols, rows) = (edges(from.0, to.0), edges(from.1, to.1));
    let data = img.as_raw();
    let mut out = RgbImage::new(to.0, to.1);
    let work = |first: usize, part: &mut [u8]| {
        let mut sums = vec![0u32; new_w * 3];
        for (i, out) in part.chunks_exact_mut(new_w * 3).enumerate() {
            let y = first + i;
            sums.fill(0);
            for sy in rows[y]..rows[y + 1] {
                let src = &data[sy * w * 3..(sy + 1) * w * 3];
                for (sum, col) in sums.chunks_exact_mut(3).zip(cols.windows(2)) {
                    for px in src[col[0] * 3..col[1] * 3].chunks_exact(3) {
                        sum[0] += px[0] as u32;
                        sum[1] += px[1] as u32;
                        sum[2] += px[2] as u32;
                    }
                }
            }
            let n_rows = rows[y + 1] - rows[y];
            for ((out, sum), col) in out.chunks_exact_mut(3).zip(sums.chunks_exact(3)).zip(cols.windows(2)) {
                let n = (n_rows * (col[1] - col[0])) as u32;
                for c in 0..3 {
                    out[c] = ((sum[c] + n / 2) / n) as u8;
                }
            }
        }
    };
    // small pictures are not worth starting threads for
    if from.0 as u64 * from.1 as u64 > 4_000_000 {
        in_bands(&mut out, new_w, work);
    } else {
        work(0, &mut out);
    }
    out
}

/// The size of a picture shrunk to fit a square with sides `edge`.
pub fn size_within((w, h): (u32, u32), edge: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= edge {
        return (w, h);
    }
    let scale = |v: u32| ((v as f64 * edge as f64 / long as f64).round() as u32).max(1);
    (scale(w), scale(h))
}

pub fn fit_within(img: &RgbImage, edge: u32) -> RgbImage {
    shrink(img, size_within(img.dimensions(), edge))
}

/// A picture and successively halved copies, largest first. Graphics cards
/// skip pixels when they shrink a picture by more than half, so the copy
/// closest to the size on screen is drawn.
#[derive(Default)]
pub struct Levels(pub Vec<RgbImage>);

impl Levels {
    pub fn new(largest: RgbImage) -> Levels {
        let mut levels = vec![largest];
        loop {
            let last = &levels[levels.len() - 1];
            let (w, h) = (last.width() / 2, last.height() / 2);
            if w.max(h) < SMALLEST_LEVEL || w.min(h) == 0 {
                return Levels(levels);
            }
            let half = shrink(last, (w, h));
            levels.push(half);
        }
    }

    /// The smallest copy that is at least `width` pixels wide, else the largest.
    pub fn pick(&self, width: f32) -> usize {
        self.0.iter().take_while(|l| l.width() as f32 >= width).count().saturating_sub(1)
    }

    pub fn largest(&self) -> (u32, u32) {
        self.0.first().map_or((0, 0), |l| l.dimensions())
    }

    pub fn bytes(&self) -> usize {
        self.0.iter().map(|l| l.as_raw().len()).sum()
    }
}

pub fn to_texture(img: &RgbImage) -> egui::ColorImage {
    egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn shrinking_averages_every_pixel_once() {
        let strip = |v: &[u8]| RgbImage::from_fn(v.len() as u32, 1, |x, _| Rgb([v[x as usize]; 3]));
        let red = |img: RgbImage| img.pixels().map(|p| p.0[0]).collect::<Vec<u8>>();
        assert_eq!(red(shrink(&strip(&[10, 20, 30, 50]), (2, 1))), [15, 40]);
        assert_eq!(red(shrink(&strip(&[10, 20, 30]), (2, 1))), [15, 30]);
    }

    #[test]
    fn thumbnails_keep_their_shape() {
        assert_eq!(size_within((1616, 1080), 480), (480, 321));
        assert_eq!(size_within((1080, 1616), 480), (321, 480));
        assert_eq!(size_within((60, 40), 480), (60, 40));
    }

    #[test]
    fn all_orientations_end_upright() {
        // the picture as it should be: 1 2 / 3 4 / 5 6
        let right = RgbImage::from_fn(2, 3, |x, y| Rgb([(y * 2 + x + 1) as u8; 3]));
        // where each orientation stores the top left, following the EXIF standard
        let stored = |o: u16| {
            let (w, h) = if o > 4 { (3, 2) } else { (2, 3) };
            RgbImage::from_fn(w, h, |x, y| {
                let (r, b) = (w - 1 - x, h - 1 - y);
                let (sx, sy) = match o {
                    1 => (x, y),
                    2 => (r, y),
                    3 => (r, b),
                    4 => (x, b),
                    5 => (y, x),
                    6 => (b, x),
                    7 => (b, r),
                    _ => (y, r),
                };
                *right.get_pixel(sx, sy)
            })
        };
        for o in 1..=8 {
            assert_eq!(upright(stored(o), o), right, "orientation {o}");
        }
    }
}
