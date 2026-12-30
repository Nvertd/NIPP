//! Color spaces: their curves, their ICC profiles, and turning a picture from
//! one into another.

use std::sync::LazyLock;

use crate::raw::{Picture16, libraw_curve, share_rows};

type Matrix = [[f64; 3]; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Space {
    #[default]
    Srgb,
    DisplayP3,
    AdobeRgb,
    ProPhoto,
}

pub const SPACES: [Space; 4] = [Space::Srgb, Space::DisplayP3, Space::AdobeRgb, Space::ProPhoto];

impl Space {
    pub fn name(self) -> &'static str {
        match self {
            Space::Srgb => "sRGB",
            Space::DisplayP3 => "Display P3",
            Space::AdobeRgb => "Adobe RGB",
            Space::ProPhoto => "ProPhoto RGB",
        }
    }

    /// What it is good for, shown while choosing.
    pub fn about(self) -> &'static str {
        match self {
            Space::Srgb => "For screens, websites and prints from a lab.",
            Space::DisplayP3 => "More color on newer phones and screens.",
            Space::AdobeRgb => "More color for printing.",
            Space::ProPhoto => "The most color, for further editing.",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Space::Srgb => "srgb",
            Space::DisplayP3 => "p3",
            Space::AdobeRgb => "adobe",
            Space::ProPhoto => "pro",
        }
    }

    pub fn from_key(key: &str) -> Space {
        SPACES.into_iter().find(|s| s.key() == key).unwrap_or_default()
    }

    /// How much color it holds, to compare two.
    pub fn width(self) -> u8 {
        match self {
            Space::Srgb => 0,
            Space::DisplayP3 | Space::AdobeRgb => 1,
            Space::ProPhoto => 2,
        }
    }

    /// LibRaw's number of it.
    pub fn libraw(self) -> i32 {
        match self {
            Space::Srgb => 1,
            Space::AdobeRgb => 2,
            Space::ProPhoto => 4,
            Space::DisplayP3 => 7,
        }
    }

    /// Red, green and blue in XYZ, for the white D50 that profiles use.
    fn to_xyz(self) -> Matrix {
        match self {
            Space::Srgb => [[0.43607, 0.38515, 0.14307], [0.22249, 0.71687, 0.06061], [0.01392, 0.09708, 0.71410]],
            Space::DisplayP3 => [[0.51512, 0.29198, 0.15710], [0.24120, 0.69225, 0.06657], [-0.00105, 0.04189, 0.78407]],
            Space::AdobeRgb => [[0.60974, 0.20528, 0.14919], [0.31111, 0.62567, 0.06322], [0.01947, 0.06087, 0.74457]],
            Space::ProPhoto => [[0.79767, 0.13519, 0.03134], [0.28804, 0.71188, 0.00009], [0.0, 0.0, 0.82491]],
        }
    }

    /// From light to the number in the file, both 0 to 1.
    pub fn encode(self, v: f64) -> f64 {
        let v = v.clamp(0.0, 1.0);
        match self {
            Space::Srgb | Space::DisplayP3 if v <= 0.0031308 => v * 12.92,
            Space::Srgb | Space::DisplayP3 => 1.055 * v.powf(1.0 / 2.4) - 0.055,
            Space::AdobeRgb => v.powf(256.0 / 563.0),
            Space::ProPhoto => v.powf(1.0 / 1.8),
        }
    }

    pub fn decode(self, v: f64) -> f64 {
        match self {
            Space::Srgb | Space::DisplayP3 if v <= 0.04045 => v / 12.92,
            Space::Srgb | Space::DisplayP3 => ((v + 0.055) / 1.055).powf(2.4),
            Space::AdobeRgb => v.powf(563.0 / 256.0),
            Space::ProPhoto => v.powf(1.8),
        }
    }

    /// The curve for a developed RAW. sRGB gets LibRaw's own, as the converter
    /// always had. The others come out just as bright.
    pub fn raw_curve(self) -> &'static [u16] {
        static WIDER: LazyLock<[Vec<u16>; 3]> = LazyLock::new(|| {
            [Space::DisplayP3, Space::AdobeRgb, Space::ProPhoto].map(|space| {
                libraw_curve()
                    .iter()
                    .map(|v| (space.encode(Space::Srgb.decode(*v as f64 / 65535.0)) * 65535.0).round() as u16)
                    .collect()
            })
        });
        match self {
            Space::Srgb => libraw_curve(),
            Space::DisplayP3 => &WIDER[0],
            Space::AdobeRgb => &WIDER[1],
            Space::ProPhoto => &WIDER[2],
        }
    }

    /// An ICC profile, so that other programs show the right colors.
    pub fn profile(self) -> &'static [u8] {
        static PROFILES: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| SPACES.map(write_profile).to_vec());
        &PROFILES[SPACES.iter().position(|s| *s == self).unwrap_or(0)]
    }
}

