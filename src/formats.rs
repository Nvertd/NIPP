//! The file formats that can be written, and the settings of each.

use serde::{Deserialize, Serialize};

use crate::color::Space;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Format {
    #[serde(rename = "tif")]
    Tiff,
    #[serde(rename = "psd")]
    Psd,
    #[serde(rename = "png")]
    Png,
    #[default]
    #[serde(rename = "jpg")]
    Jpeg,
    #[serde(rename = "webp")]
    WebP,
}

/// In the order of the list, with the first of the ones for sharing.
pub const FORMATS: [Format; 5] = [Format::Tiff, Format::Psd, Format::Png, Format::Jpeg, Format::WebP];
pub const FIRST_FOR_SHARING: usize = 3;

/// The longest side a WebP can have.
pub const WEBP_EDGE: u32 = 16383;

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Tiff => "TIFF",
            Format::Psd => "PSD",
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::WebP => "WebP",
        }
    }

    pub fn ending(self) -> &'static str {
        match self {
            Format::Tiff => ".tif",
            Format::Psd => ".psd",
            Format::Png => ".png",
            Format::Jpeg => ".jpg",
            Format::WebP => ".webp",
        }
    }

    pub fn use_for(self) -> &'static str {
        match self {
            Format::Tiff => "Further editing, printing",
            Format::Psd => "Photoshop, Affinity",
            Format::Png => "Design work, apps without TIFF",
            Format::Jpeg => "Opens everywhere",
            Format::WebP => "Websites",
        }
    }

    pub fn is_for_editing(self) -> bool {
        !matches!(self, Format::Jpeg | Format::WebP)
    }
}

/// How much detail of the colors a JPEG keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Detail {
    #[default]
    #[serde(rename = "444")]
    Full,
    #[serde(rename = "422")]
    Half,
    #[serde(rename = "420")]
    Quarter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speed {
    #[serde(rename = "fast")]
    Fast,
    #[default]
    #[serde(rename = "mid")]
    Medium,
    #[serde(rename = "small")]
    Smallest,
}

/// Sharpening after making a photo smaller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sharpen {
    #[serde(rename = "off")]
    Off,
    #[default]
    #[serde(rename = "low")]
    Low,
    #[serde(rename = "mid")]
    Medium,
    #[serde(rename = "high")]
    High,
}

impl Sharpen {
    pub fn name(self) -> &'static str {
        match self {
            Sharpen::Off => "Off",
            Sharpen::Low => "Low",
            Sharpen::Medium => "Medium",
            Sharpen::High => "High",
        }
    }

    pub fn strength(self) -> f32 {
        match self {
            Sharpen::Off => 0.0,
            Sharpen::Low => 0.35,
            Sharpen::Medium => 0.7,
            Sharpen::High => 1.2,
        }
    }
}

/// The settings of all formats. Each keeps its own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    pub tiff_deep: bool,
    pub tiff_zip: bool,
    pub psd_deep: bool,
    pub png_deep: bool,
    /// 1 to 9.
    pub png_level: u8,
    /// 1 to 100.
    pub jpeg_quality: u8,
    pub jpeg_limit: bool,
    pub jpeg_mb: f32,
    pub jpeg_detail: Detail,
    /// 1 to 100, and 101 for lossless.
    pub webp_quality: u8,
    pub webp_speed: Speed,
}

/// The end of a quality slider.
pub const LOSSLESS: u8 = 101;

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            tiff_deep: true,
            tiff_zip: true,
            psd_deep: true,
            png_deep: true,
            png_level: 6,
            jpeg_quality: 90,
            jpeg_limit: false,
            jpeg_mb: 5.0,
            jpeg_detail: Detail::Full,
            webp_quality: 85,
            webp_speed: Speed::Medium,
        }
    }
}

/// Everything about how the files are written, but not where to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub format: Format,
    pub tuning: Tuning,
    #[serde(with = "space_key")]
    pub space: Space,
    pub resize: bool,
    /// The long edge in pixels.
    pub edge: u32,
    pub sharpen: Sharpen,
    pub keep_data: bool,
    /// Whether raws are exported from the JPEG that the camera put in them,
    /// where that is large enough.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub embedded: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            format: Format::Jpeg,
            tuning: Tuning::default(),
            space: Space::Srgb,
            resize: false,
            edge: 2048,
            sharpen: Sharpen::Low,
            keep_data: true,
            embedded: false,
        }
    }
}

