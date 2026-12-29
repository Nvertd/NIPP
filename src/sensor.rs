//! The full-size view of raws that hold only a small preview, such as those
//! of the A7R II.
//!
//! It is for checking focus, not for export: a quick demosaic (Malvar, He and
//! Cutler's) whose colors are then matched to the camera's own preview, so
//! that magnifying does not change how the photo looks.

use image::RgbImage;

use crate::exif::Sensor;
use crate::picture;

const UNCOMPRESSED: u16 = 1;
const SONY_COMPRESSED: u16 = 32767;

pub fn can_decode(s: &Sensor) -> bool {
    let pixels = s.width as u64 * s.height as u64;
    let size = match s.compression {
        UNCOMPRESSED => pixels * 2,
        SONY_COMPRESSED => pixels,
        _ => return false,
    };
    s.len == size && s.width.is_multiple_of(32) && s.crop[2] > 64 && s.crop[3] > 64
}

/// `data` is the sensor data as it is in the file, `preview` the camera's
/// picture before it is turned upright.
pub fn decode(s: &Sensor, data: &[u8], preview: &RgbImage) -> Option<RgbImage> {
    if !can_decode(s) || data.len() as u64 != s.len {
        return None;
    }
    let mut raw = unpack(s, data);
    let small = preview_size_cells(s, preview);
    let look = Look::learn(s, &raw, &picture::shrink(preview, small));
    look.balance(s, &mut raw);
    Some(render(s, &raw, &look))
}

/// Sensor values, 14 bits, row by row.
fn unpack(s: &Sensor, data: &[u8]) -> Vec<u16> {
    let (w, h) = (s.width as usize, s.height as usize);
    let mut out = vec![0u16; w * h];
    let curve = curve(&s.curve);
    let band = h.div_ceil(picture::threads()).max(1);
    let bytes = if s.compression == UNCOMPRESSED { 2 } else { 1 };
    std::thread::scope(|scope| {
        for (out, data) in out.chunks_mut(band * w).zip(data.chunks(band * w * bytes)) {
            let curve = &curve;
            scope.spawn(move || {
                if bytes == 2 {
                    for (out, b) in out.iter_mut().zip(data.chunks_exact(2)) {
                        *out = u16::from_le_bytes([b[0], b[1]]);
                    }
                    return;
                }
                for (out, data) in out.chunks_exact_mut(w).zip(data.chunks_exact(w)) {
                    // two blocks cover 32 pixels, the even ones and the odd ones
                    for (i, block) in data.as_chunks::<16>().0.iter().enumerate() {
                        let first = i / 2 * 32 + i % 2;
                        for (j, value) in unpack_block(block).into_iter().enumerate() {
                            out[first + j * 2] = curve[value as usize * 2];
                        }
                    }
                }
            });
        }
    });
    out
}

/// Sixteen values of 11 bits: the largest, the smallest, where they are, and
/// how far the others are above the smallest.
fn unpack_block(b: &[u8; 16]) -> [u16; 16] {
    let bits = u128::from_le_bytes(*b);
    let part = |at: u32, count: u32| (bits >> at) as u16 & ((1 << count) - 1);
    let (max, min) = (part(0, 11), part(11, 11));
    let (at_max, at_min) = (part(22, 4) as usize, part(26, 4) as usize);
    let shift = (0..4).find(|s| 0x80 << s > max as i32 - min as i32).unwrap_or(4);
    let mut at = 30;
    std::array::from_fn(|i| {
        if i == at_max {
            max
        } else if i == at_min {
            min
        } else {
            let value = (part(at.min(121), 7) << shift) + min;
            at += 7;
            value.min(0x7ff)
        }
    })
}

/// Compressed files store bright values in larger steps.
fn curve(points: &[u16; 4]) -> Vec<u16> {
    let mut ends = [0usize, 0, 0, 0, 0, 4095];
    for (end, point) in ends[1..].iter_mut().zip(points) {
        *end = (*point >> 2 & 0xfff) as usize;
    }
    let mut curve = vec![0u16; 4096];
    for (i, part) in ends.windows(2).enumerate() {
        for j in part[0] + 1..=part[1] {
            curve[j] = curve[j - 1].saturating_add(1 << i);
        }
    }
    curve
}