fn write_profile(space: Space) -> Vec<u8> {
    let fixed = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
    let xyz = |v: [f64; 3]| -> Vec<u8> { [*b"XYZ ", [0; 4]].into_iter().chain(v.map(fixed)).flatten().collect() };
    let mut desc: Vec<u8> = b"desc\0\0\0\0".to_vec();
    let name = space.name().as_bytes();
    desc.extend((name.len() as u32 + 1).to_be_bytes());
    desc.extend(name);
    desc.extend([0; 1 + 4 + 4 + 2 + 1 + 67]); // no other languages
    let curve: Vec<u16> = match space {
        Space::AdobeRgb => vec![563],
        Space::ProPhoto => vec![461], // 1.8
        _ => (0..1024).map(|i| (space.decode(i as f64 / 1023.0) * 65535.0).round() as u16).collect(),
    };
    let mut trc: Vec<u8> = b"curv\0\0\0\0".to_vec();
    trc.extend((curve.len() as u32).to_be_bytes());
    trc.extend(curve.iter().flat_map(|v| v.to_be_bytes()));
    let m = space.to_xyz();
    let column = |c: usize| xyz([m[0][c], m[1][c], m[2][c]]);
    let parts: [(&[u8], Vec<u8>); 7] = [
        (b"desc", desc),
        (b"cprt", b"text\0\0\0\0No copyright, use freely\0".to_vec()),
        (b"wtpt", xyz(WHITE)),
        (b"rXYZ", column(0)),
        (b"gXYZ", column(1)),
        (b"bXYZ", column(2)),
        (b"TRC ", trc),
    ];
    let count = parts.len() as u32 + 2;
    let mut table = count.to_be_bytes().to_vec();
    let mut data: Vec<u8> = Vec::new();
    let start = 128 + 4 + count as usize * 12;
    for (name, part) in &parts {
        let at = (start + data.len()) as u32;
        data.extend(part);
        data.resize(data.len().next_multiple_of(4), 0);
        let names: &[&[u8]] = if *name == b"TRC " { &[b"rTRC", b"gTRC", b"bTRC"] } else { &[name] };
        for name in names {
            table.extend(*name);
            table.extend(at.to_be_bytes());
            table.extend((part.len() as u32).to_be_bytes());
        }
    }
    let mut out = vec![0u8; 128];
    out[0..4].copy_from_slice(&((start + data.len()) as u32).to_be_bytes());
    out[8..12].copy_from_slice(&[2, 0x40, 0, 0]);
    out[12..24].copy_from_slice(b"mntrRGB XYZ ");
    for (i, v) in [2026u16, 12, 30, 0, 0, 0].into_iter().enumerate() {
        out[24 + i * 2..26 + i * 2].copy_from_slice(&v.to_be_bytes());
    }
    out[36..40].copy_from_slice(b"acsp");
    for (i, v) in WHITE.into_iter().enumerate() {
        out[68 + i * 4..72 + i * 4].copy_from_slice(&fixed(v));
    }
    out.extend(table);
    out.extend(data);
    out
}

const WHITE: [f64; 3] = [0.9642, 1.0, 0.8249];

/// The colors a picture is stored in.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Known(Space),
    /// Another profile with a curve and a matrix: light for each of 1024
    /// steps of each channel, and the matrix to XYZ.
    Other(Box<([Vec<f32>; 3], Matrix)>),
}

