//! Makes pictures smaller, and sharpens them a little afterwards.

use crate::color::{Dark, Space, light};
use crate::raw::{Picture16, share_rows};

/// How far a pixel of the result looks, in its own size.
const REACH: f64 = 3.0;

/// The weights of the pixels under each new one: the first, and one each.
fn weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f64 / to as f64;
    let wave = |x: f64| if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
    (0..to)
        .map(|i| {
            let center = (i as f64 + 0.5) * scale;
            let first = (center - REACH * scale).floor().max(0.0) as usize;
            let last = ((center + REACH * scale).ceil() as usize).min(from);
            let all: Vec<f64> = (first..last)
                .map(|p| (p as f64 + 0.5 - center) / scale)
                .map(|x| if x.abs() < REACH { wave(x) * wave(x / REACH) } else { 0.0 })
                .collect();
            let sum: f64 = all.iter().sum();
            (first, all.iter().map(|w| (w / sum) as f32).collect())
        })
        .collect()
}

/// The size with a long edge of `edge`. Photos are never made larger.
pub fn fitted((w, h): (usize, usize), edge: usize) -> (usize, usize) {
    let long = w.max(h);
    if edge == 0 || long <= edge {
        return (w, h);
    }
    let part = |v: usize| ((v as f64 * edge as f64 / long as f64).round() as usize).max(1);
    (part(w), part(h))
}

/// Shrinks in real light, so that fine bright details don't get darker.
/// `sharpen` is how strongly it sharpens afterwards, 0 for not.
pub fn shrink(picture: &Picture16, to: (usize, usize), space: Space, sharpen: f32, threads: usize) -> Picture16 {
    let (w, h) = to;
    let (columns, rows) = (weights(picture.width, w), weights(picture.height, h));
    let light = light(space);
    let dark = Dark::new(space);

    // rows first: each new row is a sum of old ones, then its columns
    let mut linear = vec![0f32; w * h * 3];
    share_rows(&mut linear, w * 3, threads, |first, part| {
        let mut sums = vec![0f32; picture.width * 3];
        for (i, out) in part.chunks_exact_mut(w * 3).enumerate() {
            let (from, weights) = &rows[first + i];
            sums.fill(0.0);
            for (y, weight) in weights.iter().enumerate() {
                let row = &picture.data[(from + y) * picture.width * 3..][..picture.width * 3];
                for (sum, v) in sums.iter_mut().zip(row) {
                    *sum += light[*v as usize] * weight;
                }
            }
            for (out, (from, weights)) in out.as_chunks_mut::<3>().0.iter_mut().zip(&columns) {
                let mut sum = [0f32; 3];
                for (px, weight) in sums[from * 3..].as_chunks::<3>().0.iter().zip(weights) {
                    for c in 0..3 {
                        sum[c] += px[c] * weight;
                    }
                }
                *out = sum;
            }
        }
    });
    let mut data = vec![0u16; w * h * 3];
    share_rows(&mut data, w * 3, threads, |first, part| {
        let start = first * w * 3;
        for (out, v) in part.iter_mut().zip(&linear[start..]) {
            *out = dark.of(*v);
        }
    });
    drop(linear);
    let out = Picture16 { width: w, height: h, data };
    if sharpen > 0.0 { sharpened(&out, sharpen, threads) } else { out }
}

/// Raises the difference of each pixel's brightness to that around it.
fn sharpened(picture: &Picture16, strength: f32, threads: usize) -> Picture16 {
    let (w, h) = (picture.width, picture.height);
    let bright = |x: usize, y: usize| {
        let px = &picture.data[(y * w + x) * 3..][..3];
        0.25 * px[0] as f32 + 0.625 * px[1] as f32 + 0.125 * px[2] as f32
    };
    let mut data = vec![0u16; w * h * 3];
    share_rows(&mut data, w * 3, threads, |first, part| {
        for (i, row) in part.chunks_exact_mut(w * 3).enumerate() {
            let y = first + i;
            let (above, below) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for (x, out) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (left, right) = (x.saturating_sub(1), (x + 1).min(w - 1));
                let here = bright(x, y);
                let around = (bright(left, above) + bright(right, above) + bright(left, below) + bright(right, below)
                    + 2.0 * (bright(x, above) + bright(x, below) + bright(left, y) + bright(right, y))
                    + 4.0 * here)
                    / 16.0;
                let add = (here - around) * strength;
                for (c, out) in out.iter_mut().enumerate() {
                    *out = (picture.data[(y * w + x) * 3 + c] as f32 + add).round().clamp(0.0, 65535.0) as u16;
                }
            }
        }
    });
    Picture16 { width: w, height: h, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_color_stays_the_same() {
        let picture = Picture16 { width: 90, height: 60, data: [30000u16, 12000, 700].repeat(90 * 60) };
        let out = shrink(&picture, (30, 20), Space::Srgb, 1.0, 2);
        assert_eq!((out.width, out.height), (30, 20));
        for px in out.data.as_chunks::<3>().0 {
            for (a, b) in px.iter().zip([30000u16, 12000, 700]) {
                assert!(a.abs_diff(b) < 12, "{px:?}");
            }
        }
    }

    #[test]
    fn fine_stripes_become_the_gray_with_the_same_light() {
        let data = (0..80 * 80).flat_map(|i| [if i % 2 == 0 { 65535u16 } else { 0 }; 3]).collect();
        let out = shrink(&Picture16 { width: 80, height: 80, data }, (20, 20), Space::Srgb, 0.0, 1);
        // half of the light is 188 of 255, not 128
        let middle = out.data[(10 * 20 + 10) * 3] / 257;
        assert!(middle.abs_diff(188) <= 2, "{middle}");
    }

    #[test]
    fn photos_are_not_made_larger() {
        assert_eq!(fitted((9984, 6656), 2048), (2048, 1365));
        assert_eq!(fitted((800, 1200), 2048), (800, 1200));
        assert_eq!(fitted((4000, 6000), 3000), (2000, 3000));
    }
}
