//! Where the timeline on the home page gets a mark: at the start of a day,
//! and at even times counted from the full hour.

/// Seconds between marks, the smallest first.
const INTERVALS: [i64; 5] = [60, 5 * 60, 15 * 60, 30 * 60, 60 * 60];
const DAY: i64 = 24 * 60 * 60;
/// Space between two labels.
const GAP: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Label {
    /// Days since 1970.
    Day(i64),
    /// Seconds since midnight, shown as hours and minutes.
    Clock(i64),
    /// The same with seconds, for the first and the last photo.
    Exact(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Where it is on the timeline, from 0 to 1.
    pub at: f32,
    pub label: Label,
    /// Whether a day or time begins there, unlike at the two ends.
    pub begins: bool,
}

/// Widths of the timeline and of the labels.
pub struct Widths {
    pub all: f32,
    pub day: f32,
    pub clock: f32,
    pub exact: f32,
}

impl Widths {
    fn of(&self, label: Label) -> f32 {
        match label {
            Label::Day(_) => self.day,
            Label::Clock(_) => self.clock,
            Label::Exact(_) => self.exact,
        }
    }

    /// Where the label of a mark starts: in the middle under it, unless that
    /// is beyond an end.
    pub fn left(&self, mark: &Mark) -> f32 {
        let width = self.of(mark.label);
        (mark.at * self.all - width / 2.0).clamp(0.0, (self.all - width).max(0.0))
    }

    fn collide(&self, a: &Mark, b: &Mark) -> bool {
        let (a, b, a_width, b_width) = (self.left(a), self.left(b), self.of(a.label), self.of(b.label));
        a < b + b_width + GAP && b < a + a_width + GAP
    }
}

/// The marks for photos taken at `times`, in seconds since 1970 by the clock
/// of the camera. `None` stands for a photo that is not read yet.
///
/// Every photo takes the same room on the timeline, so the marks are not
/// evenly spaced: each stands where the first photo after that time is.
pub fn marks(times: &[Option<f64>], widths: &Widths) -> Vec<Mark> {
    let known: Vec<(usize, i64)> =
        times.iter().enumerate().filter_map(|(i, time)| Some((i, time.as_ref()?.floor() as i64))).collect();
    let (Some(&(_, start)), Some(&(_, end))) = (known.iter().min_by_key(|k| k.1), known.iter().max_by_key(|k| k.1))
    else {
        return Vec::new();
    };
    let day = Mark { at: 0.0, label: Label::Day(start.div_euclid(DAY)), begins: false };
    if end - start < INTERVALS[0] {
        let first = Mark {
            at: (widths.day + GAP + widths.exact / 2.0) / widths.all,
            label: Label::Exact(start.rem_euclid(DAY)),
            begins: false,
        };
        let last = Mark { at: 1.0, label: Label::Exact(end.rem_euclid(DAY)), begins: false };
        return if start == end { vec![day, first] } else { vec![day, first, last] };
    }

    // where a time step begins that is later than all before
    let starts = |interval: i64| {
        let mut newest = start.div_euclid(interval);
        let mut before = known[0].0;
        let mut found = Vec::new();
        for (i, time) in &known {
            let step = time.div_euclid(interval);
            if step > newest {
                // between this photo and the one before it that is known
                let place = if *i > before + 1 { (before + 1 + i) as f32 / 2.0 } else { *i as f32 };
                found.push((place / times.len() as f32, step * interval));
                newest = step;
            }
            before = *i;
        }
        found
    };
    let mut days = vec![day];
    for (at, time) in starts(DAY) {
        let mark = Mark { at, label: Label::Day(time.div_euclid(DAY)), begins: true };
        if days.iter().all(|other| !widths.collide(other, &mark)) {
            days.push(mark);
        }
    }

    let mut best = Vec::new();
    for interval in INTERVALS {
        let all = starts(interval);
        let mut shown = days.clone();
        let mut left_out = 0;
        for (at, time) in &all {
            if days.iter().any(|day| day.begins && day.at == *at) {
                continue; // the day says it
            }
            let mark = Mark { at: *at, label: Label::Clock(time.rem_euclid(DAY)), begins: true };
            if shown.iter().any(|other| widths.collide(other, &mark)) {
                // the day at the very start is in the way of any interval
                left_out += usize::from(!widths.collide(&days[0], &mark));
            } else {
                shown.push(mark);
            }
        }
        if shown.len() == days.len() {
            continue;
        }
        best = shown;
        // a few short breaks between photos should not cost the detail elsewhere
        if left_out * 5 <= all.len() {
            return best;
        }
    }
    if days.len() > 1 || best.is_empty() { days } else { best }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTHS: Widths = Widths { all: 600.0, day: 42.0, clock: 32.0, exact: 48.0 };
    /// A day at noon.
    const NOON: f64 = 20_000.0 * 86400.0 + 12.0 * 3600.0;

    /// Photos at even distances, from and to minutes after noon.
    fn photos(from: f64, to: f64, count: usize) -> Vec<Option<f64>> {
        (0..count).map(|i| Some(NOON + 60.0 * (from + (to - from) * i as f64 / (count - 1) as f64))).collect()
    }

    fn clocks(times: &[Option<f64>]) -> Vec<String> {
        let text = |mark: &Mark| match mark.label {
            Label::Day(day) => format!("day {}", day - 20_000),
            Label::Clock(s) => format!("{:02}:{:02}", s / 3600, s / 60 % 60),
            Label::Exact(s) => format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
        };
        marks(times, &WIDTHS).iter().map(text).collect()
    }

    #[test]
    fn the_interval_fits_the_time_span() {
        assert_eq!(clocks(&photos(3.5, 7.2, 400)), ["day 0", "12:04", "12:05", "12:06", "12:07"]);
        assert_eq!(clocks(&photos(1.0, 31.0, 900))[1..3], ["12:05", "12:10"]);
        assert_eq!(clocks(&photos(3.0, 130.0, 900))[1..3], ["12:30", "12:45"]);
        assert_eq!(clocks(&photos(3.0, 280.0, 900))[1..3], ["13:00", "13:30"]);
        assert_eq!(clocks(&photos(3.0, 500.0, 900))[1..3], ["14:00", "15:00"]);
    }

    #[test]
    fn a_folder_under_a_minute_shows_both_ends() {
        assert_eq!(clocks(&photos(3.0, 3.5, 20)), ["day 0", "12:03:00", "12:03:30"]);
        assert_eq!(clocks(&photos(3.0, 3.0, 2)), ["day 0", "12:03:00"]);
        assert!(clocks(&[None, None]).is_empty());
    }

    #[test]
    fn many_days_show_only_days() {
        let days = clocks(&photos(-600.0, 6.0 * 1440.0, 2000));
        assert_eq!(days, ["day 0", "day 1", "day 2", "day 3", "day 4", "day 5", "day 6"]);
        assert!(clocks(&photos(0.0, 90.0 * 1440.0, 5000)).iter().all(|t| t.starts_with("day")));
    }

    #[test]
    fn marks_stand_where_the_time_begins() {
        // nothing between 12:20 and 17:10
        let mut times = photos(0.0, 19.0, 300);
        times.extend(photos(310.0, 330.0, 300));
        let marks = marks(&times, &WIDTHS);
        let five = marks.iter().find(|m| m.label == Label::Clock((17 * 60 + 10) * 60)).unwrap();
        assert_eq!(five.at, 0.5);
        for (i, a) in marks.iter().enumerate() {
            assert!(marks[i + 1..].iter().all(|b| !WIDTHS.collide(a, b)));
        }
    }

    #[test]
    fn half_read_folders_have_marks_near_their_place() {
        let times = photos(3.0, 130.0, 900);
        let some: Vec<_> = times.iter().enumerate().map(|(i, t)| t.filter(|_| i % 14 == 0)).collect();
        let (all, some) = (marks(&times, &WIDTHS), marks(&some, &WIDTHS));
        assert_eq!(all.len(), some.len());
        for (a, b) in all.iter().zip(&some) {
            assert!(a.label == b.label && (a.at - b.at).abs() * 600.0 < 6.0, "{a:?} {b:?}");
        }
    }
}