impl Source {
    /// Reads an ICC profile. None when it isn't a plain one for RGB.
    pub fn read(profile: &[u8]) -> Option<Source> {
        let number = |at: usize| Some(u32::from_be_bytes(*profile.get(at..at + 4)?.first_chunk()?));
        let count = number(128)?.min(200) as usize;
        let find = |name: &[u8; 4]| {
            (0..count).map(|i| 132 + i * 12).find(|at| profile.get(*at..*at + 4) == Some(name)).and_then(|at| {
                let (start, length) = (number(at + 4)? as usize, number(at + 8)? as usize);
                profile.get(start..start.checked_add(length)?)
            })
        };
        let mut matrix = [[0.0; 3]; 3];
        let mut curves: [Vec<f32>; 3] = Default::default();
        for (c, (color, curve)) in [(b"rXYZ", b"rTRC"), (b"gXYZ", b"gTRC"), (b"bXYZ", b"bTRC")].into_iter().enumerate() {
            let part = find(color)?;
            for (row, value) in matrix.iter_mut().enumerate() {
                value[c] = i32::from_be_bytes(*part.get(8 + row * 4..12 + row * 4)?.first_chunk()?) as f64 / 65536.0;
            }
            curves[c] = read_curve(find(curve)?)?;
        }
        // a profile of a known space under another name needs no conversion
        let same = |space: &Space| {
            let known = space.to_xyz();
            let near = (0..9).all(|i| (known[i / 3][i % 3] - matrix[i / 3][i % 3]).abs() < 0.004);
            near && curves.iter().all(|curve| {
                (0..STEPS).step_by(50).all(|i| (space.decode(i as f64 / (STEPS - 1) as f64) as f32 - curve[i]).abs() < 0.004)
            })
        };
        Some(match SPACES.iter().find(|s| same(s)) {
            Some(space) => Source::Known(*space),
            None => Source::Other(Box::new((curves, matrix))),
        })
    }
}

const STEPS: usize = 1024;

fn read_curve(part: &[u8]) -> Option<Vec<f32>> {
    let steps = |f: &dyn Fn(f64) -> f64| (0..STEPS).map(|i| f(i as f64 / (STEPS - 1) as f64) as f32).collect();
    match part.get(0..4)? {
        b"curv" => {
            let count = u32::from_be_bytes(*part.get(8..12)?.first_chunk()?) as usize;
            let values: Vec<f64> = part.get(12..12usize.checked_add(count.checked_mul(2)?)?)?.as_chunks::<2>().0
                .iter().map(|b| u16::from_be_bytes(*b) as f64).collect();
            Some(match values.len() {
                0 => steps(&|x| x),
                1 => steps(&|x| x.powf(values[0] / 256.0)),
                n => steps(&|x| {
                    let at = x * (n - 1) as f64;
                    let i = (at as usize).min(n - 2);
                    (values[i] + (values[i + 1] - values[i]) * (at - i as f64)) / 65535.0
                }),
            })
        }
        b"para" => {
            let kind = u16::from_be_bytes(*part.get(8..10)?.first_chunk()?) as usize;
            let count = *[1, 3, 4, 5, 7].get(kind)?;
            let p: Vec<f64> = part.get(12..12 + count * 4)?.as_chunks::<4>().0
                .iter().map(|b| i32::from_be_bytes(*b) as f64 / 65536.0).collect();
            let g = p[0];
            Some(match kind {
                0 => steps(&|x| x.powf(g)),
                1 => steps(&|x| if x >= -p[2] / p[1] { (p[1] * x + p[2]).powf(g) } else { 0.0 }),
                2 => steps(&|x| if x >= -p[2] / p[1] { (p[1] * x + p[2]).powf(g) + p[3] } else { p[3] }),
                3 => steps(&|x| if x >= p[4] { (p[1] * x + p[2]).powf(g) } else { p[3] * x }),
                _ => steps(&|x| if x >= p[4] { (p[1] * x + p[2]).powf(g) + p[5] } else { p[3] * x + p[6] }),
            })
        }
        _ => None,
    }
}

