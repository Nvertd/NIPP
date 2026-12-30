//! The photo data that goes along into exported files: what the camera noted
//! (EXIF), and NIPP's marks (XMP).

use crate::color::Space;
use crate::exif;
use crate::files::Form;
use crate::opened;

/// One entry of a TIFF directory, little endian.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub tag: u16,
    pub kind: u16,
    pub count: u32,
    pub data: Vec<u8>,
}

impl Field {
    pub fn short(tag: u16, values: &[u16]) -> Field {
        Field { tag, kind: 3, count: values.len() as u32, data: values.iter().flat_map(|v| v.to_le_bytes()).collect() }
    }

    pub fn long(tag: u16, values: &[u32]) -> Field {
        Field { tag, kind: 4, count: values.len() as u32, data: values.iter().flat_map(|v| v.to_le_bytes()).collect() }
    }

    pub fn ratio(tag: u16, value: (u32, u32)) -> Field {
        let data = [value.0.to_le_bytes(), value.1.to_le_bytes()].concat();
        Field { tag, kind: 5, count: 1, data }
    }

    pub fn bytes(tag: u16, kind: u16, data: Vec<u8>) -> Field {
        Field { tag, kind, count: data.len() as u32, data }
    }
}

/// Camera data taken from a photo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    main: Vec<Field>,
    exif: Vec<Field>,
    gps: Vec<Field>,
    /// An XMP packet with the marks.
    pub xmp: Option<Vec<u8>>,
}

const EXIF: u16 = 0x8769;
const GPS: u16 = 0x8825;
/// Description, make, model, program, date, artist, rating, copyright and
/// the names Windows gives.
const MAIN: [u16; 14] = [
    0x10e, 0x10f, 0x110, 0x131, 0x132, 0x13b, 0x4746, 0x4749, 0x8298, 0x9c9b, 0x9c9c, 0x9c9d, 0x9c9e, 0x9c9f,
];
/// Only true for the camera's own file: how its colors are stored, its size,
/// the sensor's pattern, and the maker's notes, which break when they move.
const LEFT_OUT: [u16; 9] = [0x9101, 0x9102, 0x927c, 0xa001, 0xa002, 0xa003, 0xa005, 0xa302, 0xa401];

