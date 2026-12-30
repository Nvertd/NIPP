//! New names for photos: text with tokens in it, such as the date taken, and
//! search and replace. Works out the names; nothing here touches a file.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use regex_lite::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::develop::Swap;
use crate::exif::{Drive, date_from_days};
use crate::facts;
use crate::formats::Format;
use crate::marks::Flag;
use crate::photo::Photo;
use crate::places::Kind as Kind_;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Token {
    Name,
    NumberInName,
    Format,
    Card,
    /// Only in the list: it puts a `\` in the text.
    Subfolder,
    /// The folders between the opened one and the photo.
    Hierarchy,
    /// Which channels UV/IR Convert swaps, or did when it made the file.
    Swap,
    /// The format that Export or UV/IR Convert writes.
    ExportFormat,
    Folder,
    ParentFolder,
    Counter,
    Shot,
    ShutterCount,
    Date,
    Time,
    Year,
    Month,
    Day,
    Weekday,
    Hour,
    Minute,
    Second,
    Today,
    TodayTime,
    TodayYear,
    TodayMonth,
    TodayDay,
    TodayWeekday,
    TodayHour,
    TodayMinute,
    TodaySecond,
    Make,
    Model,
    Lens,
    Focal,
    Aperture,
    Shutter,
    Iso,
    Compensation,
    Program,
    Metering,
    Drive,
    Flash,
    WhiteBalance,
    Serial,
    Width,
    Height,
    Orientation,
    ColorSpace,
    Flag,
    Rating,
    Color,
    Keywords,
    Author,
    Copyright,
    Title,
    Latitude,
    Longitude,
    Altitude,
    RandomMix,
    RandomLetters,
    RandomDigits,
    Uuid,
}

/// All tokens, in the parts the window lists them in.
pub const PARTS: [(&str, &[Token]); 10] = [
    ("Folders", &[Token::Subfolder, Token::Hierarchy, Token::Folder, Token::ParentFolder]),
    ("Name", &[Token::Name, Token::NumberInName, Token::Format, Token::ExportFormat, Token::Card, Token::Swap]),
    ("Counter", &[Token::Counter, Token::Shot, Token::ShutterCount]),
    (
        "Date and time",
        &[
            Token::Date,
            Token::Time,
            Token::Year,
            Token::Month,
            Token::Day,
            Token::Weekday,
            Token::Hour,
            Token::Minute,
            Token::Second,
        ],
    ),
    (
        "Today",
        &[
            Token::Today,
            Token::TodayTime,
            Token::TodayYear,
            Token::TodayMonth,
            Token::TodayDay,
            Token::TodayWeekday,
            Token::TodayHour,
            Token::TodayMinute,
            Token::TodaySecond,
        ],
    ),
    (
        "Camera",
        &[
            Token::Make,
            Token::Model,
            Token::Lens,
            Token::Focal,
            Token::Aperture,
            Token::Shutter,
            Token::Iso,
            Token::Compensation,
            Token::Program,
            Token::Metering,
            Token::Drive,
            Token::Flash,
            Token::WhiteBalance,
            Token::Serial,
        ],
    ),
    ("Picture", &[Token::Width, Token::Height, Token::Orientation, Token::ColorSpace]),
    ("Marks", &[Token::Flag, Token::Rating, Token::Color, Token::Keywords]),
    (
        "Author and place",
        &[Token::Author, Token::Copyright, Token::Title, Token::Latitude, Token::Longitude, Token::Altitude],
    ),
    ("Random", &[Token::RandomMix, Token::RandomLetters, Token::RandomDigits, Token::Uuid]),
];

/// What can be set for a token.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Plain,
    Counter,
    Random,
    /// As a number or in words.
    Rating,
    /// With its letters, the word, or both.
    Swap,
    /// With these formats to pick from.
    Dated(&'static [&'static str]),
}

impl Token {
    pub fn name(self) -> &'static str {
        match self {
            Token::Name => "Original name",
            Token::NumberInName => "Number in the name",
            Token::Format => "Format",
            Token::Card => "Card",
            Token::Subfolder => "Subfolder",
            Token::Hierarchy => "Hierarchy",
            Token::Swap => "Channel swap",
            Token::ExportFormat => "Export format",
            Token::Folder => "Folder",
            Token::ParentFolder => "Parent folder",
            Token::Counter => "Counter",
            Token::Shot => "Shot in burst",
            Token::ShutterCount => "Shutter count",
            Token::Date => "Date taken",
            Token::Time => "Time taken",
            Token::Year => "Year taken",
            Token::Month => "Month taken",
            Token::Day => "Day taken",
            Token::Weekday => "Weekday taken",
            Token::Hour => "Hour taken",
            Token::Minute => "Minute taken",
            Token::Second => "Second taken",
            Token::Today => "Today's date",
            Token::TodayTime => "Today's time",
            Token::TodayYear => "Today's year",
            Token::TodayMonth => "Today's month",
            Token::TodayDay => "Today's day",
            Token::TodayWeekday => "Today's weekday",
            Token::TodayHour => "Today's hour",
            Token::TodayMinute => "Today's minute",
            Token::TodaySecond => "Today's second",
            Token::Make => "Camera make",
            Token::Model => "Camera model",
            Token::Lens => "Lens",
            Token::Focal => "Focal length",
            Token::Aperture => "Aperture",
            Token::Shutter => "Shutter speed",
            Token::Iso => "ISO",
            Token::Compensation => "Exposure compensation",
            Token::Program => "Exposure program",
            Token::Metering => "Metering",
            Token::Drive => "Drive mode",
            Token::Flash => "Flash",
            Token::WhiteBalance => "White balance",
            Token::Serial => "Camera serial",
            Token::Width => "Width",
            Token::Height => "Height",
            Token::Orientation => "Orientation",
            Token::ColorSpace => "Color space",
            Token::Flag => "Keep or reject",
            Token::Rating => "Rating",
            Token::Color => "Color tag",
            Token::Keywords => "Keywords",
            Token::Author => "Author",
            Token::Copyright => "Copyright",
            Token::Title => "Title",
            Token::Latitude => "Latitude",
            Token::Longitude => "Longitude",
            Token::Altitude => "Altitude",
            Token::RandomMix => "Letters and digits",
            Token::RandomLetters => "Letters",
            Token::RandomDigits => "Digits",
            Token::Uuid => "Unique ID (UUID)",
        }
    }

    pub fn kind(self) -> Kind {
        const DATES: &[&str] =
            &["yyyy-MM-dd", "yyyyMMdd", "yyMMdd", "dd-MM-yyyy", "MM-dd-yyyy", "MMM dd yyyy", "MMMM d, yyyy"];
        match self {
            Token::Counter => Kind::Counter,
            Token::RandomMix | Token::RandomLetters | Token::RandomDigits => Kind::Random,
            Token::Date | Token::Today => Kind::Dated(DATES),
            Token::Time | Token::TodayTime => Kind::Dated(&["HH-mm-ss", "HHmmss", "HH-mm", "HHmm", "h-mm-tt", "HHmmssfff"]),
            Token::Year | Token::TodayYear => Kind::Dated(&["yyyy", "yy"]),
            Token::Month | Token::TodayMonth => Kind::Dated(&["MM", "M", "MMM", "MMMM"]),
            Token::Day | Token::TodayDay => Kind::Dated(&["dd", "d"]),
            Token::Weekday | Token::TodayWeekday => Kind::Dated(&["ddd", "dddd"]),
            Token::Hour | Token::TodayHour => Kind::Dated(&["HH", "H", "hh", "h"]),
            Token::Minute | Token::TodayMinute => Kind::Dated(&["mm", "m"]),
            Token::Second | Token::TodaySecond => Kind::Dated(&["ss", "s"]),
            Token::Rating => Kind::Rating,
            Token::Swap => Kind::Swap,
            _ => Kind::Plain,
        }
    }

    /// Whether it is about the moment the job starts.
    pub fn is_today(self) -> bool {
        (Token::Today as usize..=Token::TodaySecond as usize).contains(&(self as usize))
    }

    /// Whether it only makes sense in a path.
    pub fn is_for_paths(self) -> bool {
        matches!(self, Token::Subfolder | Token::Hierarchy)
    }
}

