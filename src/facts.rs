//! What is known about a photo, as text: for the data panel, the filters and
//! the summary on the home page.

use crate::exif::{Meta, date_from_days};
use crate::group::{Grouping, Kind, Stack, exposure_step};
use crate::marks::{Flag, Marks};
use crate::photo::Photo;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Year, month and day of a photo.
pub fn date(photo: &Photo) -> (i64, i64, i64) {
    date_from_days((photo.time / 86400.0).floor() as i64)
}

pub fn day_name((_, m, d): (i64, i64, i64)) -> String {
    format!("{} {d}", MONTHS[(m - 1).clamp(0, 11) as usize])
}

pub fn date_name(date: (i64, i64, i64)) -> String {
    format!("{}, {}", day_name(date), date.0)
}

/// "13:21:58"
pub fn time(photo: &Photo) -> String {
    let s = photo.time.rem_euclid(86400.0) as i64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// "13:21"
pub fn clock(photo: &Photo) -> String {
    time(photo)[..5].to_owned()
}

/// "13:21 to 14:05", for photos in the order they were taken.
pub fn clocks(first: &Photo, last: &Photo) -> String {
    let (a, b) = (clock(first), clock(last));
    if a == b { a } else { format!("{a} to {b}") }
}

/// A number without needless zeros.
pub fn short(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
}

pub fn shutter(m: &Meta) -> Option<String> {
    let s = m.exposure.filter(|s| *s > 0.0)?;
    Some(if s < 0.3 { format!("1/{} s", (1.0 / s).round()) } else { format!("{} s", short(s, 1)) })
}

pub fn aperture(m: &Meta) -> Option<String> {
    m.aperture.filter(|a| *a > 0.0).map(|a| format!("f/{}", short(a, 1)))
}

pub fn focal(m: &Meta) -> Option<String> {
    m.focal.filter(|f| *f > 0.0).map(|f| format!("{} mm", short(f, 1)))
}

pub fn iso(m: &Meta) -> Option<String> {
    m.iso.map(|i| format!("ISO {i}"))
}

pub fn ev(value: f64) -> String {
    let sign = if value > 0.04 { "+" } else { "" };
    format!("{sign}{} EV", short(if value.abs() < 0.04 { 0.0 } else { value }, 1))
}

pub fn program(m: &Meta) -> &'static str {
    match m.program {
        Some(1) => "Manual",
        Some(2) => "Program",
        Some(3) => "Aperture priority",
        Some(4) => "Shutter priority",
        Some(5..=8) => "Scene mode",
        _ => "Not recorded",
    }
}

pub fn metering(m: &Meta) -> &'static str {
    match m.metering {
        Some(1) => "Average",
        Some(2) => "Center-weighted",
        Some(3) => "Spot",
        Some(4) => "Multi-spot",
        Some(5) => "Multi-segment",
        Some(6) => "Partial",
        Some(255) => "Other",
        _ => "Not recorded",
    }
}

pub fn flash(m: &Meta) -> &'static str {
    match m.flash {
        Some(f) if f & 1 == 1 => "Fired",
        Some(_) => "Did not fire",
        None => "Not recorded",
    }
}

pub fn white_balance(m: &Meta) -> &'static str {
    match m.white_balance {
        Some(0) => "Auto",
        Some(_) => "Custom",
        None => "Not recorded",
    }
}

pub fn color_space(m: &Meta) -> &'static str {
    match m.color_space {
        Some(1) => "sRGB",
        Some(2) => "Adobe RGB",
        Some(0xffff) => "Other",
        _ => "Not recorded",
    }
}

pub fn orientation(photo: &Photo) -> &'static str {
    if photo.meta.is_vertical() { "Vertical" } else { "Horizontal" }
}

pub fn format(photo: &Photo) -> &'static str {
    if photo.is_jpeg { "JPEG" } else { "ARW" }
}

pub fn or_unknown(text: &str) -> &str {
    if text.is_empty() { "Not recorded" } else { text }
}

pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else if mb >= 0.95 {
        format!("{mb:.1} MB")
    } else if bytes >= 1000 {
        format!("{:.0} KB", mb * 1000.0)
    } else {
        if bytes == 0 { "0 MB".to_owned() } else { format!("{bytes} B") }
    }
}

