//! From a photo's file to the finished one: developing, white balance, channel
//! swap, size and format.

use serde::{Deserialize, Serialize};

use crate::color::{self, Source, Space};
use crate::exif::{self, Meta};
use crate::files::Form;
use crate::formats::{Format, Look};
use crate::marks::Marks;
use crate::metadata::Data;
use crate::opened;
use crate::picture;
use crate::raw::{Balance, Picture16, Raw, share_rows};
use crate::resize;
use crate::write;
use crate::xmp::{self, Made, Step};

/// Which channel gives red, green and blue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Swap {
    #[default]
    #[serde(rename = "rb")]
    RedBlue,
    #[serde(rename = "rg")]
    RedGreen,
    #[serde(rename = "gb")]
    GreenBlue,
    /// Red goes to green, green to blue, blue to red.
    #[serde(rename = "rgb")]
    Forward,
    #[serde(rename = "rbg")]
    Backward,
}

pub const SWAPS: [Swap; 5] = [Swap::RedBlue, Swap::RedGreen, Swap::GreenBlue, Swap::Forward, Swap::Backward];

impl Swap {
    pub fn name(self) -> &'static str {
        match self {
            Swap::RedBlue => "R ↔ B swap (default)",
            Swap::RedGreen => "R ↔ G swap",
            Swap::GreenBlue => "G ↔ B swap",
            Swap::Forward => "Rotate R→G→B→R",
            Swap::Backward => "Rotate R→B→G→R",
        }
    }

    /// As NIPP notes it in files, and as it is in names.
    pub fn code(self) -> &'static str {
        match self {
            Swap::RedBlue => "RB_Swapped",
            Swap::RedGreen => "RG_Swapped",
            Swap::GreenBlue => "GB_Swapped",
            Swap::Forward => "RGB_Rotated",
            Swap::Backward => "RBG_Rotated",
        }
    }

    pub fn from_code(code: &str) -> Option<Swap> {
        SWAPS.into_iter().find(|s| s.code().eq_ignore_ascii_case(code.trim()))
    }

    /// What the token in file names stands for: with its letters, with the
    /// word shortened, only the letters or only the word.
    pub fn in_names(self, format: &str) -> String {
        let (letters, word) = self.code().split_once('_').unwrap_or_default();
        match format {
            "short" => format!("{letters}_{}", if word == "Swapped" { "Swap" } else { "Rot" }),
            "letters" => letters.to_owned(),
            "word" => word.to_owned(),
            _ => self.code().to_owned(),
        }
    }

    /// The old channel that each new one takes.
    pub fn order(self) -> [usize; 3] {
        match self {
            Swap::RedBlue => [2, 1, 0],
            Swap::RedGreen => [1, 0, 2],
            Swap::GreenBlue => [0, 2, 1],
            Swap::Forward => [2, 0, 1],
            Swap::Backward => [1, 2, 0],
        }
    }
}

/// White balance as it is chosen on the page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colors {
    pub balance: Mode,
    /// Used when it is set by hand.
    pub factors: [f32; 3],
    pub swap: Swap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "cam")]
    Camera,
    #[serde(rename = "man")]
    Manual,
}

impl Default for Colors {
    fn default() -> Self {
        Colors { balance: Mode::Auto, factors: [1.0; 3], swap: Swap::RedBlue }
    }
}

impl Colors {
    pub fn balance(&self) -> Balance {
        match self.balance {
            Mode::Auto => Balance::Auto,
            Mode::Camera => Balance::Camera,
            Mode::Manual => Balance::Manual(self.factors.map(|f| f.clamp(0.25, 4.0))),
        }
    }
}

/// How the photos of one job are made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub look: Look,
    /// Only for UV/IR conversion.
    pub colors: Option<Colors>,
}

pub fn swap_channels(picture: &mut Picture16, swap: Swap, threads: usize) {
    let order = swap.order();
    let row = picture.width * 3;
    share_rows(&mut picture.data, row, threads, |_, rows| {
        for px in rows.as_chunks_mut::<3>().0 {
            *px = order.map(|c| px[c]);
        }
    });
}