/// What is the same for all photos of a job: the moment it starts, and where
/// random values start from.
#[derive(Clone, Copy, Debug, Default)]
pub struct Once {
    pub seed: u64,
    pub now: f64,
    /// The channel swap, in UV/IR Convert.
    pub swap: Option<Swap>,
    /// The format of the new files, in Export and UV/IR Convert.
    pub format: Option<Format>,
}

impl Once {
    pub fn new() -> Once {
        Once { seed: new_seed(), now: now(), swap: None, format: None }
    }
}

/// "SONY A" of "E: SONY A".
fn volume_name(title: &str) -> &str {
    let name = title.split_once(": ").map_or(title, |(_, name)| name);
    name.trim_end_matches(':')
}

/// A token with its settings. Each kind of token uses its own ones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chip {
    pub token: Token,
    #[serde(default)]
    pub digits: usize,
    #[serde(default)]
    pub start: i64,
    #[serde(default)]
    pub step: i64,
    #[serde(default)]
    pub length: usize,
    #[serde(default)]
    pub format: String,
    /// Tells two of the same token apart, so that random ones differ.
    #[serde(skip)]
    pub id: u32,
}

impl Chip {
    pub fn new(token: Token) -> Chip {
        let format = match token.kind() {
            Kind::Dated(formats) => formats[0],
            Kind::Rating => "number",
            _ => "",
        };
        Chip { token, digits: 3, start: 1, step: 1, length: 6, format: format.to_owned(), id: 0 }
    }

    /// As it is saved, without what only matters while it is edited.
    pub fn bare(&self) -> Chip {
        Chip { id: 0, ..self.clone() }
    }

    /// Its name, for counters with the first number.
    pub fn label(&self) -> String {
        match self.token {
            Token::Counter => format!("Counter {}", self.count(0)),
            token => token.name().to_owned(),
        }
    }

    fn count(&self, n: usize) -> String {
        let value = self.start.saturating_add((n as i64).saturating_mul(self.step));
        let sign = if value < 0 { "-" } else { "" };
        format!("{sign}{:0digits$}", value.unsigned_abs(), digits = self.digits.clamp(1, 20))
    }

    /// What the token stands for. `n` counts the photos.
    pub fn value(&self, id: usize, photo: &Photo, n: usize, once: Once) -> String {
        let seed = once.seed;
        let m = &*photo.meta;
        let known = |text: &str| if text == "Not recorded" { String::new() } else { text.to_owned() };
        let folder = |up: usize| {
            let name = photo.folder().ancestors().nth(up).and_then(|f| f.file_name());
            name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        };
        let number = |v: Option<u32>| v.map(|v| v.to_string()).unwrap_or_default();
        let tight = |v: Option<String>| v.unwrap_or_default().replace(' ', "");
        let degrees = |v: Option<f64>| v.map(|v| facts::short(v, 5)).unwrap_or_default();
        const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        match self.token {
            Token::Name => stem(&photo.name).to_owned(),
            Token::NumberInName => last_number(stem(&photo.name)).to_owned(),
            Token::Format => facts::format(photo).to_owned(),
            Token::Card => match photo.place.kind {
                Kind_::Folder => String::new(),
                _ => volume_name(&photo.place.name).to_owned(),
            },
            Token::ExportFormat => once.format.map_or("", Format::name).to_owned(),
            Token::Swap => {
                let swap = once.swap.or(m.made.as_ref().and_then(|made| made.swap));
                swap.map(|swap| swap.in_names(&self.format)).unwrap_or_default()
            },
            Token::Hierarchy => {
                let inside = photo.folder().strip_prefix(&photo.place.path).unwrap_or(Path::new(""));
                let parts = inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned());
                parts.collect::<Vec<_>>().join("\\")
            }
            Token::Folder => folder(0),
            Token::ParentFolder => folder(1),
            Token::Counter => self.count(n),
            Token::Shot => number(m.sequence),
            Token::ShutterCount => number(m.shutter_count),
            token if token.is_today() => dated(once.now, &self.format),
            _ if matches!(self.token.kind(), Kind::Dated(_)) => dated(photo.time, &self.format),
            Token::Make => m.make.clone(),
            Token::Model => m.model.clone(),
            Token::Lens => m.lens.clone(),
            Token::Focal => tight(facts::focal(m)),
            Token::Aperture => tight(facts::aperture(m)).replace('/', ""),
            Token::Shutter => tight(facts::shutter(m)),
            Token::Iso => number(m.iso),
            Token::Compensation => tight(m.compensation.map(facts::ev)),
            Token::Program => known(facts::program(m)),
            Token::Metering => known(facts::metering(m)),
            Token::Drive if m.drive == Drive::Bracket => "Bracket".to_owned(),
            Token::Drive => known(m.drive.name()),
            Token::Flash => m.flash.map_or("", |f| if f & 1 == 1 { "On" } else { "Off" }).to_owned(),
            Token::WhiteBalance => known(facts::white_balance(m)),
            Token::Serial => m.serial.clone(),
            Token::Width => m.width.to_string(),
            Token::Height => m.height.to_string(),
            Token::Orientation => facts::orientation(photo).to_owned(),
            Token::ColorSpace => known(facts::color_space(m)),
            Token::Flag => match photo.marks.flag {
                Some(Flag::Keep) => "Keep".to_owned(),
                Some(Flag::Reject) => "Reject".to_owned(),
                None => String::new(),
            },
            Token::Rating if self.format == "words" => match photo.marks.stars {
                0 => "No stars".to_owned(),
                n => facts::count(n as usize, "star"),
            },
            Token::Rating => photo.marks.stars.to_string(),
            Token::Color => photo.marks.tag.map_or("", |t| t.name()).to_owned(),
            Token::Keywords => photo.marks.keywords.join(" "),
            Token::Author => m.author.trim().to_owned(),
            Token::Copyright => m.copyright.trim().to_owned(),
            Token::Title => m.title.trim().to_owned(),
            Token::Latitude => degrees(m.place.map(|p| p.0)),
            Token::Longitude => degrees(m.place.map(|p| p.1)),
            Token::Altitude => m.altitude.map(|a| format!("{}m", a.round())).unwrap_or_default(),
            Token::RandomMix => self.random(id, seed, LETTERS),
            Token::RandomLetters => self.random(id, seed, &LETTERS[..52]),
            Token::RandomDigits => self.random(id, seed, &LETTERS[52..]),
            Token::Uuid => {
                let (a, b) = (scramble(seed, self.id, id, 0), scramble(seed, self.id, id, 1));
                let (c, d) = (a & 0xffff, b >> 62);
                debug_assert!(d < 4);
                format!(
                    "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
                    a >> 32,
                    a >> 16 & 0xffff,
                    c & 0xfff,
                    0x8000 | (b >> 48 & 0x3fff),
                    b & 0xffff_ffff_ffff
                )
            }
            // the dated ones are above
            _ => String::new(),
        }
    }

    fn random(&self, photo: usize, seed: u64, from: &str) -> String {
        let pick = |i: usize| scramble(seed, self.id, photo, i as u64) as usize % from.len();
        (0..self.length.min(64)).map(|i| from.as_bytes()[pick(i)] as char).collect()
    }
}

