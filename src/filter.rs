//! Which photos are shown. The panel and the Advanced popup share one list of
//! rules: a tick in the panel is a rule of the kind "is any of".

use std::cmp::Ordering;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::facts;
use crate::marks::Tag;
use crate::photo::Photo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Attr {
    Name,
    Mark,
    Rating,
    Color,
    Date,
    Time,
    Keywords,
    Format,
    Size,
    Camera,
    Lens,
    Focal,
    Aperture,
    Shutter,
    Iso,
    Compensation,
    Program,
    Metering,
    Flash,
    WhiteBalance,
    Orientation,
    Place,
    /// Which of the open folders it is from.
    Source,
    /// Whether two of them have it.
    Twins,
}

/// How values of an attribute compare.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Date,
    Time,
    /// One of a few values.
    Choice,
}

impl Attr {
    /// Those the panel can show, in their first order.
    pub const PANEL: [Attr; 19] = [
        Attr::Mark,
        Attr::Rating,
        Attr::Color,
        Attr::Date,
        Attr::Keywords,
        Attr::Format,
        Attr::Camera,
        Attr::Lens,
        Attr::Focal,
        Attr::Aperture,
        Attr::Shutter,
        Attr::Iso,
        Attr::Compensation,
        Attr::Program,
        Attr::Metering,
        Attr::Flash,
        Attr::WhiteBalance,
        Attr::Orientation,
        Attr::Place,
    ];
    /// Those a rule can be about.
    pub const RULES: [Attr; 22] = [
        Attr::Name,
        Attr::Keywords,
        Attr::Rating,
        Attr::Color,
        Attr::Mark,
        Attr::Date,
        Attr::Time,
        Attr::Format,
        Attr::Size,
        Attr::Camera,
        Attr::Lens,
        Attr::Focal,
        Attr::Aperture,
        Attr::Shutter,
        Attr::Iso,
        Attr::Compensation,
        Attr::Orientation,
        Attr::Program,
        Attr::Metering,
        Attr::Flash,
        Attr::WhiteBalance,
        Attr::Place,
    ];
    /// Those that only say something with several folders open.
    pub const EXTRAS: [Attr; 2] = [Attr::Source, Attr::Twins];
    pub const SHOWN_FIRST: [Attr; 6] =
        [Attr::Mark, Attr::Rating, Attr::Color, Attr::Date, Attr::Keywords, Attr::Format];