impl Colors {
    pub fn in_words(&self) -> String {
        let balance = match self.balance {
            Mode::Auto => "auto white balance (LibRaw)".to_owned(),
            Mode::Camera => "the camera's white balance".to_owned(),
            Mode::Manual => {
                let [r, g, b] = self.factors;
                format!("white balance red x{r:.2}, green x{g:.2}, blue x{b:.2}")
            }
        };
        format!("{balance}, {}", self.swap.name().trim_end_matches(" (default)"))
    }
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Auto => "Auto",
            Mode::Camera => "Camera",
            Mode::Manual => "Manual",
        }
    }
}

impl Colors {
    /// What the new file says about how it was made.
    fn made(&self, original: &str, factors: Option<[f32; 3]>) -> Made {
        let program = format!("NIPP {} {}", crate::changelog::VERSION, crate::changelog::STAGE);
        let step = Step { when: crate::files::now(), program: program.trim().to_owned(), what: self.in_words() };
        Made {
            swap: Some(self.swap),
            balance: self.balance.name().to_owned(),
            factors,
            original: original.to_owned(),
            version: program.trim_start_matches("NIPP ").trim().to_owned(),
            steps: vec![step],
        }
    }
}

impl Recipe {
    /// For the log.
    pub fn in_words(&self) -> String {
        let look = &self.look;
        let mut words = vec![look.in_words()];
        if look.resize {
            words.push(format!("long edge {} px, sharpening {}", look.edge, look.sharpen.name().to_lowercase()));
        }
        words.extend(look.embedded.then(|| "camera's embedded JPEG where the photo is a raw".to_owned()));
        words.push(look.used_space().name().to_owned());
        if !look.keep_data {
            words.push("without photo data".to_owned());
        }
        words.extend(self.colors.map(|c| c.in_words()));
        words.join(", ")
    }
}

/// How bright red, green and blue are in a color space.
fn weights(space: Space) -> [f32; 3] {
    match space {
        Space::Srgb => [0.2126, 0.7152, 0.0722],
        Space::DisplayP3 => [0.229, 0.6917, 0.0793],
        Space::AdobeRgb => [0.2973, 0.6274, 0.0753],
        Space::ProPhoto => [0.288, 0.7119, 0.0001],
    }
}

/// Smooth values through these points, which only ever go up.
struct Curve {
    points: Vec<[f32; 2]>,
    slopes: Vec<f32>,
}

impl Curve {
    fn new(points: Vec<[f32; 2]>) -> Curve {
        let steps: Vec<f32> = points.windows(2).map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0])).collect();
        let slope = |i: usize| match (i.checked_sub(1).map(|i| steps[i]), steps.get(i)) {
            // the harmonic mean never overshoots
            (Some(a), Some(b)) if a * b > 0.0 => 2.0 * a * b / (a + b),
            (Some(_), Some(_)) => 0.0,
            (Some(a), None) => a,
            (None, b) => b.copied().unwrap_or(1.0),
        };
        let slopes = (0..points.len()).map(slope).collect();
        Curve { points, slopes }
    }

    fn at(&self, x: f32) -> f32 {
        let i = self.points.partition_point(|p| p[0] <= x).clamp(1, self.points.len() - 1) - 1;
        let ([x0, y0], [x1, y1]) = (self.points[i], self.points[i + 1]);
        let (h, t) = (x1 - x0, ((x - x0) / (x1 - x0)).clamp(0.0, 1.0));
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * y0
            + (t3 - 2.0 * t2 + t) * h * self.slopes[i]
            + (3.0 * t2 - 2.0 * t3) * y1
            + (t3 - t2) * h * self.slopes[i + 1]
    }
}

/// The curve that gives a photo the brightness of the camera's own picture,
/// from how bright the parts of both are.
fn brightness_curve(mut own: Vec<f32>, mut camera: Vec<f32>) -> Option<Curve> {
    const PARTS: usize = 24;
    if own.len() < 1000 || camera.len() < 1000 {
        return None;
    }
    own.sort_by(f32::total_cmp);
    camera.sort_by(f32::total_cmp);
    let at = |all: &[f32], part: f32| all[((all.len() - 1) as f32 * part) as usize].clamp(0.0, 1.0).powf(1.0 / 2.2);
    let mut points = vec![[0.0f32, 0.0f32]];
    for i in 0..=PARTS {
        let part = 0.004 + 0.992 * i as f32 / PARTS as f32;
        let (x, y) = (at(&own, part), at(&camera, part));
        let [x0, y0] = points[points.len() - 1];
        if x - x0 < 0.025 || x > 0.975 {
            continue;
        }
        // neither flat nor torn apart, and what is bright keeps its detail
        let y = y.clamp(y0 + 0.25 * (x - x0), y0 + 5.0 * (x - x0)).min(1.0 - 0.2 * (1.0 - x));
        points.push([x, y.max(y0 + 0.05 * (x - x0))]);
    }
    points.push([1.0, 1.0]);
    Some(Curve::new(points))
}