/// Random numbers that stay the same for a photo while the window is open.
fn scramble(seed: u64, chip: u32, photo: usize, n: u64) -> u64 {
    let mut x = seed;
    for part in [chip as u64, photo as u64, n] {
        x = (x ^ part).wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
    }
    x
}

/// A name without its ending.
pub fn stem(name: &str) -> &str {
    name.rfind('.').filter(|at| *at > 0).map_or(name, |at| &name[..at])
}

fn last_number(text: &str) -> &str {
    let end = text.rfind(|c: char| c.is_ascii_digit()).map_or(0, |at| at + 1);
    let start = text[..end].rfind(|c: char| !c.is_ascii_digit());
    let start = start.map_or(0, |at| at + text[at..].chars().next().map_or(1, char::len_utf8));
    &text[start..end]
}

/// Seconds since 1970 on this computer's clock and in its time zone.
pub fn now() -> f64 {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocalTime(time: *mut [u16; 8]);
        }
        let mut t = [0u16; 8];
        // SAFETY: SYSTEMTIME is eight 16-bit numbers
        unsafe { GetLocalTime(&mut t) };
        let [year, month, _, day, hour, minute, second, _] = t.map(i64::from);
        let days = crate::exif::days_from_date(year, month, day);
        (days * 86400 + hour * 3600 + minute * 60 + second) as f64
    }
    #[cfg(not(windows))]
    {
        crate::system::now() as f64
    }
}

/// A number that differs every time, to start random names from.
fn new_seed() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

/// A time written after a pattern such as "yyyy-MM-dd HH-mm-ss".
pub fn dated(time: f64, pattern: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const DAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    // longer ones first
    const PIECES: [&str; 20] = [
        "yyyy", "yy", "MMMM", "MMM", "MM", "M", "dddd", "ddd", "dd", "d", "HH", "H", "hh", "h", "mm", "m", "ss", "s",
        "fff", "tt",
    ];
    let millis = (time * 1000.0).round() as i64;
    let (days, ms) = (millis.div_euclid(86_400_000), millis.rem_euclid(86_400_000));
    let (year, month, day) = date_from_days(days);
    let (hour, minute, second) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    let hour12 = if hour % 12 == 0 { 12 } else { hour % 12 };
    let month_name = MONTHS[(month - 1).clamp(0, 11) as usize];
    let weekday = DAYS[days.rem_euclid(7) as usize]; // 1970 began on a Thursday
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(next) = rest.chars().next() {
        let Some(piece) = PIECES.iter().find(|p| rest.starts_with(**p)) else {
            out.push(next);
            rest = &rest[next.len_utf8()..];
            continue;
        };
        out += &match *piece {
            "yyyy" => format!("{year:04}"),
            "yy" => format!("{:02}", year.rem_euclid(100)),
            "MMMM" => month_name.to_owned(),
            "MMM" => month_name[..3].to_owned(),
            "MM" => format!("{month:02}"),
            "M" => month.to_string(),
            "dddd" => weekday.to_owned(),
            "ddd" => weekday[..3].to_owned(),
            "dd" => format!("{day:02}"),
            "d" => day.to_string(),
            "HH" => format!("{hour:02}"),
            "H" => hour.to_string(),
            "hh" => format!("{hour12:02}"),
            "h" => hour12.to_string(),
            "mm" => format!("{minute:02}"),
            "m" => minute.to_string(),
            "ss" => format!("{second:02}"),
            "s" => second.to_string(),
            "fff" => format!("{:03}", ms % 1000),
            _ => if hour < 12 { "AM" } else { "PM" }.to_owned(),
        };
        rest = &rest[piece.len()..];
    }
    out
}

/// A part of a name format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Piece {
    Text(String),
    Token(Chip),
}

/// Formats to start from. A `\` makes a folder.
pub fn presets() -> Vec<(&'static str, Vec<Piece>)> {
    let token = |t| Piece::Token(Chip::new(t));
    let text = |t: &str| Piece::Text(t.to_owned());
    let compact = Piece::Token(Chip { format: "HHmmss".to_owned(), ..Chip::new(Token::Time) });
    let four = Piece::Token(Chip { digits: 4, ..Chip::new(Token::Counter) });
    let words = Piece::Token(Chip { format: "words".to_owned(), ..Chip::new(Token::Rating) });
    let (name, date, model) = (token(Token::Name), token(Token::Date), token(Token::Model));
    vec![
        ("Original name", vec![name.clone()]),
        ("Hierarchy", vec![token(Token::Hierarchy), text("\\"), name.clone()]),
        ("Folder per day", vec![date.clone(), text("\\"), name.clone()]),
        ("Folder per rating", vec![words, text("\\"), name.clone()]),
        ("Folder per camera and day", vec![model.clone(), text("\\"), date.clone(), text("\\"), name.clone()]),
        ("Date and time", vec![date.clone(), text("_"), compact, text("_"), token(Token::Counter)]),
        ("Date and original name", vec![date.clone(), text("_"), name]),
        ("Date and counter", vec![date, text("_"), four]),
        ("Camera and original number", vec![model, text("_"), token(Token::NumberInName)]),
    ]
}