mod space_key {
    use super::Space;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(space: &Space, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(space.key())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Space, D::Error> {
        Ok(Space::from_key(&String::deserialize(from)?))
    }
}

impl Look {
    /// Keeps values in range, whatever a file says.
    pub fn repair(&mut self) {
        let t = &mut self.tuning;
        t.png_level = t.png_level.clamp(1, 9);
        t.jpeg_quality = t.jpeg_quality.clamp(1, 100);
        t.webp_quality = t.webp_quality.clamp(1, LOSSLESS);
        t.jpeg_mb = if t.jpeg_mb.is_finite() { t.jpeg_mb.clamp(0.1, 200.0) } else { 5.0 };
        self.edge = self.edge.clamp(16, 20_000);
    }

    /// Whether each color gets 16 bits.
    pub fn is_deep(&self) -> bool {
        match self.format {
            Format::Tiff => self.tuning.tiff_deep,
            Format::Psd => self.tuning.psd_deep,
            Format::Png => self.tuning.png_deep,
            Format::Jpeg | Format::WebP => false,
        }
    }

    pub fn set_deep(&mut self, deep: bool) {
        match self.format {
            Format::Tiff => self.tuning.tiff_deep = deep,
            Format::Psd => self.tuning.psd_deep = deep,
            Format::Png => self.tuning.png_deep = deep,
            Format::Jpeg | Format::WebP => {}
        }
    }

    pub fn is_lossless(&self) -> bool {
        self.format.is_for_editing() || self.format == Format::WebP && self.tuning.webp_quality >= LOSSLESS
    }

    /// ProPhoto RGB is too wide for 8 bits, so sRGB takes its place.
    pub fn used_space(&self) -> Space {
        if self.space == Space::ProPhoto && !self.is_deep() { Space::Srgb } else { self.space }
    }

    /// The long edge that a photo with this one will get.
    pub fn long_edge(&self, photo: u32) -> u32 {
        if self.resize { photo.min(self.edge) } else { photo }
    }

    /// "JPEG, quality 90".
    pub fn in_words(&self) -> String {
        self.words().join(", ")
    }

    /// The format and its main settings, one by one.
    pub fn words(&self) -> Vec<String> {
        let t = &self.tuning;
        let mut words = vec![self.format.name().to_owned()];
        match self.format {
            Format::Jpeg if t.jpeg_limit => words.push(format!("up to {} MB", short(t.jpeg_mb))),
            Format::Jpeg => words.push(format!("quality {}", t.jpeg_quality)),
            Format::WebP if self.is_lossless() => words.push("lossless".into()),
            Format::WebP => words.push(format!("quality {}", t.webp_quality)),
            _ => words.push(if self.is_deep() { "16-bit" } else { "8-bit" }.into()),
        }
        if self.format == Format::Tiff {
            words.push(if t.tiff_zip { "ZIP" } else { "uncompressed" }.into());
        }
        words
    }