/// LibRaw leaves photos darker than the camera shows them. This brightens a
/// photo like the picture that the camera put in the file.
fn match_camera(picture: &mut Picture16, space: Space, file: &[u8], meta: &Meta, threads: usize) {
    const SAMPLES: usize = 90_000;
    let Some(inside) = meta.picture_for(1000) else { return };
    let (from, len) = (inside.offset as usize, inside.len as usize);
    let Some(bytes) = from.checked_add(len).and_then(|to| file.get(from..to)) else { return };
    let Ok(camera) = picture::decode_jpeg(bytes) else { return };
    let light = color::light(space);
    let screen = color::light(Space::Srgb);
    let bright = |px: [f32; 3], w: [f32; 3]| px[0] * w[0] + px[1] * w[1] + px[2] * w[2];
    let step = (camera.as_raw().len() / 3 / SAMPLES).max(1);
    let theirs = camera.as_raw().as_chunks::<3>().0.iter().step_by(step);
    let theirs = theirs.map(|px| bright(px.map(|v| screen[v as usize * 257]), weights(Space::Srgb))).collect();
    let step = (picture.data.len() / 3 / SAMPLES).max(1);
    let own = picture.data.as_chunks::<3>().0.iter().step_by(step);
    let own = own.map(|px| bright(px.map(|v| light[v as usize]), weights(space))).collect();
    let Some(curve) = brightness_curve(own, theirs) else { return };
    let dark = color::Dark::new(space);
    let table: Vec<u16> = light.iter().map(|v| dark.of(curve.at(v.powf(1.0 / 2.2)).clamp(0.0, 1.0).powf(2.2))).collect();
    let row = picture.width * 3;
    share_rows(&mut picture.data, row, threads, |_, rows| rows.iter_mut().for_each(|v| *v = table[*v as usize]));
}

/// The bytes of the finished file. `file` is the whole photo, `meta` what is
/// known from it, and `name` its name.
pub fn make(
    file: Vec<u8>,
    form: Form,
    name: &str,
    meta: &Meta,
    marks: &Marks,
    recipe: &Recipe,
    threads: usize,
) -> Result<Vec<u8>, String> {
    let look = &recipe.look;
    let space = look.used_space();
    let mut data = look.keep_data.then(|| {
        let mut data = Data::read(&file, form);
        // NIPP's marks, without the settings that an editor may have left
        let packet = xmp::update(None, &Marks::default(), marks, &crate::files::now());
        data.xmp = packet.ok().flatten().map(|(text, _)| text.into_bytes());
        if let Some(made) = &meta.made {
            data.xmp = Some(xmp::with_made(data.xmp.take(), made));
        }
        data
    });

    let camera = form == Form::Raw && look.embedded && recipe.colors.is_none();
    let mut picture = if camera {
        let long = meta.width.max(meta.height);
        let inside = meta.picture_of(look.long_edge(long)).ok_or("the camera's embedded JPEG is smaller than this size")?;
        let (from, len) = (inside.offset as usize, inside.len as usize);
        let jpeg = from.checked_add(len).and_then(|to| file.get(from..to)).ok_or("the camera's embedded JPEG can't be read")?;
        let source = embedded_colors(jpeg, meta);
        if look.format == Format::Jpeg && look.long_edge(long) == long {
            return write::jpeg_as_it_is(jpeg, meta.orientation, source.1, data.as_ref());
        }
        let (mut picture, _) = open_jpeg(jpeg, meta.orientation)?;
        drop(file);
        color::convert(&mut picture, &source.0, space, threads);
        picture
    } else if form != Form::Raw {
        let (picture, source) = match form {
            Form::Jpeg => open_jpeg(&file, meta.orientation)?,
            _ => opened::whole(&file, form, meta.orientation, threads)?,
        };
        drop(file);
        let mut picture = picture;
        if let Some(colors) = &recipe.colors {
            swap_channels(&mut picture, colors.swap, threads);
        }
        color::convert(&mut picture, &source, space, threads);
        picture
    } else {
        let raw = Raw::open(&file)?;
        if let (Some(data), Some(colors)) = (&mut data, &recipe.colors) {
            let made = colors.made(name, raw.factors(colors.balance()));
            data.xmp = Some(xmp::with_made(data.xmp.take(), &made));
        }
        match &recipe.colors {
            // the swap is made in sRGB, as the converter always did
            Some(colors) => {
                let mut picture = raw.develop(colors.balance(), Space::Srgb, threads)?;
                swap_channels(&mut picture, colors.swap, threads);
                color::convert(&mut picture, &Source::Known(Space::Srgb), space, threads);
                picture
            }
            None => {
                let mut picture = raw.develop(Balance::Camera, space, threads)?;
                match_camera(&mut picture, space, &file, meta, threads);
                picture
            }
        }
    };
    if look.resize {
        let from = (picture.width, picture.height);
        let to = resize::fitted(from, look.edge as usize);
        if to != from {
            picture = resize::shrink(&picture, to, space, look.sharpen.strength(), threads);
        }
    }
    write::encode(&picture, look, data.as_ref(), threads)
}