/// Whether a format makes folders.
pub fn has_folders(pieces: &[Piece]) -> bool {
    pieces.iter().any(|piece| match piece {
        Piece::Text(text) => text.contains('\\'),
        Piece::Token(chip) => chip.token.is_for_paths(),
    })
}

/// A format in words, such as "[Date taken]_[Original name]".
pub fn in_words(pieces: &[Piece]) -> String {
    let piece = |piece: &Piece| match piece {
        Piece::Text(text) => crate::system::shown(text),
        Piece::Token(chip) => format!("[{}]", chip.token.name()),
    };
    pieces.iter().map(piece).collect()
}

/// Whether two formats give the same names.
pub fn is_same(a: &[Piece], b: &[Piece]) -> bool {
    let bare = |pieces: &[Piece]| -> Vec<Piece> {
        let mut all: Vec<Piece> = Vec::new();
        for piece in pieces {
            match (piece, all.last_mut()) {
                (Piece::Text(text), Some(Piece::Text(last))) => last.push_str(text),
                (Piece::Text(text), _) if text.is_empty() => {}
                (Piece::Text(text), _) => all.push(Piece::Text(text.clone())),
                (Piece::Token(chip), _) => all.push(Piece::Token(chip.bare())),
            }
        }
        all
    };
    bare(a) == bare(b)
}

/// Tokens that none of these photos has a value for.
pub fn dead_tokens(pieces: &[Piece], photos: &[(usize, &Photo)], once: Once) -> Vec<Token> {
    let mut dead = Vec::new();
    for piece in pieces {
        let Piece::Token(chip) = piece else { continue };
        let always = matches!(chip.token.kind(), Kind::Counter | Kind::Random | Kind::Dated(_))
            || matches!(chip.token, Token::Hierarchy | Token::Uuid);
        let is_dead = || photos.iter().all(|(id, photo)| chip.value(*id, photo, 0, once).is_empty());
        if !always && !photos.is_empty() && !dead.contains(&chip.token) && is_dead() {
            dead.push(chip.token);
        }
    }
    dead
}

pub fn about_dead(dead: &[Token]) -> String {
    if dead == [Token::Swap] {
        return "Channel swap is only known in UV/IR Convert, and for files it made since Alpha 21.1".to_owned();
    }
    if dead == [Token::ExportFormat] {
        return "Export format is only known in Export and UV/IR Convert".to_owned();
    }
    let names: Vec<&str> = dead.iter().map(|t| t.name()).collect();
    if names.is_empty() { String::new() } else { format!("None of these photos has a value for {}", names.join(" or ")) }
}

/// What a format makes of a photo: folders, and the name without its ending.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub folders: Vec<String>,
    pub stem: String,
    pub problem: Option<String>,
    /// Whether a folder was left out, because the photo has no value for it.
    pub is_short: bool,
}

/// What is wrong with a format, whatever the photo.
pub fn hollow(pieces: &[Piece]) -> Option<&'static str> {
    let text: String = pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text(text) => text.as_str(),
            Piece::Token(_) => "x",
        })
        .collect();
    let mut parts: Vec<&str> = text.split('\\').map(str::trim).collect();
    let last = parts.pop().unwrap_or_default();
    if parts.iter().any(|part| part.is_empty()) {
        Some("There is an empty folder name")
    } else if last.is_empty() && !parts.is_empty() {
        Some("The name is empty, nothing comes after the last \\")
    } else {
        None
    }
}

/// Where a format puts a photo.
pub fn target(pieces: &[Piece], letters: Letters, id: usize, photo: &Photo, n: usize, once: Once) -> Target {
    let piece = |piece: &Piece| match piece {
        Piece::Text(text) => text.clone(),
        Piece::Token(chip) if chip.token == Token::Hierarchy => chip.value(id, photo, n, once),
        Piece::Token(chip) => allowed(&chip.value(id, photo, n, once)),
    };
    let text: String = pieces.iter().map(piece).collect();
    let mut parts: Vec<&str> = text.split('\\').collect();
    let stem = letters.apply(parts.pop().unwrap_or_default());
    let all = parts.len();
    let folders: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).map(str::to_owned).collect();
    let is_short = folders.len() < all;
    let of_folder = |folder: &String| {
        problem(folder).map(|why| match why {
            NOT_ALLOWED => format!("\"{folder}\" can't be a folder: this name doesn't work on Windows"),
            _ => why
                .replace("The name is empty", "There is an empty folder name")
                .replace("A name", "A folder name")
                .replace("in a name", "in a folder name")
                .replace("The name is too", "A folder name is too"),
        })
    };
    let problem = hollow(pieces)
        .map(str::to_owned)
        .or_else(|| folders.iter().find_map(of_folder))
        .or_else(|| problem(&stem).map(str::to_owned));
    Target { folders, stem, problem, is_short }
}

/// The formats of a token as examples, and what they are examples of if not
/// of this photo: where two would look the same, another date tells more.
pub fn examples(chip: &Chip, id: usize, photo: &Photo, once: Once) -> (Vec<(String, String)>, &'static str) {
    let with = |format: &str| Chip { format: format.to_owned(), ..chip.clone() };
    match chip.token.kind() {
        Kind::Rating => {
            let list = ["number", "words"].map(|f| (f.to_owned(), with(f).value(id, photo, 0, once)));
            (list.into(), "")
        }
        Kind::Swap => {
            let list = ["", "short", "letters", "word"].map(|f| (f.to_owned(), with(f).value(id, photo, 0, once)));
            (if list[0].1.is_empty() { Vec::new() } else { list.into() }, "")
        }
        Kind::Dated(formats) => {
            let list = |value: &dyn Fn(&str) -> String| -> Vec<(String, String)> {
                formats.iter().map(|f| ((*f).to_owned(), value(f))).collect()
            };
            let differ = |list: &[(String, String)]| {
                list.iter().map(|(_, text)| text).collect::<HashSet<_>>().len() == list.len()
            };
            let own = list(&|f| with(f).value(id, photo, 0, once));
            if differ(&own) {
                return (own, "");
            }
            const LATE: f64 = 1_790_514_307.0; // Sunday, 2026-09-27 13:05:07
            const EARLY: f64 = 1_788_944_707.0; // Wednesday, 2026-09-09 09:05:07
            if formats.contains(&"hh") {
                let both = |f: &str| format!("{}, {}", dated(EARLY, f), dated(EARLY + 43_200.0, f));
                return (list(&both), "Example: 9 am, 9 pm");
            }
            let (time, day) = match chip.token {
                Token::Minute | Token::Second | Token::TodayMinute | Token::TodaySecond => (EARLY, "Example: 9:05:07"),
                Token::Month | Token::TodayMonth => (LATE, "Example: September"),
                _ => (EARLY, "Example: September 9"),
            };
            let made = list(&|f| dated(time, f));
            if differ(&made) { (made, day) } else { (own, "") }
        }
        _ => (Vec::new(), ""),
    }
}