struct Tiff<'a> {
    bytes: &'a [u8],
    big: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = *self.bytes.get(at..at.checked_add(2)?)?.first_chunk()?;
        Some(if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = *self.bytes.get(at..at.checked_add(4)?)?.first_chunk()?;
        Some(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    fn directory(&self, at: usize) -> Vec<Field> {
        let count = self.u16(at).unwrap_or(0).min(1000) as usize;
        (0..count).filter_map(|i| self.field(at + 2 + i * 12)).collect()
    }

    fn field(&self, at: usize) -> Option<Field> {
        let (tag, kind, count) = (self.u16(at)?, self.u16(at + 2)?, self.u32(at + 4)?);
        // how long each number is, and how many bytes belong together
        let (size, unit) = match kind {
            1 | 2 | 6 | 7 => (1, 1),
            3 | 8 => (2, 2),
            4 | 9 | 11 | 13 => (4, 4),
            5 | 10 => (8, 4),
            12 => (8, 8),
            _ => return None,
        };
        let length = (count as usize).checked_mul(size).filter(|l| *l <= 1 << 20)?;
        let start = if length <= 4 { at + 8 } else { self.u32(at + 8)? as usize };
        let mut data = self.bytes.get(start..start.checked_add(length)?)?.to_vec();
        if self.big {
            data.chunks_mut(unit).for_each(|b| b.reverse());
        }
        Some(Field { tag, kind, count, data })
    }
}

impl Data {
    /// Reads the camera data of a file.
    pub fn read(file: &[u8], form: Form) -> Data {
        let block = if file.starts_with(&[0xff, 0xd8]) {
            exif::segments(file)
                .iter()
                .find(|s| s.marker == 0xe1 && s.body(file).starts_with(b"Exif\0\0"))
                .map_or(&[][..], |s| &s.body(file)[6..])
        } else if form.is_finished() {
            let head = opened::head(&mut std::io::Cursor::new(file), form).ok();
            head.and_then(|h| file.get(h.exif? as usize..)).unwrap_or_default()
        } else {
            file
        };
        let tiff = Tiff { bytes: block, big: block.starts_with(b"MM") };
        let main = tiff.directory(tiff.u32(4).unwrap_or(u32::MAX) as usize);
        let inner = |tag: u16| {
            main.iter()
                .find(|f| f.tag == tag)
                .and_then(|f| Some(u32::from_le_bytes(*f.data.first_chunk()?)))
                .map_or_else(Vec::new, |at| tiff.directory(at as usize))
        };
        let exif = inner(EXIF).into_iter().filter(|f| !LEFT_OUT.contains(&f.tag)).collect();
        let gps = inner(GPS);
        Data { exif, gps, xmp: None, main: main.into_iter().filter(|f| MAIN.contains(&f.tag)).collect() }
    }

    /// The directories for a file of this size: `more` is added to the first
    /// one. Placed at `at` within the file, which has to be even.
    pub fn directories(&self, size: (u32, u32), space: Space, mut more: Vec<Field>, at: u32) -> Vec<u8> {
        // every export is upright, but for a JPEG that is copied as it is
        if more.iter().all(|f| f.tag != 0x112) {
            more.push(Field::short(0x112, &[1]));
        }
        let mut exif = self.exif.clone();
        exif.push(Field::short(0xa001, &[if space == Space::Srgb { 1 } else { 0xffff }]));
        exif.push(Field::long(0xa002, &[size.0]));
        exif.push(Field::long(0xa003, &[size.1]));
        let mut main = self.main.clone();
        main.retain(|f| more.iter().all(|m| m.tag != f.tag));
        main.extend(more);
        // the pointers are filled in once it is known how long the first one is
        main.push(Field::long(EXIF, &[0]));
        if !self.gps.is_empty() {
            main.push(Field::long(GPS, &[0]));
        }
        let first = length(&main);
        let exif_bytes = directory(exif, at + first);
        let point = |main: &mut Vec<Field>, tag: u16, to: u32| {
            if let Some(f) = main.iter_mut().find(|f| f.tag == tag) {
                f.data = to.to_le_bytes().to_vec();
            }
        };
        point(&mut main, EXIF, at + first);
        point(&mut main, GPS, at + first + exif_bytes.len() as u32);
        let mut out = directory(main, at);
        let gps_at = at + first + exif_bytes.len() as u32;
        out.extend(exif_bytes);
        if !self.gps.is_empty() {
            out.extend(directory(self.gps.clone(), gps_at));
        }
        out
    }

    /// An EXIF block as JPEG, PNG, WebP and PSD files hold it.
    pub fn block(&self, size: (u32, u32), space: Space) -> Vec<u8> {
        self.turned_block(size, space, 1)
    }

    /// The same for a picture that still has to be turned to be upright.
    pub fn turned_block(&self, size: (u32, u32), space: Space, orientation: u16) -> Vec<u8> {
        let mut out = b"II*\0\x08\0\0\0".to_vec();
        let more = vec![Field::short(0x112, &[orientation]), Field::ratio(0x11a, (300, 1)), Field::ratio(0x11b, (300, 1)), Field::short(0x128, &[2])];
        out.extend(self.directories(size, space, more, 8));
        out
    }
}

/// How many bytes `directory` will make of these.
fn length(fields: &[Field]) -> u32 {
    let outside: usize = fields.iter().map(|f| f.data.len()).filter(|l| *l > 4).map(|l| l.next_multiple_of(2)).sum();
    (2 + fields.len() * 12 + 4 + outside) as u32
}

pub fn directory(mut fields: Vec<Field>, at: u32) -> Vec<u8> {
    fields.sort_by_key(|f| f.tag);
    let mut out = (fields.len() as u16).to_le_bytes().to_vec();
    let mut outside: Vec<u8> = Vec::new();
    let start = at as usize + 2 + fields.len() * 12 + 4;
    for f in &fields {
        out.extend(f.tag.to_le_bytes());
        out.extend(f.kind.to_le_bytes());
        out.extend(f.count.to_le_bytes());
        if f.data.len() <= 4 {
            let mut value = [0; 4];
            value[..f.data.len()].copy_from_slice(&f.data);
            out.extend(value);
        } else {
            out.extend(((start + outside.len()) as u32).to_le_bytes());
            outside.extend(&f.data);
            outside.resize(outside.len().next_multiple_of(2), 0);
        }
    }
    out.extend([0; 4]); // no further directory
    out.extend(outside);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_data_comes_through_a_block() {
        let gps = Field::ratio(2, (25, 1));
        let data = Data {
            main: vec![Field::bytes(0x110, 2, b"ILCE-7RM6\0".to_vec())],
            exif: vec![Field::ratio(0x829a, (1, 250)), Field::short(0x8827, &[400])],
            gps: vec![gps],
            xmp: None,
        };
        let block = data.block((600, 400), Space::Srgb);
        let mut back = Data::read(&block, Form::Raw);
        assert_eq!(back.main, data.main);
        assert_eq!(back.gps, data.gps);
        // the size and color space are new, and not taken over
        assert_eq!(back.exif, data.exif);
        let tiff = Tiff { bytes: &block, big: false };
        let size = tiff.directory(tiff.directory(8).iter().find(|f| f.tag == EXIF).map_or(0, |f| f.data[0] as usize | (f.data[1] as usize) << 8));
        assert!(size.contains(&Field::long(0xa002, &[600])));
        back.gps.clear();
        assert!(back.block((1, 1), Space::AdobeRgb).len() < block.len());
    }

    #[test]
    fn damaged_data_is_left_out() {
        assert_eq!(Data::read(b"II*\0\xff\xff\xff\xff", Form::Raw), Data::default());
        assert_eq!(Data::read(&[], Form::Raw), Data::default());
        assert_eq!(Data::read(b"\xff\xd8\xff", Form::Raw), Data::default());
    }
}