pub fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// How long something takes, such as "27 s" or "3 min".
pub fn duration(seconds: f32) -> String {
    match seconds.max(1.0) {
        s if s < 59.5 => format!("{} s", s.round()),
        s if s < 3570.0 => format!("{} min", (s / 60.0).round()),
        s => format!("{} h {} min", (s / 3600.0) as u32, (s % 3600.0 / 60.0) as u32),
    }
}

/// A moment by the clock on the wall: its date, and hours and minutes.
pub fn moment(seconds: i64) -> (String, String) {
    let ((_, m, d), s) = (date_from_days(seconds.div_euclid(86400)), seconds.rem_euclid(86400));
    (day_name((0, m as i64, d as i64)), format!("{:02}:{:02}", s / 3600, s / 60 % 60))
}

pub fn stars(n: u8) -> String {
    if n == 0 { "No stars".to_owned() } else { count(n as usize, "star") }
}

pub fn flag(marks: &Marks) -> &'static str {
    match marks.flag {
        Some(Flag::Keep) => "Kept",
        Some(Flag::Reject) => "Rejected",
        None => "Undecided",
    }
}

/// The exposures of a bracket, such as "−2 to +2 EV". Empty for other stacks.
pub fn bracket_range(photos: &[Photo], stack: &Stack) -> String {
    if stack.kind != Kind::Bracket {
        return String::new();
    }
    let values: Option<Vec<f64>> = stack.photos.iter().map(|i| photos[*i].meta.compensation).collect();
    let spread = |v: &[f64]| {
        let low = v.iter().copied().fold(f64::MAX, f64::min);
        (low, v.iter().copied().fold(f64::MIN, f64::max))
    };
    match values.as_deref().map(spread) {
        Some((low, high)) if high - low > 0.1 => format!("{} to {}", ev(low).trim_end_matches(" EV"), ev(high)),
        // set by shutter speed, without compensation
        _ => {
            let first = &photos[stack.photos[0]].meta;
            let steps: Vec<f64> = stack.photos.iter().map(|i| exposure_step(first, &photos[*i].meta)).collect();
            format!("up to {} apart", ev(spread(&steps).1).trim_start_matches('+'))
        }
    }
}

/// How a stack was found, for the line above the filmstrip.
pub fn why(photos: &[Photo], stack: &Stack) -> String {
    let first = &photos[stack.photos[0]];
    match stack.kind {
        Kind::Single => format!("{}, {}", date_name(date(first)), time(first)),
        Kind::Bracket => bracket_range(photos, stack),
        Kind::Burst if first.meta.sequence.is_some() => format!("one press of the shutter, {}", time(first)),
        Kind::Burst => "no counter, joined by time and likeness".to_owned(),
    }
}

/// What the grouping settings make of a folder.
pub fn grouping(grouping: &Grouping, with_groups: bool) -> String {
    let of = |kind| grouping.stacks.iter().filter(|s| s.kind == kind).count();
    let parts: Vec<String> = [(Kind::Burst, "burst"), (Kind::Bracket, "bracket"), (Kind::Single, "single photo")]
        .into_iter()
        .filter(|(kind, _)| of(*kind) > 0)
        .map(|(kind, name)| count(of(kind), name))
        .collect();
    let groups = if with_groups { format!("{}, with ", count(grouping.groups, "group")) } else { String::new() };
    format!("{groups}{}.", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_on_a_camera() {
        let m =
            Meta { exposure: Some(0.005), aperture: Some(3.5), focal: Some(45.0), iso: Some(100), ..Meta::default() };
        let all = [focal(&m), aperture(&m), shutter(&m), iso(&m)].map(Option::unwrap);
        assert_eq!(all, ["45 mm", "f/3.5", "1/200 s", "ISO 100"]);
        assert_eq!(shutter(&Meta { exposure: Some(1.3), ..m }).unwrap(), "1.3 s");
        assert_eq!([ev(-0.7), ev(0.0), ev(2.0)], ["-0.7 EV", "0 EV", "+2 EV"]);
        assert_eq!([size(3_600_000_000), size(85_500_000), size(56_000)], ["3.6 GB", "86 MB", "56 KB"]);
        assert_eq!((focal(&Meta::default()), iso(&Meta::default())), (None, None));
    }
}