/// What happens to the letters of a new name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Letters {
    #[default]
    AsTheyAre,
    Lower,
    Upper,
    First,
    Each,
}

impl Letters {
    pub const ALL: [(Letters, &'static str); 5] = [
        (Letters::AsTheyAre, "As they are"),
        (Letters::Lower, "lowercase"),
        (Letters::Upper, "UPPERCASE"),
        (Letters::First, "First letter"),
        (Letters::Each, "Each Word"),
    ];

    fn apply(self, text: &str) -> String {
        match self {
            Letters::AsTheyAre => text.to_owned(),
            Letters::Lower => text.to_lowercase(),
            Letters::Upper => text.to_uppercase(),
            Letters::First | Letters::Each => {
                let mut out = String::new();
                let mut starts = true;
                for c in text.to_lowercase().chars() {
                    if starts && c.is_alphabetic() {
                        out.extend(c.to_uppercase());
                    } else {
                        out.push(c);
                    }
                    starts = match self {
                        Letters::First => starts && !c.is_alphabetic(),
                        _ => !(c.is_alphanumeric() || c == '\''),
                    };
                }
                out
            }
        }
    }
}

/// How names are searched.
#[derive(Clone, Debug, PartialEq)]
pub struct Search {
    pub text: String,
    pub regex: bool,
    pub every: bool,
    pub match_case: bool,
}

impl Default for Search {
    fn default() -> Self {
        Search { text: String::new(), regex: false, every: true, match_case: false }
    }
}

enum Finder {
    Text(Vec<char>, bool),
    Pattern(Box<Regex>),
}

/// The place found, and those of the groups of a pattern.
type Match = Vec<Option<Range<usize>>>;

impl Search {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// None if the pattern can't be used.
    fn finder(&self) -> Option<Finder> {
        if self.regex {
            let pattern = RegexBuilder::new(&self.text).case_insensitive(!self.match_case).build();
            return pattern.ok().map(|r| Finder::Pattern(Box::new(r)));
        }
        let fold = |c| if self.match_case { c } else { lower(c) };
        Some(Finder::Text(self.text.chars().map(fold).collect(), self.match_case))
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Finder {
    fn find(&self, name: &str, every: bool) -> Vec<Match> {
        let most = if every { usize::MAX } else { 1 };
        match self {
            Finder::Pattern(regex) => {
                let groups = |c: regex_lite::Captures| (0..c.len()).map(|i| c.get(i).map(|m| m.range())).collect();
                let mut found: Vec<Match> = regex.captures_iter(name).take(most).map(groups).collect();
                // "x*" also finds the nothing after the last match
                let end = Some(name.len()..name.len());
                if found.len() > 1 && found.last().is_some_and(|m| m[0] == end) {
                    found.pop();
                }
                found
            }
            Finder::Text(words, match_case) => {
                let chars: Vec<(usize, char)> =
                    name.char_indices().map(|(at, c)| (at, if *match_case { c } else { lower(c) })).collect();
                let at = |i: usize| chars.get(i).map_or(name.len(), |(at, _)| *at);
                let mut found = Vec::new();
                let mut i = 0;
                while i + words.len() <= chars.len() && found.len() < most {
                    if chars[i..i + words.len()].iter().map(|(_, c)| c).eq(words) {
                        found.push(vec![Some(at(i)..at(i + words.len()))]);
                        i += words.len();
                    } else {
                        i += 1;
                    }
                }
                found
            }
        }
    }
}

/// Text with "$1" and the like filled in from what a pattern found.
fn fill_groups(text: &str, name: &str, found: &Match) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out += &rest[..at];
        let after = &rest[at + 1..];
        let digits = after.bytes().take(2).take_while(u8::is_ascii_digit).count();
        // "$12" is group 12, or group 1 and a "2" if there are fewer
        let group = (1..=digits).rev().find_map(|len| {
            let n: usize = after[..len].parse().ok()?;
            (n > 0 && n < found.len()).then_some((n, len))
        });
        let (value, used) = match (after.as_bytes().first(), group) {
            (Some(b'$'), _) => ("$", 1),
            (Some(b'&'), _) => (found[0].clone().map_or("", |r| &name[r]), 1),
            (_, Some((n, len))) => (found[n].clone().map_or("", |r| &name[r]), len),
            _ => ("$", 0),
        };
        out += value;
        rest = &after[used..];
    }
    out + rest
}

/// How all names are made.
pub struct Naming<'a> {
    pub pieces: &'a [Piece],
    pub search: &'a Search,
    pub letters: Letters,
    pub once: Once,
}

/// What becomes of the name of one photo.
#[derive(Clone, Debug)]
pub struct Row {
    pub photo: usize,
    /// The names before and after, without the ending.
    pub old: String,
    pub new: String,
    /// The ending with its dot. It never changes.
    pub ending: String,
    /// Whether the photo is ticked.
    pub on: bool,
    /// What was found in the old name, and what replaced it in the new one.
    pub hits: Vec<Range<usize>>,
    pub put: Vec<Range<usize>>,
    pub problem: Option<&'static str>,
    pub is_twin: bool,
}

impl Row {
    pub fn changes(&self) -> bool {
        self.on && self.new != self.old
    }
}

/// Names that are taken: a folder and a name in lowercase without its ending.
pub type Taken = HashSet<(PathBuf, String)>;