fn inverse(m: Matrix) -> Matrix {
    let minor = |r: usize, c: usize| {
        let (a, b, x, y) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        m[a][x] * m[b][y] - m[a][y] * m[b][x]
    };
    let whole: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    std::array::from_fn(|r| std::array::from_fn(|c| minor(c, r) / whole))
}

/// Light for each 16-bit number.
pub fn light(space: Space) -> Vec<f32> {
    (0..=u16::MAX).map(|v| space.decode(v as f64 / 65535.0) as f32).collect()
}

/// The 16-bit number for light in fine steps.
pub struct Dark(Vec<u16>);

const FINE: f32 = 262143.0;

impl Dark {
    pub fn new(space: Space) -> Dark {
        Dark((0..=FINE as usize).map(|i| (space.encode(i as f64 / FINE as f64) * 65535.0).round() as u16).collect())
    }

    #[inline]
    pub fn of(&self, light: f32) -> u16 {
        self.0[(light.clamp(0.0, 1.0) * FINE + 0.5) as usize]
    }
}

/// Changes a picture's colors to another space. Colors it can't hold go to its
/// edge.
pub fn convert(picture: &mut Picture16, from: &Source, to: Space, threads: usize) {
    let (lights, matrix): ([Vec<f32>; 3], Matrix) = match from {
        Source::Known(space) if *space == to => return,
        Source::Known(space) => {
            let light = light(*space);
            ([light.clone(), light.clone(), light], space.to_xyz())
        }
        Source::Other(other) => {
            let fine = |curve: &Vec<f32>| {
                (0..=u16::MAX)
                    .map(|v| {
                        let at = v as f32 / 65535.0 * (STEPS - 1) as f32;
                        let i = (at as usize).min(STEPS - 2);
                        curve[i] + (curve[i + 1] - curve[i]) * (at - i as f32)
                    })
                    .collect()
            };
            (other.0.each_ref().map(fine), other.1)
        }
    };
    let back = inverse(to.to_xyz());
    let m: [[f32; 3]; 3] =
        std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|i| back[r][i] * matrix[i][c]).sum::<f64>() as f32));
    let dark = Dark::new(to);
    let row = picture.width * 3;
    share_rows(&mut picture.data, row, threads, |_, rows| {
        for px in rows.as_chunks_mut::<3>().0 {
            let v: [f32; 3] = std::array::from_fn(|c| lights[c][px[c] as usize]);
            *px = m.map(|m| dark.of(m[0] * v[0] + m[1] * v[1] + m[2] * v[2]));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(px: [u16; 3]) -> Picture16 {
        Picture16 { width: 1, height: 1, data: px.to_vec() }
    }

    #[test]
    fn profiles_are_read_back_as_their_space() {
        for space in SPACES {
            assert_eq!(Source::read(space.profile()), Some(Source::Known(space)), "{space:?}");
        }
        assert_eq!(Source::read(b"nothing"), None);
    }

    #[test]
    fn gray_and_white_stay_and_colors_come_back() {
        for space in SPACES {
            let mut white = dot([65535; 3]);
            convert(&mut white, &Source::Known(Space::Srgb), space, 1);
            assert!(white.data.iter().all(|v| *v > 65400), "{space:?} {:?}", white.data);
            let mut color = dot([50000, 20000, 9000]);
            convert(&mut color, &Source::Known(Space::Srgb), space, 1);
            convert(&mut color, &Source::Known(space), Space::Srgb, 1);
            for (a, b) in color.data.iter().zip([50000u16, 20000, 9000]) {
                assert!(a.abs_diff(b) < 120, "{space:?} {:?}", color.data);
            }
        }
    }

    #[test]
    fn a_red_of_srgb_is_a_smaller_number_in_wider_spaces() {
        let mut red = dot([65535, 0, 0]);
        convert(&mut red, &Source::Known(Space::Srgb), Space::DisplayP3, 1);
        // known values: 0.917, 0.200, 0.139
        for (a, b) in red.data.iter().zip([0.9175, 0.2003, 0.1386]) {
            assert!((*a as f64 / 65535.0 - b).abs() < 0.003, "{:?}", red.data);
        }
    }
}