/// How many cells of two by two pixels are averaged for comparing colors.
const COMPARE_EDGE: u32 = 200;

fn preview_size_cells(s: &Sensor, preview: &RgbImage) -> (u32, u32) {
    let (w, h) = picture::size_within((s.crop[2], s.crop[3]), COMPARE_EDGE);
    (w.min(preview.width()), h.min(preview.height()))
}

/// Terms for a color: three powers of each channel, and 1.
const TERMS: usize = 10;
const TABLE_BITS: u32 = 14;
const FIXED: f64 = 64.0;

/// Turns sensor values into the camera's colors.
struct Look {
    /// Evens out the channels, which the demosaic relies on.
    gains: [f32; 3],
    weights: [[f64; 3]; TERMS],
}

fn powers(linear: f64) -> [f64; 3] {
    let x = linear.clamp(0.0, 1.0).powf(1.0 / 2.2);
    [x, x * x, x * x * x]
}

impl Look {
    fn learn(s: &Sensor, raw: &[u16], camera: &RgbImage) -> Look {
        let (w, h) = camera.dimensions();
        let range = (s.white as f64 - s.black as f64).max(1.0);
        let [left, top, crop_w, crop_h] = s.crop.map(|v| v as usize);
        let stride = s.width as usize;

        // the average of each channel under each pixel of the small picture
        let mut colors = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let cells = |i: usize, n: u32, size: usize| {
                    (i * size / n as usize / 2, ((i + 1) * size / n as usize / 2).max(i * size / n as usize / 2 + 1))
                };
                let ((x0, x1), (y0, y1)) = (cells(x, w, crop_w), cells(y, h, crop_h));
                let mut sums = [0u64; 3];
                for cy in y0..y1.min(crop_h / 2) {
                    let row = (top / 2 + cy) * 2 * stride + left / 2 * 2;
                    for cx in x0..x1.min(crop_w / 2) {
                        let at = row + cx * 2;
                        sums[0] += raw[at] as u64;
                        sums[1] += (raw[at + 1] as u64 + raw[at + stride] as u64) / 2;
                        sums[2] += raw[at + stride + 1] as u64;
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)) as f64;
                colors.push(sums.map(|v| ((v as f64 / n - s.black as f64) / range).max(0.0)));
            }
        }

        let mean = |c: usize| colors.iter().map(|v| v[c]).sum::<f64>().max(1e-9);
        let means = [mean(0), mean(1), mean(2)];
        let most = means.iter().copied().fold(0.0, f64::max);
        let gains = means.map(|m| (most / m).min(16.0));

        // least squares from the sensor's colors to the camera's
        let mut matrix = [[0.0; TERMS]; TERMS];
        let mut target = [[0.0; 3]; TERMS];
        let mut learn = |linear: [f64; 3], camera: [f64; 3], weight: f64| {
            let t = terms(linear, gains);
            for i in 0..TERMS {
                for j in 0..TERMS {
                    matrix[i][j] += t[i] * t[j] * weight;
                }
                for c in 0..3 {
                    target[i][c] += t[i] * camera[c] * weight;
                }
            }
        };
        for (linear, camera) in colors.iter().zip(camera.pixels()) {
            learn(*linear, camera.0.map(f64::from), 1.0);
        }
        // photos without black or white parts say nothing about them
        let count = colors.len() as f64;
        learn([0.0; 3], [0.0; 3], count * 0.002);
        learn(gains.map(|g| 1.0 / g), [255.0; 3], count * 0.002);
        for (i, row) in matrix.iter_mut().enumerate() {
            row[i] += count * 1e-5;
        }
        Look { gains: gains.map(|g| g as f32), weights: solve(matrix, target) }
    }

    fn balance(&self, s: &Sensor, raw: &mut [u16]) {
        let scale = 65535.0 / (s.white as f32 - s.black as f32).max(1.0);
        let tables: Vec<Vec<u16>> = self
            .gains
            .iter()
            .map(|g| {
                (0..=u16::MAX).map(|v| (v.saturating_sub(s.black) as f32 * scale * g).min(65535.0) as u16).collect()
            })
            .collect();
        let w = s.width as usize;
        let band = (s.height as usize / 2).div_ceil(picture::threads()).max(1) * 2;
        std::thread::scope(|scope| {
            for part in raw.chunks_mut(band * w) {
                let tables = &tables;
                scope.spawn(move || {
                    for (y, row) in part.chunks_exact_mut(w).enumerate() {
                        let (even, odd) = if y % 2 == 0 { (&tables[0], &tables[1]) } else { (&tables[1], &tables[2]) };
                        for pair in row.as_chunks_mut::<2>().0 {
                            pair[0] = even[pair[0] as usize];
                            pair[1] = odd[pair[1] as usize];
                        }
                    }
                });
            }
        });
    }

    /// For each channel and value, what it adds to red, green and blue.
    fn tables(&self) -> [Vec<[i32; 3]>; 3] {
        std::array::from_fn(|c| {
            (0..1 << TABLE_BITS)
                .map(|v| {
                    let p = powers(v as f64 / ((1 << TABLE_BITS) - 1) as f64);
                    std::array::from_fn(|out| {
                        let sum: f64 = (0..3).map(|i| p[i] * self.weights[c * 3 + i][out]).sum();
                        (sum * FIXED) as i32
                    })
                })
                .collect()
        })
    }
}