/// Works out the names of these photos. `taken` are those of other files.
/// None if the search pattern can't be used; then no name changes.
pub fn plan(photos: &[(usize, &Photo)], skip: &HashSet<usize>, naming: &Naming, taken: &Taken) -> (Vec<Row>, bool) {
    let search = naming.search;
    let finder = if search.is_empty() { None } else { search.finder() };
    let is_usable = search.is_empty() || finder.is_some();
    let mut n = 0;
    let mut rows = Vec::with_capacity(photos.len());
    for (id, photo) in photos {
        let old = stem(&photo.name).to_owned();
        let mut row = Row {
            photo: *id,
            new: old.clone(),
            ending: photo.name[old.len()..].to_owned(),
            on: !skip.contains(id),
            hits: Vec::new(),
            put: Vec::new(),
            problem: None,
            is_twin: false,
            old,
        };
        let found = finder.as_ref().map(|f| f.find(&row.old, search.every)).unwrap_or_default();
        row.hits = found.iter().filter_map(|m| m[0].clone()).filter(|r| !r.is_empty()).collect();
        let text = |matched: Option<&Match>| -> String {
            let piece = |piece: &Piece| match (piece, matched) {
                (Piece::Text(text), Some(matched)) if search.regex => fill_groups(text, &row.old, matched),
                (Piece::Text(text), _) => text.clone(),
                (Piece::Token(chip), _) => allowed(&chip.value(*id, photo, n, naming.once)),
            };
            naming.pieces.iter().map(piece).collect()
        };
        if row.on && is_usable {
            if search.is_empty() {
                if !naming.pieces.is_empty() {
                    row.new = naming.letters.apply(&text(None));
                }
                n += 1;
            } else if !found.is_empty() {
                let mut new = String::new();
                let mut put = Vec::new();
                let mut at = 0;
                for matched in &found {
                    let Some(range) = matched[0].clone() else { continue };
                    new += &row.old[at..range.start];
                    let start = new.len();
                    new += &text(Some(matched));
                    if new.len() > start {
                        put.push(start..new.len());
                    }
                    at = range.end;
                }
                new += &row.old[at..];
                row.new = naming.letters.apply(&new);
                if row.new.len() == new.len() {
                    row.put = put.into_iter().filter(|r| row.new.get(r.clone()).is_some()).collect();
                }
                n += 1;
            }
            row.problem = problem(&row.new);
        }
        rows.push(row);
    }

    let mut uses: HashMap<(PathBuf, String), usize> = HashMap::new();
    let key = |i: usize, name: &str| (photos[i].1.folder().to_owned(), name.to_lowercase());
    for (i, row) in rows.iter().enumerate() {
        *uses.entry(key(i, &row.new)).or_default() += 1;
    }
    for (i, row) in rows.iter_mut().enumerate() {
        let key = key(i, &row.new);
        if row.changes() && row.problem.is_none() && (uses[&key] > 1 || taken.contains(&key)) {
            row.problem = Some("Another photo has this name");
            row.is_twin = true;
        }
    }
    (rows, is_usable)
}

const NOT_ALLOWED: &str =
    if cfg!(windows) || cfg!(test) { "Windows doesn't allow this name" } else { "This name only works on a Mac, not on Windows" };
const FORBIDDEN: &str = "\\/:*?\"<>|";

/// A value from a photo can hold signs that Windows doesn't allow.
fn allowed(value: &str) -> String {
    value.chars().map(|c| if FORBIDDEN.contains(c) || c.is_control() { '-' } else { c }).collect()
}