    /// Roughly how many MB a photo of this size will have.
    pub fn guess_mb(&self, width: u32, height: u32) -> f64 {
        let (w, h) = (width as f64, height as f64);
        let long = w.max(h).max(1.0);
        let part = if self.resize { (self.edge.max(1) as f64 / long).min(1.0) } else { 1.0 };
        let pixels = w * h * part * part / 1e6;
        let t = &self.tuning;
        let plain = if self.is_deep() { 6.0 } else { 3.0 };
        let lossy = |quality: u8| 0.06 + 0.55 * (quality as f64 / 100.0).powi(5);
        pixels
            * match self.format {
                Format::Tiff if t.tiff_zip => plain * 0.75,
                Format::Tiff | Format::Psd => plain,
                Format::Png => plain * (0.76 - 0.01 * t.png_level as f64),
                Format::Jpeg => {
                    let detail = match t.jpeg_detail {
                        Detail::Full => 1.0,
                        Detail::Half => 0.9,
                        Detail::Quarter => 0.82,
                    };
                    let mb = lossy(t.jpeg_quality) * detail;
                    return if t.jpeg_limit { (pixels * lossy(100)).min(t.jpeg_mb as f64 * 0.97) } else { pixels * mb };
                }
                Format::WebP if self.is_lossless() => {
                    1.65 * match t.webp_speed {
                        Speed::Fast => 1.1,
                        Speed::Medium => 1.0,
                        Speed::Smallest => 0.93,
                    }
                }
                Format::WebP => lossy(t.webp_quality) * 0.7,
            }
    }
}

/// 5, or 2.5.
pub fn short(v: f32) -> String {
    let text = format!("{v:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

/// What a photo already has, for the tips.
#[derive(Clone, Copy, Debug)]
pub struct Has {
    pub bits: u8,
    pub is_raw: bool,
    pub long_edge: u32,
    /// How wide its colors are, as `Space::width`.
    pub colors: u8,
}

/// Notes about settings that bring nothing, or lose something. They never stop
/// anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tips {
    pub bits: Option<String>,
    pub quality: Option<String>,
    pub space: Option<String>,
    pub size: Option<String>,
}

pub fn tips(look: &Look, photos: &[Has]) -> Tips {
    let mut tips = Tips::default();
    let n = photos.len();
    if n == 0 {
        return tips;
    }
    let one = n == 1;
    let these = if one { "This photo has" } else { "These photos have" };
    let some = |count: usize| match count {
        _ if count == n => these.to_owned(),
        1 => "1 of these photos has".to_owned(),
        _ => format!("{count} of these photos have"),
    };
    let most = photos.iter().map(|p| p.bits).max().unwrap_or(8);
    let deep = photos.iter().filter(|p| p.bits > 8).count();
    if look.format.is_for_editing() {
        if look.is_deep() && most <= 8 {
            tips.bits = Some(format!("{these} only 8-bit. 16-bit adds nothing but size."));
        } else if !look.is_deep() && deep > 0 {
            tips.bits = Some(format!("{} more than 8-bit. 8-bit leaves less room for editing.", some(deep)));
        }
    }
    if look.format == Format::WebP && look.is_lossless() {
        if deep > 0 {
            tips.quality = Some(format!("{} more than 8-bit, so some detail is still lost.", some(deep)));
        } else if photos.iter().all(|p| !p.is_raw) {
            let were = if one { "This photo was" } else { "These photos were" };
            tips.quality = Some(format!("{were} already compressed. Lossless makes a bigger file, not a better one."));
        }
    }
    let used = look.used_space();
    if used != look.space {
        tips.space = Some("ProPhoto RGB needs 16-bit, so sRGB is used.".into());
    } else if photos.iter().all(|p| !p.is_raw && used.width() > p.colors) {
        tips.space = Some(format!("{these} fewer colors than {}. A wider color space adds none.", used.name()));
    }
    if look.resize && photos.iter().all(|p| p.long_edge <= look.edge) {
        let are = if one { "This photo is" } else { "These photos are" };
        tips.size = Some(format!("{are} not larger than that, so nothing changes."));
    }
    tips
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: Has = Has { bits: 14, is_raw: true, long_edge: 9984, colors: 2 };
    const JPEG: Has = Has { bits: 8, is_raw: false, long_edge: 6000, colors: 0 };

    #[test]
    fn tips_only_when_there_is_something_to_say() {
        let mut look = Look::default();
        assert_eq!(tips(&look, &[RAW, JPEG]), Tips::default());
        look.format = Format::Tiff;
        assert_eq!(tips(&look, &[RAW, JPEG]).bits, None);
        assert!(tips(&look, &[JPEG]).bits.unwrap().starts_with("This photo has only 8-bit"));
        look.set_deep(false);
        assert!(tips(&look, &[RAW, JPEG]).bits.unwrap().starts_with("1 of these photos has more"));
        look.space = Space::ProPhoto;
        assert_eq!(look.used_space(), Space::Srgb);
        assert!(tips(&look, &[RAW]).space.unwrap().contains("needs 16-bit"));
        look.space = Space::AdobeRgb;
        assert_eq!(tips(&look, &[RAW, JPEG]).space, None);
        assert!(tips(&look, &[JPEG, JPEG]).space.unwrap().starts_with("These photos have fewer"));
        look.resize = true;
        look.edge = 12000;
        assert!(tips(&look, &[RAW, JPEG]).size.is_some());
        look.edge = 8000;
        assert_eq!(tips(&look, &[RAW, JPEG]).size, None);
    }

    #[test]
    fn settings_are_kept_and_old_ones_still_read() {
        let look = Look { format: Format::WebP, space: Space::DisplayP3, resize: true, ..Look::default() };
        let text = serde_json::to_string(&look).unwrap();
        assert_eq!(serde_json::from_str::<Look>(&text).unwrap(), look);
        assert_eq!(serde_json::from_str::<Look>("{}").unwrap(), Look::default());
    }

    #[test]
    fn formats_in_words() {
        let mut look = Look::default();
        assert_eq!(look.in_words(), "JPEG, quality 90");
        look.tuning.jpeg_limit = true;
        look.tuning.jpeg_mb = 2.5;
        assert_eq!(look.in_words(), "JPEG, up to 2.5 MB");
        look.format = Format::Tiff;
        assert_eq!(look.in_words(), "TIFF, 16-bit, ZIP");
    }
}