fn terms(linear: [f64; 3], gains: [f64; 3]) -> [f64; TERMS] {
    let mut out = [1.0; TERMS];
    for c in 0..3 {
        out[c * 3..c * 3 + 3].copy_from_slice(&powers(linear[c] * gains[c]));
    }
    out
}

/// Gaussian elimination with pivoting.
fn solve(mut m: [[f64; TERMS]; TERMS], mut b: [[f64; 3]; TERMS]) -> [[f64; 3]; TERMS] {
    for i in 0..TERMS {
        let pivot = (i..TERMS).max_by(|x, y| m[*x][i].abs().total_cmp(&m[*y][i].abs())).unwrap_or(i);
        m.swap(i, pivot);
        b.swap(i, pivot);
        if m[i][i].abs() < 1e-12 {
            continue;
        }
        for row in 0..TERMS {
            if row == i {
                continue;
            }
            let f = m[row][i] / m[i][i];
            for col in i..TERMS {
                m[row][col] -= f * m[i][col];
            }
            for c in 0..3 {
                b[row][c] -= f * b[i][c];
            }
        }
    }
    std::array::from_fn(|i| b[i].map(|v| if m[i][i].abs() < 1e-12 { 0.0 } else { v / m[i][i] }))
}

fn render(s: &Sensor, raw: &[u16], look: &Look) -> RgbImage {
    let tables = look.tables();
    let base = look.weights[TERMS - 1].map(|v| (v * FIXED + FIXED / 2.0) as i32);
    let (w, h) = (s.width as usize, s.height as usize);
    let [left, top, out_w, out_h] = s.crop.map(|v| v as usize);
    let mut out = RgbImage::new(out_w as u32, out_h as u32);

    picture::in_bands(&mut out, out_w, |first, part| {
        for (i, out) in part.chunks_exact_mut(out_w * 3).enumerate() {
            let y = top + first + i;
            // rows and columns beyond the edge are mirrored, which keeps the colors in place
            let mirror = |v: isize, size: usize| {
                let v = v.unsigned_abs();
                if v >= size { 2 * (size - 1) - v } else { v }
            };
            let row = |dy: isize| {
                let y = mirror(y as isize + dy, h);
                &raw[y * w..(y + 1) * w]
            };
            let rows = [row(-2), row(-1), row(0), row(1), row(2)];
            for (j, out) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let x = left + j;
                let rgb = if x >= 2 && x + 2 < w {
                    let near: [&[u16; 5]; 5] =
                        std::array::from_fn(|r| rows[r][x - 2..x + 3].first_chunk().expect("five values"));
                    interpolate(near, x, y)
                } else {
                    let near: [[u16; 5]; 5] = std::array::from_fn(|r| {
                        std::array::from_fn(|c| rows[r][mirror(x as isize + c as isize - 2, w)])
                    });
                    interpolate(near.each_ref(), x, y)
                };
                let mut sum = base;
                for (table, value) in tables.iter().zip(rgb) {
                    let add = table[value.clamp(0, 65535) as usize >> (16 - TABLE_BITS)];
                    for c in 0..3 {
                        sum[c] += add[c];
                    }
                }
                *out = sum.map(|v| (v >> 6).clamp(0, 255) as u8);
            }
        }
    });
    out
}