/// An upright JPEG with 16 bits, and the colors it is in.
fn open_jpeg(file: &[u8], orientation: u16) -> Result<(Picture16, Source), String> {
    let image = picture::upright(picture::decode_jpeg(file)?, orientation);
    let (width, height) = (image.width() as usize, image.height() as usize);
    let data = image.as_raw().iter().map(|v| *v as u16 * 257).collect();
    Ok((Picture16 { width, height, data }, jpeg_colors(file)))
}

/// The colors of the JPEG inside a raw, and the space to note in a copy of it
/// if it brings no profile. It rarely says itself, but the raw does.
fn embedded_colors(jpeg: &[u8], meta: &Meta) -> (Source, Option<Space>) {
    let has_profile = exif::segments(jpeg).iter().any(|s| s.marker == 0xe2 && s.body(jpeg).starts_with(b"ICC_PROFILE\0"));
    if has_profile {
        return (jpeg_colors(jpeg), None);
    }
    let space = camera_space(meta);
    (Source::Known(space), Some(space))
}

/// The color space the camera was set to for its JPEGs.
pub fn camera_space(meta: &Meta) -> Space {
    if matches!(meta.color_space, Some(2 | 0xffff)) { Space::AdobeRgb } else { Space::Srgb }
}

/// From its profile. Cameras that shoot Adobe RGB put none in and only note
/// that it isn't sRGB.
fn jpeg_colors(file: &[u8]) -> Source {
    const PROFILE: &[u8] = b"ICC_PROFILE\0";
    let mut profile = Vec::new();
    let mut is_adobe = false;
    for segment in exif::segments(file) {
        let body = segment.body(file);
        if segment.marker == 0xe2 && body.starts_with(PROFILE) {
            profile.extend(body.get(PROFILE.len() + 2..).unwrap_or_default());
        }
        if segment.marker == 0xe1 && body.starts_with(b"Exif\0\0") {
            // the index of the interoperability directory says R03 for Adobe RGB
            is_adobe = body.windows(12).any(|w| {
                w == b"\x01\0\x02\0\x04\0\0\0R03\0" || w == b"\0\x01\0\x02\0\0\0\x04R03\0"
            });
        }
    }
    let known = if is_adobe { Space::AdobeRgb } else { Space::Srgb };
    Source::read(&profile).unwrap_or(Source::Known(known))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brightness_curve_goes_up_and_keeps_both_ends() {
        let own: Vec<f32> = (0..2000).map(|i| (i as f32 / 2000.0).powi(2) * 0.4).collect();
        let camera: Vec<f32> = own.iter().map(|v| (v * 3.0).min(1.0)).collect();
        let curve = brightness_curve(own, camera).unwrap();
        assert_eq!((curve.at(0.0), curve.at(1.0)), (0.0, 1.0));
        let all: Vec<f32> = (0..=500).map(|i| curve.at(i as f32 / 500.0)).collect();
        assert!(all.windows(2).all(|w| w[1] > w[0]), "{all:?}");
        let is = curve.at(0.1f32.powf(1.0 / 2.2)).powf(2.2);
        assert!((is - 0.3).abs() < 0.03, "{is}");
    }

    #[test]
    fn swaps_move_the_channels() {
        let after = |swap| {
            let mut p = Picture16 { width: 1, height: 1, data: vec![1, 2, 3] };
            swap_channels(&mut p, swap, 1);
            p.data
        };
        assert_eq!(after(Swap::RedBlue), [3, 2, 1]);
        assert_eq!(after(Swap::RedGreen), [2, 1, 3]);
        assert_eq!(after(Swap::GreenBlue), [1, 3, 2]);
        // red's values end up in green, green's in blue, blue's in red
        assert_eq!(after(Swap::Forward), [3, 1, 2]);
        assert_eq!(after(Swap::Backward), [2, 3, 1]);
    }

    /// Exports from the JPEG inside real raws. Run by hand like the next one.
    #[test]
    #[ignore]
    fn embedded_jpegs() {
        let out = std::path::PathBuf::from(std::env::var("NIPP_OUT").unwrap());
        for path in std::env::var("NIPP_IN").unwrap().split(';') {
            let stem = crate::files::stem_of(std::path::Path::new(path));
            let files = crate::files::PhotoFiles { main: path.into(), jpeg: None };
            let photo = crate::photo::read_again(&files, 0.0);
            let mut meta = Meta::clone(&photo.meta);
            println!("{stem}: {}x{}, {:?}", photo.meta.width, photo.meta.height, photo.meta.embedded);
            let marks = Marks { stars: 4, ..Marks::default() };
            for (name, format, edge, turned, keep_data) in [
                ("copy", Format::Jpeg, 0, 1, true),
                ("turned", Format::Jpeg, 0, 6, false),
                ("small", Format::Jpeg, 1616, 6, true),
                ("tiff", Format::Tiff, 1200, 1, true),
            ] {
                meta.orientation = turned;
                let look = Look { format, embedded: true, resize: edge > 0, edge, keep_data, ..Look::default() };
                let bytes = std::fs::read(path).unwrap();
                let made = make(bytes, photo.form, &photo.name, &meta, &marks, &Recipe { look, colors: None }, 4);
                match made {
                    Ok(file) => std::fs::write(out.join(format!("{stem}_{name}{}", format.ending())), file).unwrap(),
                    Err(why) => println!("  {name}: {why}"),
                }
            }
        }
    }

    /// Makes every kind of file from real photos, to look at. Run by hand:
    /// NIPP_IN has the photos, NIPP_OUT the folder.
    #[test]
    #[ignore]
    fn real_photos() {
        let out = std::path::PathBuf::from(std::env::var("NIPP_OUT").unwrap());
        let marks = Marks { stars: 4, keywords: vec!["Test".into()], ..Marks::default() };
        for path in std::env::var("NIPP_IN").unwrap().split(';') {
            let stem = crate::files::stem_of(std::path::Path::new(path));
            let files = crate::files::PhotoFiles { main: path.into(), jpeg: None };
            let photo = crate::photo::read_again(&files, 0.0);
            for format in crate::formats::FORMATS {
                for (name, colors, resize, space, deep) in [
                    ("plain", None, false, Space::Srgb, true),
                    ("swap", Some(Colors::default()), false, Space::Srgb, true),
                    ("small", None, true, Space::AdobeRgb, false),
                    ("wide", None, true, Space::ProPhoto, true),
                ] {
                    let mut look = Look { format, resize, space, ..Look::default() };
                    look.set_deep(deep);
                    let bytes = std::fs::read(path).unwrap();
                    let t = std::time::Instant::now();
                    let file = make(bytes, photo.form, &photo.name, &photo.meta, &marks, &Recipe { look, colors }, 4).unwrap();
                    println!("{stem} {name} {format:?}: {:.1} MB in {:.1?}", file.len() as f64 / 1e6, t.elapsed());
                    std::fs::write(out.join(format!("{stem}_{name}{}", format.ending())), file).unwrap();
                }
            }
        }
        let _ = Format::Tiff;
    }
}