fn problem(name: &str) -> Option<&'static str> {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let first = name.split('.').next().unwrap_or(name).trim_end().to_lowercase();
    let is_port = |p: &str| first.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if name.trim().is_empty() {
        Some("The name is empty")
    } else if name.chars().any(|c| FORBIDDEN.contains(c) || c.is_control()) {
        Some("Not allowed in a name: \\ / : * ? \" < > |")
    } else if name.starts_with(' ') || name.ends_with(['.', ' ']) {
        Some("A name can't start or end with a space, or end with a dot")
    } else if DEVICES.contains(&first.as_str()) || is_port("com") || is_port("lpt") {
        Some(NOT_ALLOWED)
    } else if name.starts_with('.') {
        Some("A name can't start with a dot")
    } else if name.chars().count() > 200 {
        Some("The name is too long")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::tests::photo;
    use crate::marks::Marks;
    use std::sync::Arc;

    // Sunday, 2026-12-27 13:21:53.250
    const TIME: f64 = 1_798_377_713.25;

    fn token(token: Token) -> Piece {
        Piece::Token(Chip::new(token))
    }

    fn text(text: &str) -> Piece {
        Piece::Text(text.to_owned())
    }

    fn search(text: &str) -> Search {
        Search { text: text.to_owned(), ..Search::default() }
    }

    fn rows(names: &[&str], pieces: &[Piece], search: &Search, letters: Letters) -> Vec<Row> {
        let photos: Vec<Photo> = names.iter().map(|n| photo(n, TIME, Marks::default())).collect();
        let list: Vec<(usize, &Photo)> = photos.iter().enumerate().collect();
        let naming = Naming { pieces, search, letters, once: Once { seed: 7, ..Once::default() } };
        plan(&list, &HashSet::new(), &naming, &Taken::new()).0
    }

    fn new_names(names: &[&str], pieces: &[Piece], search: &Search) -> Vec<String> {
        let rows = rows(names, pieces, search, Letters::AsTheyAre);
        rows.into_iter().map(|r| r.new + &r.ending).collect()
    }

    #[test]
    fn dates_follow_their_pattern() {
        for (pattern, expected) in [
            ("yyyy-MM-dd", "2026-12-27"),
            ("yyMMdd", "261227"),
            ("MMMM d, yyyy", "December 27, 2026"),
            ("dddd ddd", "Sunday Sun"),
            ("HH-mm-ss.fff", "13-21-53.250"),
            ("h-mm-tt", "1-21-PM"),
        ] {
            assert_eq!(dated(TIME, pattern), expected);
        }
        assert_eq!(dated(0.0, "ddd h tt"), "Thu 12 AM");
    }

    #[test]
    fn tokens_make_whole_names() {
        let of = |name: &str| presets().into_iter().find(|(n, _)| *n == name).unwrap().1;
        let [original, time, date] = ["Original name", "Date and time", "Date and original name"].map(of);
        let none = Search::default();
        assert_eq!(new_names(&["DSC1.ARW"], &original, &none), ["DSC1.ARW"]);
        assert_eq!(new_names(&["DSC1.ARW"], &date, &none), ["2026-12-27_DSC1.ARW"]);
        let names = new_names(&["a.ARW", "b.jpg"], &time, &none);
        assert_eq!(names, ["2026-12-27_132153_001.ARW", "2026-12-27_132153_002.jpg"]);
        // without a format nothing changes
        assert_eq!(new_names(&["a.ARW"], &[], &none), ["a.ARW"]);
        assert_eq!(new_names(&["a.b.ARW"], &[token(Token::Name)], &none), ["a.b.ARW"]);
        assert_eq!(new_names(&["X12_034z.ARW"], &[token(Token::NumberInName)], &none), ["034.ARW"]);
    }

    #[test]
    fn counters_and_random_parts() {
        let counter = |start, step| Piece::Token(Chip { digits: 4, start, step, ..Chip::new(Token::Counter) });
        let none = Search::default();
        assert_eq!(new_names(&["a.ARW", "b.ARW"], &[counter(10, 5)], &none), ["0010.ARW", "0015.ARW"]);
        assert_eq!(new_names(&["a.ARW", "b.ARW"], &[counter(0, -1)], &none), ["0000.ARW", "-0001.ARW"]);
        // photos without a match don't count
        let found = new_names(&["a.ARW", "b.ARW", "aa.ARW"], &[counter(1, 1)], &search("a"));
        assert_eq!(found, ["0001.ARW", "b.ARW", "00020002.ARW"]);

        let random = [token(Token::RandomMix), text("-"), token(Token::Uuid)];
        let names = new_names(&["a.ARW", "b.ARW"], &random, &none);
        assert_ne!(names[0], names[1]);
        assert_eq!(names, new_names(&["a.ARW", "b.ARW"], &random, &none));
        assert_eq!((names[0].len(), &names[0][21..22]), (6 + 1 + 36 + 4, "4"));
    }

    #[test]
    fn values_with_forbidden_signs_are_made_to_fit() {
        let mut p = photo("a.ARW", TIME, Marks::default());
        let m = Arc::get_mut(&mut p.meta).unwrap();
        (m.exposure, m.aperture, m.focal, m.iso) = (Some(0.005), Some(3.5), Some(45.0), Some(100));
        (m.copyright, m.place) = ("2026: me?".into(), Some((-35.5, 139.25)));
        let value = |token| {
            let naming = Naming {
                pieces: &[self::token(token)],
                search: &Search::default(),
                letters: Letters::AsTheyAre,
                once: Once::default(),
            };
            plan(&[(0, &p)], &HashSet::new(), &naming, &Taken::new()).0.remove(0).new
        };
        let camera = [Token::Shutter, Token::Aperture, Token::Focal, Token::Iso].map(value);
        assert_eq!(camera, ["1-200s", "f3.5", "45mm", "100"]);
        assert_eq!([Token::Copyright, Token::Latitude, Token::Longitude].map(value), ["2026- me-", "-35.5", "139.25"]);
    }

    #[test]
    fn a_channel_swap_has_four_lengths() {
        let mut p = photo("a.tif", TIME, Marks::default());
        let chip = |format: &str| Chip { format: format.into(), ..Chip::new(Token::Swap) };
        let all = |p: &Photo, once: Once| ["", "short", "letters", "word"].map(|f| chip(f).value(0, p, 0, once));
        assert_eq!(all(&p, Once::default()), ["", "", "", ""]);
        // from the page, or else from what the file says
        let once = Once { swap: Some(Swap::RedBlue), ..Once::default() };
        assert_eq!(all(&p, once), ["RB_Swapped", "RB_Swap", "RB", "Swapped"]);
        let made = crate::xmp::Made { swap: Some(Swap::Backward), ..Default::default() };
        Arc::get_mut(&mut p.meta).unwrap().made = Some(made);
        assert_eq!(all(&p, Once::default()), ["RBG_Rotated", "RBG_Rot", "RBG", "Rotated"]);
        assert!(dead_tokens(&[Piece::Token(chip(""))], &[(0, &p)], Once::default()).is_empty());
    }

    #[test]
    fn the_export_format_is_known_where_files_are_made() {
        let p = photo("a.arw", TIME, Marks::default());
        let chip = Chip::new(Token::ExportFormat);
        assert_eq!(chip.value(0, &p, 0, Once { format: Some(Format::Tiff), ..Once::default() }), "TIFF");
        assert_eq!(dead_tokens(&[Piece::Token(chip)], &[(0, &p)], Once::default()), [Token::ExportFormat]);
    }

    #[test]
    fn text_is_replaced() {
        let names = ["IMG_2026_001.ARW", "img_x.arw"];
        assert_eq!(new_names(&names, &[text("-")], &search("_")), ["IMG-2026-001.ARW", "img-x.arw"]);
        let first = Search { every: false, ..search("_") };
        assert_eq!(new_names(&names, &[text("-")], &first), ["IMG-2026_001.ARW", "img-x.arw"]);
        assert_eq!(new_names(&names, &[text("A")], &search("img")), ["A_2026_001.ARW", "A_x.arw"]);
        let exact = Search { match_case: true, ..search("img") };
        assert_eq!(new_names(&names, &[text("A")], &exact), ["IMG_2026_001.ARW", "A_x.arw"]);
        // nothing to put in takes the text out; the ending is not searched
        assert_eq!(new_names(&names, &[], &search("img_")), ["2026_001.ARW", "x.arw"]);
        assert_eq!(new_names(&names, &[text("A")], &search("arw")), names);
        assert_eq!(new_names(&["Äb.ARW"], &[text("u$1")], &search("ä")), ["u$1b.ARW"]);
    }

    #[test]
    fn patterns_are_replaced_with_their_groups() {
        let regex = |text: &str| Search { regex: true, ..search(text) };
        let one = |pattern: &str, to: &[Piece]| new_names(&["IMG_2026_001.ARW"], to, &regex(pattern)).remove(0);
        assert_eq!(one(r"(\d+)_(\d+)", &[text("$2_$1")]), "IMG_001_2026.ARW");
        assert_eq!(one(r"img", &[text("[$&]$$$1$")]), "[IMG]$$1$_2026_001.ARW");
        assert_eq!(one(r"(2026)", &[text("$12")]), "IMG_20262_001.ARW");
        assert_eq!(one(r"^", &[text("A")]), "AIMG_2026_001.ARW");
        assert_eq!(one(r".*", &[token(Token::Counter)]), "001.ARW");
        assert_eq!(one(r"(x)?_", &[text("$1-")]), "IMG-2026-001.ARW");

        let photos = [photo("a.ARW", TIME, Marks::default())];
        let naming = Naming { pieces: &[text("b")], search: &regex("(["), letters: Letters::AsTheyAre, once: Once::default() };
        let (rows, usable) = plan(&[(0, &photos[0])], &HashSet::new(), &naming, &Taken::new());
        assert!(!usable && !rows[0].changes());
    }

    #[test]
    fn what_is_found_and_put_in_is_known() {
        let row = rows(&["DSC00200.ARW"], &[text("AB")], &search("00"), Letters::AsTheyAre).remove(0);
        assert_eq!((row.new.as_str(), row.hits, row.put), ("DSCAB2AB", vec![3..5, 6..8], vec![3..5, 6..8]));
        // not searching: nothing is highlighted
        let row = rows(&["DSC1.ARW"], &[text("AB")], &Search::default(), Letters::AsTheyAre).remove(0);
        assert!(row.hits.is_empty() && row.put.is_empty());
    }

    #[test]
    fn letters_change_only_in_the_name() {
        let name = |letters| {
            let row = rows(&["dsc.arw"], &[text("the CAT's 1st ride")], &Search::default(), letters).remove(0);
            row.new + &row.ending
        };
        assert_eq!(name(Letters::Upper), "THE CAT'S 1ST RIDE.arw");
        assert_eq!(name(Letters::Lower), "the cat's 1st ride.arw");
        assert_eq!(name(Letters::First), "The cat's 1st ride.arw");
        assert_eq!(name(Letters::Each), "The Cat's 1st Ride.arw");
        // with a search, names without a match stay as they are
        let rows = rows(&["dsc.arw", "x.arw"], &[text("a")], &search("d"), Letters::Upper);
        assert_eq!([&rows[0].new, &rows[1].new], ["ASC", "x"]);
    }

    #[test]
    fn names_that_cannot_be_used_are_told() {
        for name in ["", " a", "a.", "a ", "a/b", "CON", "com1.x", "a\tb", ".a"] {
            assert!(problem(name).is_some(), "{name}");
        }
        for name in ["a", "a.b", "console", "com10", "日本 1", "lptx"] {
            assert_eq!(problem(name), None, "{name}");
        }
        let twins = rows(&["a.ARW", "b.ARW"], &[text("Kart")], &Search::default(), Letters::AsTheyAre);
        assert!(twins.iter().all(|r| r.is_twin && r.problem.is_some()));

        let photos = [photo("a.ARW", TIME, Marks::default()), photo("b.ARW", TIME, Marks::default())];
        let list = [(0, &photos[0]), (1, &photos[1])];
        let with = |to: &str, from: &str, skip: &[usize], taken: &[&str]| {
            let naming = Naming { pieces: &[text(to)], search: &search(from), letters: Letters::AsTheyAre, once: Once::default() };
            let taken = taken.iter().map(|t| (photos[0].folder().to_owned(), (*t).to_owned())).collect();
            let skip = skip.iter().copied().collect();
            plan(&list, &skip, &naming, &taken).0.iter().filter(|r| r.is_twin).count()
        };
        assert_eq!(with("c", "a", &[], &[]), 0);
        assert_eq!(with("C", "a", &[], &["c"]), 1);
        assert_eq!(with("B", "a", &[], &[]), 1); // b keeps its name
        assert_eq!(with("b", "a", &[1], &[]), 1); // also when it is not ticked
        assert_eq!(with("A", "a", &[], &[]), 0); // only the letter case changes
    }

    #[test]
    fn formats_make_folders() {
        let mut p = photo("DSC1.ARW", TIME, Marks { stars: 3, ..Marks::default() });
        p.files.main = PathBuf::from("/card/DCIM/100MSDCF/DSC1.ARW");
        p.place = Arc::new(crate::places::Place {
            path: "/card/DCIM".into(),
            name: "E: SONY A".into(),
            kind: Kind_::Card,
            ..Default::default()
        });
        let path = |pieces: &[Piece]| {
            let t = target(pieces, Letters::AsTheyAre, 0, &p, 0, Once::default());
            (t.folders.join("|"), t.stem, t.problem, t.is_short)
        };
        let of = |name: &str| presets().into_iter().find(|(n, _)| *n == name).unwrap().1;
        let fine = |folders: &str, stem: &str| (folders.to_owned(), stem.to_owned(), None, false);
        assert_eq!(path(&of("Hierarchy")), fine("100MSDCF", "DSC1"));
        assert_eq!(path(&of("Folder per rating")), fine("3 stars", "DSC1"));
        assert_eq!(path(&[token(Token::Card), text("\\a b\\x")]), fine("SONY A|a b", "x"));
        // a folder without a value is left out
        let (folders, _, problem, is_short) = path(&[token(Token::Color), text("\\"), token(Token::Name)]);
        assert_eq!((folders.as_str(), problem, is_short), ("", None, true));
        for (bad, why) in [
            ("a\\\\b", "There is an empty folder name"),
            ("\\b", "There is an empty folder name"),
            ("a\\", "nothing comes after"),
            ("con\\b", "\"con\" can't be a folder"),
            ("a.\\b", "A folder name can't start"),
            ("a?\\b", "Not allowed in a folder name"),
        ] {
            let problem = path(&[text(bad)]).2.unwrap_or_default();
            assert!(problem.contains(why), "{bad}: {problem}");
        }
        assert!(has_folders(&of("Hierarchy")) && !has_folders(&of("Date and time")));
    }

    #[test]
    fn tokens_without_a_value_for_any_photo_are_dead() {
        let photos = [photo("a.ARW", TIME, Marks::default()), photo("b.ARW", TIME, Marks::default())];
        let list: Vec<(usize, &Photo)> = photos.iter().enumerate().collect();
        let pieces = [token(Token::Color), token(Token::Counter), token(Token::Hierarchy), token(Token::Rating)];
        assert_eq!(dead_tokens(&pieces, &list, Once::default()), [Token::Color]);
        assert_eq!(about_dead(&[Token::Color]), "None of these photos has a value for Color tag");
        assert!(dead_tokens(&pieces, &[], Once::default()).is_empty());
    }

    #[test]
    fn examples_tell_formats_apart() {
        let p = photo("a.ARW", TIME, Marks::default());
        let of = |token| examples(&Chip::new(token), 0, &p, Once { now: TIME, ..Once::default() });
        assert_eq!(of(Token::Date).1, "");
        // 13:21 and 1:21 differ, but HH and H look the same
        assert_eq!(of(Token::Hour).1, "Example: 9 am, 9 pm");
        assert_eq!(of(Token::Hour).0[2], ("hh".to_owned(), "09, 09".to_owned()));
        for token in PARTS.iter().flat_map(|(_, tokens)| *tokens) {
            let (list, _) = of(*token);
            let texts: HashSet<&String> = list.iter().map(|(_, text)| text).collect();
            assert_eq!(texts.len(), list.len(), "{token:?} {list:?}");
        }
        assert_eq!(dated(1_790_514_307.0, "yyyy-MM-dd HH-mm-ss"), "2026-09-27 13-05-07");
        assert_eq!(dated(1_788_944_707.0, "yyyy-MM-dd HH-mm-ss"), "2026-09-09 09-05-07");
    }
}