    pub fn name(self) -> &'static str {
        match self {
            Attr::Name => "File name",
            Attr::Mark => "Mark",
            Attr::Rating => "Rating",
            Attr::Color => "Color tag",
            Attr::Date => "Date",
            Attr::Time => "Time",
            Attr::Keywords => "Keywords",
            Attr::Format => "Format",
            Attr::Size => "File size (MB)",
            Attr::Camera => "Camera",
            Attr::Lens => "Lens",
            Attr::Focal => "Focal length",
            Attr::Aperture => "Aperture",
            Attr::Shutter => "Shutter speed",
            Attr::Iso => "ISO",
            Attr::Compensation => "Exposure compensation",
            Attr::Program => "Exposure program",
            Attr::Metering => "Metering",
            Attr::Flash => "Flash",
            Attr::WhiteBalance => "White balance",
            Attr::Orientation => "Orientation",
            Attr::Place => "Place",
            Attr::Source => "Card or folder",
            Attr::Twins => "Copies",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Attr::Name | Attr::Keywords | Attr::Camera | Attr::Lens => Kind::Text,
            Attr::Rating
            | Attr::Size
            | Attr::Focal
            | Attr::Aperture
            | Attr::Shutter
            | Attr::Iso
            | Attr::Compensation => Kind::Number,
            Attr::Date => Kind::Date,
            Attr::Time => Kind::Time,
            _ => Kind::Choice,
        }
    }

    fn has_choices(self) -> bool {
        !matches!(self, Attr::Name | Attr::Time | Attr::Size)
    }

    /// What to type, shown in the empty field.
    pub fn example(self) -> &'static str {
        match self {
            Attr::Rating => "0 to 5",
            Attr::Size => "MB",
            Attr::Focal => "mm",
            Attr::Aperture => "2.8",
            Attr::Shutter => "1/200",
            Attr::Iso => "400",
            Attr::Compensation => "EV",
            Attr::Date => "2026-12-31",
            Attr::Time => "18:30",
            _ => "Text",
        }
    }

    /// The values that always show in the panel, also without photos.
    fn fixed(self) -> Vec<String> {
        let list = |l: &[&str]| l.iter().map(|v| (*v).to_owned()).collect();
        match self {
            Attr::Mark => list(&["Kept", "Rejected", "Undecided"]),
            Attr::Rating => (0..=5).rev().map(facts::stars).collect(),
            Attr::Color => Tag::ALL.iter().map(|t| t.name().to_owned()).chain(["None".to_owned()]).collect(),
            _ => Vec::new(),
        }
    }

    /// The values of a photo as the panel shows them.
    pub fn values(self, photo: &Photo) -> Vec<String> {
        let m = &*photo.meta;
        let or = |v: Option<String>| v.unwrap_or_else(|| "Not recorded".to_owned());
        vec![match self {
            Attr::Mark => facts::flag(&photo.marks).to_owned(),
            Attr::Rating => facts::stars(photo.marks.stars),
            Attr::Color => photo.marks.tag.map_or("None", |t| t.name()).to_owned(),
            Attr::Date => facts::date_name(facts::date(photo)),
            Attr::Keywords if photo.marks.keywords.is_empty() => "No keywords".to_owned(),
            Attr::Keywords => return photo.marks.keywords.clone(),
            Attr::Format => facts::format(photo).to_owned(),
            Attr::Camera => facts::or_unknown(&m.model).to_owned(),
            Attr::Lens => facts::or_unknown(&m.lens).to_owned(),
            Attr::Focal => or(facts::focal(m)),
            Attr::Aperture => or(facts::aperture(m)),
            Attr::Shutter => or(facts::shutter(m)),
            Attr::Iso => or(facts::iso(m)),
            Attr::Compensation => or(m.compensation.map(facts::ev)),
            Attr::Program => facts::program(m).to_owned(),
            Attr::Metering => facts::metering(m).to_owned(),
            Attr::Flash => facts::flash(m).to_owned(),
            Attr::WhiteBalance => facts::white_balance(m).to_owned(),
            Attr::Orientation => facts::orientation(photo).to_owned(),
            Attr::Place => if m.place.is_some() { "Has a place" } else { "No place" }.to_owned(),
            Attr::Source => photo.place.name.clone(),
            Attr::Twins => if photo.has_twin { "On two cards" } else { "On one card" }.to_owned(),
            Attr::Name | Attr::Time | Attr::Size => return Vec::new(),
        }]
    }

    fn number(self, photo: &Photo) -> Option<f64> {
        let m = &*photo.meta;
        match self {
            Attr::Rating => Some(photo.marks.stars as f64),
            Attr::Size => Some((photo.bytes as f64 / 1e6).round()),
            Attr::Focal => m.focal,
            Attr::Aperture => m.aperture,
            Attr::Shutter => m.exposure,
            Attr::Iso => m.iso.map(|i| i as f64),
            Attr::Compensation => m.compensation,
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Op {
    Contains,
    ContainsNot,
    Is,
    IsNot,
    Starts,
    Ends,
    More,
    AtLeast,
    Less,
    AtMost,
    AnyOf,
    NoneOf,
}

impl Op {
    pub fn all_for(attr: Attr) -> Vec<(Op, &'static str)> {
        let mut ops = match attr.kind() {
            Kind::Text => vec![
                (Op::Contains, "contains"),
                (Op::ContainsNot, "does not contain"),
                (Op::Is, "is exactly"),
                (Op::IsNot, "is not"),
                (Op::Starts, "starts with"),
                (Op::Ends, "ends with"),
            ],
            Kind::Number => vec![
                (Op::Is, "equal to"),
                (Op::IsNot, "not equal to"),
                (Op::More, "greater than"),
                (Op::AtLeast, "greater or equal"),
                (Op::Less, "less than"),
                (Op::AtMost, "less or equal"),
            ],
            Kind::Date => vec![
                (Op::Is, "is on"),
                (Op::IsNot, "is not on"),
                (Op::More, "after"),
                (Op::AtLeast, "on or after"),
                (Op::Less, "before"),
                (Op::AtMost, "on or before"),
            ],
            Kind::Time => vec![(Op::More, "after"), (Op::Less, "before")],
            Kind::Choice => Vec::new(),
        };
        if attr.has_choices() {
            ops.extend([(Op::AnyOf, "is any of"), (Op::NoneOf, "is none of")]);
        }
        ops
    }

    pub fn is_choice(self) -> bool {
        matches!(self, Op::AnyOf | Op::NoneOf)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub attr: Attr,
    pub op: Op,
    pub text: String,
    /// For "is any of" and "is none of".
    pub choices: Vec<String>,
    /// Whether the popup shows the choices.
    #[serde(skip)]
    pub open: bool,
}

impl Rule {
    pub fn new(attr: Attr) -> Rule {
        Rule { attr, op: Op::all_for(attr)[0].0, text: String::new(), choices: Vec::new(), open: true }
    }

    /// Changes what the rule is about, keeping what still makes sense.
    pub fn set_attr(&mut self, attr: Attr) {
        let same_kind = self.attr.kind() == attr.kind() && !self.op.is_choice();
        if same_kind && Op::all_for(attr).iter().any(|(op, _)| *op == self.op) {
            self.attr = attr;
        } else {
            *self = Rule::new(attr);
        }
    }

    pub fn set_op(&mut self, op: Op) {
        if op.is_choice() && !self.op.is_choice() {
            self.open = true;
        } else if !op.is_choice() && self.op.is_choice() {
            self.text = match (self.attr.kind(), self.choices.first()) {
                (Kind::Text, Some(choice)) => choice.clone(),
                (Kind::Number, Some(choice)) => {
                    choice.trim_start_matches("ISO ").trim_end_matches(" stars").trim_end_matches(" star").to_owned()
                }
                _ => String::new(),
            };
        }
        self.op = op;
    }

    /// Whether the rule has a value that makes sense. Others don't count yet.
    pub fn is_whole(&self) -> bool {
        if self.op.is_choice() {
            return !self.choices.is_empty();
        }
        match self.attr.kind() {
            Kind::Number => number(&self.text).is_some(),
            Kind::Date => date(&self.text).is_some(),
            Kind::Time => time(&self.text).is_some(),
            _ => !self.text.trim().is_empty(),
        }
    }

    fn matches(&self, photo: &Photo) -> bool {
        if self.op.is_choice() {
            let any = self.attr.values(photo).iter().any(|v| self.choices.contains(v));
            return any == (self.op == Op::AnyOf);
        }
        let order = match self.attr.kind() {
            Kind::Text | Kind::Choice => return self.matches_text(photo),
            Kind::Number => {
                let Some(value) = self.attr.number(photo) else { return self.op == Op::IsNot };
                let wanted = number(&self.text).unwrap_or(f64::NAN);
                // cameras save rounded values, so 1/200 can be 0.005004
                if (value - wanted).abs() <= wanted.abs() * 0.002 + 1e-9 {
                    Some(Ordering::Equal)
                } else {
                    value.partial_cmp(&wanted)
                }
            }
            Kind::Date => date(&self.text).map(|d| facts::date(photo).cmp(&d)),
            Kind::Time => time(&self.text).map(|t| (photo.time.rem_euclid(86400.0) as i64).cmp(&t)),
        };
        match self.op {
            Op::Is => order == Some(Ordering::Equal),
            Op::IsNot => order != Some(Ordering::Equal),
            Op::More => order == Some(Ordering::Greater),
            Op::AtLeast => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
            Op::Less => order == Some(Ordering::Less),
            Op::AtMost => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            _ => false,
        }
    }

    fn matches_text(&self, photo: &Photo) -> bool {
        let values = match self.attr {
            Attr::Name => vec![photo.name.clone()],
            Attr::Keywords => photo.marks.keywords.clone(),
            _ => self.attr.values(photo),
        };
        let wanted = self.text.trim().to_lowercase();
        let any = |test: &dyn Fn(&str) -> bool| values.iter().any(|v| test(&v.to_lowercase()));
        match self.op {
            Op::Contains => any(&|v| v.contains(&wanted)),
            Op::ContainsNot => !any(&|v| v.contains(&wanted)),
            Op::Is => any(&|v| v == wanted),
            Op::IsNot => !any(&|v| v == wanted),
            Op::Starts => any(&|v| v.starts_with(&wanted)),
            Op::Ends => any(&|v| v.ends_with(&wanted)),
            _ => false,
        }
    }
}

/// A typed number, also as "1/200", "f/2.8", "45 mm" or "-0,7".
fn number(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase().replace(',', ".").replace('−', "-");
    let text = text.trim_start_matches("f/").trim_start_matches("iso");
    let text = ["mm", "mb", "ev", "s"].iter().find_map(|unit| text.strip_suffix(unit)).unwrap_or(text);
    let parse = |t: &str| t.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    match text.split_once('/') {
        Some((a, b)) => Some(parse(a)? / parse(b).filter(|b| *b != 0.0)?),
        None => parse(text),
    }
}

fn date(text: &str) -> Option<(i64, i64, i64)> {
    let parts: Vec<i64> = text.trim().split(['-', '/', '.']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [y @ 1900..=9999, m @ 1..=12, d @ 1..=31] => Some((y, m, d)),
        _ => None,
    }
}

fn time(text: &str) -> Option<i64> {
    let parts: Vec<i64> = text.trim().split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [h @ 0..=23, m @ 0..=59] => Some(h * 3600 + m * 60),
        [h @ 0..=23, m @ 0..=59, s @ 0..=59] => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filters {
    pub text: String,
    pub rules: Vec<Rule>,
    /// Whether photos have to match all rules, or only one.
    pub match_all: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Filters { text: String::new(), rules: Vec::new(), match_all: true }
    }
}

impl Filters {
    pub fn is_on(&self) -> bool {
        !self.text.trim().is_empty() || self.rules.iter().any(Rule::is_whole)
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.rules.clear();
    }

    pub fn pass(&self, photo: &Photo) -> bool {
        let text = self.text.trim().to_lowercase();
        let found = |t: &str| t.to_lowercase().contains(&text);
        if !text.is_empty() && !found(&photo.name) && !photo.marks.keywords.iter().any(|k| found(k)) {
            return false;
        }
        let mut rules = self.rules.iter().filter(|r| r.is_whole()).peekable();
        if rules.peek().is_none() {
            true
        } else if self.match_all {
            rules.all(|r| r.matches(photo))
        } else {
            rules.any(|r| r.matches(photo))
        }
    }

    /// The rule that the panel shows as ticks.
    fn panel_rule(&self, attr: Attr) -> Option<usize> {
        self.rules.iter().position(|r| r.attr == attr && r.op == Op::AnyOf && r.is_whole())
    }

    pub fn ticks(&self, attr: Attr) -> &[String] {
        self.panel_rule(attr).map_or(&[], |i| &self.rules[i].choices)
    }

    pub fn flip(&mut self, attr: Attr, value: &str) {
        let Some(i) = self.panel_rule(attr) else {
            let rule = Rule { op: Op::AnyOf, choices: vec![value.to_owned()], open: false, ..Rule::new(attr) };
            self.rules.push(rule);
            return;
        };
        let choices = &mut self.rules[i].choices;
        match choices.iter().position(|c| c == value) {
            Some(at) => {
                choices.remove(at);
            }
            None => choices.push(value.to_owned()),
        }
        if choices.is_empty() {
            self.rules.remove(i);
        }
    }

    /// How many rules count that the panel doesn't show as ticks.
    pub fn beyond_panel(&self, shown: &[Attr]) -> usize {
        let in_panel = |i: usize, r: &Rule| shown.contains(&r.attr) && self.panel_rule(r.attr) == Some(i);
        self.rules.iter().enumerate().filter(|(i, r)| r.is_whole() && !in_panel(*i, r)).count()
    }
}

/// How many photos have each value, for one attribute.
pub fn counts<'a>(attr: Attr, photos: impl Iterator<Item = &'a Photo>, also: &[String]) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for photo in photos {
        for value in attr.values(photo) {
            *counts.entry(value).or_default() += 1;
        }
    }
    let fixed = attr.fixed();
    if !fixed.is_empty() {
        return fixed.into_iter().map(|v| (counts.get(&v).copied().unwrap_or(0), v)).map(|(n, v)| (v, n)).collect();
    }
    for value in also {
        counts.entry(value.clone()).or_default();
    }
    let mut list: Vec<(String, usize)> = counts.into_iter().collect();
    let is_last = |v: &str| v.starts_with("No ") || v == "Not recorded";
    list.sort_by(|(a, _), (b, _)| is_last(a).cmp(&is_last(b)).then_with(|| in_order(attr, a, b)));
    list
}

fn in_order(attr: Attr, a: &str, b: &str) -> Ordering {
    let by_date = |t: &str| {
        // "Dec 27, 2026"
        let (day, year) = t.split_once(", ")?;
        let (month, day) = day.split_once(' ')?;
        let month = (1..=12).find(|m| facts::day_name((0, *m, 1)).starts_with(month))?;
        Some((year.parse::<i64>().ok()?, month, day.parse::<i64>().ok()?))
    };
    match attr.kind() {
        Kind::Number => match (number(a), number(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => a.cmp(b),
        },
        Kind::Date => by_date(a).cmp(&by_date(b)),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::exif::Meta;
    use crate::files::PhotoFiles;
    use crate::marks::{Flag, Marks};
    use std::sync::Arc;

    pub fn photo(name: &str, time: f64, marks: Marks) -> Photo {
        let meta = Meta {
            model: "ILCE-7RM2".into(),
            lens: "FE 24-70mm".into(),
            time: Some(time as i64),
            exposure: Some(0.005004),
            aperture: Some(2.8),
            iso: Some(400),
            focal: Some(45.0),
            width: 3,
            height: 2,
            ..Meta::default()
        };
        Photo {
            files: PhotoFiles { main: name.into(), jpeg: None },
            name: name.into(),
            form: crate::files::Form::of(std::path::Path::new(name)).unwrap(),
            bytes: 85_000_000,
            main_bytes: 85_000_000,
            meta: Arc::new(meta),
            problem: None,
            time,
            own_time: time,
            place: Arc::default(),
            has_twin: false,
            tiny: None,
            features: None,
            saved: marks.clone(),
            marks,
            not_saved: None,
            seen: 0,
        }
    }

    fn rule(attr: Attr, op: Op, text: &str) -> Rule {
        Rule { attr, op, text: text.into(), choices: Vec::new(), open: false }
    }

    // 2026-12-27 13:21:58
    const TIME: f64 = 20814.0 * 86400.0 + 48118.0;

    #[test]
    fn rules_compare_by_kind() {
        let marks = Marks { flag: Some(Flag::Keep), stars: 4, tag: None, keywords: vec!["Kart".into(), "Race".into()] };
        let p = photo("DSC00079.ARW", TIME, marks);
        for (attr, op, text, expected) in [
            (Attr::Name, Op::Contains, "c0007", true),
            (Attr::Name, Op::Ends, ".arw", true),
            (Attr::Name, Op::IsNot, "dsc00079.arw", false),
            (Attr::Keywords, Op::Is, "kart", true),
            (Attr::Keywords, Op::ContainsNot, "rac", false),
            (Attr::Rating, Op::AtLeast, "4", true),
            (Attr::Rating, Op::More, "4", false),
            (Attr::Shutter, Op::Is, "1/200", true),
            (Attr::Shutter, Op::Less, "1/100", true),
            (Attr::Aperture, Op::Is, "f/2.8", true),
            (Attr::Focal, Op::AtMost, "45 mm", true),
            (Attr::Compensation, Op::Is, "0", false), // not recorded
            (Attr::Date, Op::Is, "2026-12-27", true),
            (Attr::Date, Op::Less, "2026-12-27", false),
            (Attr::Time, Op::More, "13:21", true),
            (Attr::Time, Op::Less, "13:21:58", false),
            (Attr::Size, Op::More, "80", true),
        ] {
            let rule = rule(attr, op, text);
            assert!(rule.is_whole(), "{rule:?}");
            assert_eq!(rule.matches(&p), expected, "{rule:?}");
        }
        for (attr, text) in
            [(Attr::Rating, "four"), (Attr::Date, "yesterday"), (Attr::Shutter, "1/0"), (Attr::Name, " ")]
        {
            assert!(!rule(attr, Op::Is, text).is_whole());
        }
    }

    #[test]
    fn the_panel_and_the_rules_are_the_same_list() {
        let keep = photo("a.ARW", TIME, Marks { flag: Some(Flag::Keep), ..Marks::default() });
        let none = photo("b.JPG", TIME, Marks::default());
        let mut f = Filters::default();
        assert!(!f.is_on() && f.pass(&keep));
        f.flip(Attr::Mark, "Kept");
        assert!(f.is_on() && f.pass(&keep) && !f.pass(&none));
        f.flip(Attr::Mark, "Undecided");
        assert_eq!((f.rules.len(), f.ticks(Attr::Mark).len()), (1, 2));
        assert!(f.pass(&none));
        assert_eq!((f.beyond_panel(&[Attr::Mark]), f.beyond_panel(&[])), (0, 1));
        f.rules.push(rule(Attr::Format, Op::Contains, "")); // not whole, doesn't count
        assert!(f.pass(&none));
        f.flip(Attr::Mark, "Undecided");
        f.flip(Attr::Format, "JPEG");
        assert!(!f.pass(&keep) && !f.pass(&none));
        f.match_all = false;
        assert!(f.pass(&keep) && f.pass(&none));
        f.flip(Attr::Mark, "Kept");
        assert!(!f.pass(&keep));
    }

    #[test]
    fn values_are_listed_in_order() {
        let mut photos =
            vec![photo("a.ARW", TIME, Marks::default()), photo("b.JPG", TIME + 8.0 * 86400.0, Marks::default())];
        Arc::get_mut(&mut photos[0].meta).unwrap().iso = Some(1600);
        photos[1].marks.keywords = vec!["b".into(), "A".into()];
        let names = |attr| counts(attr, photos.iter(), &[]).into_iter().map(|(v, _)| v).collect::<Vec<_>>();
        assert_eq!(names(Attr::Iso), ["ISO 400", "ISO 1600"]);
        assert_eq!(names(Attr::Date), ["Dec 27, 2026", "Jan 4, 2027"]);
        assert_eq!(names(Attr::Keywords), ["A", "b", "No keywords"]);
        assert_eq!(names(Attr::Rating).len(), 6);
    }
}