/// Red, green and blue in the middle of 5 x 5 sensor values.
#[inline(always)]
fn interpolate(near: [&[u16; 5]; 5], x: usize, y: usize) -> [i32; 3] {
    let v = |r: usize, c: usize| near[r][c] as i32;
    let here = v(2, 2);
    let (beside, above) = (v(2, 1) + v(2, 3), v(1, 2) + v(3, 2));
    let (beside2, above2) = (v(2, 0) + v(2, 4), v(0, 2) + v(4, 2));
    let corners = v(1, 1) + v(1, 3) + v(3, 1) + v(3, 3);
    if (x + y).is_multiple_of(2) {
        let green = (4 * here + 2 * (beside + above) - beside2 - above2) >> 3;
        let other = (12 * here + 4 * corners - 3 * (beside2 + above2)) >> 4;
        if y.is_multiple_of(2) { [here, green, other] } else { [other, green, here] }
    } else {
        let in_row = (10 * here + 8 * beside - 2 * beside2 - 2 * corners + above2) >> 4;
        let in_column = (10 * here + 8 * above - 2 * above2 - 2 * corners + beside2) >> 4;
        if y.is_multiple_of(2) { [in_row, here, in_column] } else { [in_column, here, in_row] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sensor(compression: u16, w: u32, h: u32) -> Sensor {
        let len = (w * h) as u64 * if compression == 1 { 2 } else { 1 };
        Sensor {
            compression,
            bits: 14,
            width: w,
            height: h,
            offset: 0,
            len,
            crop: [0, 0, w, h],
            black: 512,
            white: 16383,
            balance: [1024; 4],
            curve: [8000, 10400, 12900, 14100],
        }
    }

    #[test]
    fn a_flat_color_stays_flat_up_to_the_edges() {
        let s = sensor(1, 96, 80);
        let data: Vec<u8> = (0..96 * 80)
            .flat_map(|i| {
                let (x, y) = (i % 96, i / 96);
                let v: u16 = match (x % 2, y % 2) {
                    (0, 0) => 3000,
                    (1, 1) => 1500,
                    _ => 6000,
                };
                v.to_le_bytes()
            })
            .collect();
        let preview = RgbImage::from_pixel(48, 40, image::Rgb([200, 90, 30]));
        let out = decode(&s, &data, &preview).unwrap();
        assert_eq!(out.dimensions(), (96, 80));
        for px in out.pixels() {
            for (a, b) in px.0.iter().zip([200u8, 90, 30]) {
                assert!(a.abs_diff(b) <= 3, "{px:?}");
            }
        }
    }

    #[test]
    fn a_block_gives_its_largest_and_smallest_values() {
        // largest 1000 at 3, smallest 100 at 5, the others 5 steps of 8 above it
        let mut bits: u128 = 1000 | 100 << 11 | 3 << 22 | 5 << 26;
        for i in 0..14 {
            bits |= 5 << (30 + i * 7);
        }
        let values = unpack_block(&bits.to_le_bytes());
        for (i, v) in values.into_iter().enumerate() {
            assert_eq!(
                v,
                match i {
                    3 => 1000,
                    5 => 100,
                    _ => 100 + (5 << 3),
                }
            );
        }
    }

    #[test]
    fn unknown_layouts_are_refused() {
        assert!(!can_decode(&sensor(7, 96, 80)));
        assert!(!can_decode(&Sensor { len: 5, ..sensor(1, 96, 80) }));
    }
}
