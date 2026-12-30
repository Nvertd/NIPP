//! Finds stacks (bursts and exposure brackets) and groups (photos of the
//! same scene).
//!
//! Stacks come from what the camera saved. Sony counts the shots of one press
//! of the shutter from 1, so a shot belongs to the one before it when its
//! number is higher and it was taken soon enough after. Only photos without
//! that number are compared by time and likeness.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use image::RgbImage;
use serde::{Deserialize, Serialize};

use crate::exif::{Drive, Meta};
use crate::photo::Photo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Single,
    Burst,
    Bracket,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Single => "Single photo",
            Kind::Burst => "Burst",
            Kind::Bracket => "Exposure bracket",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Likeness {
    Loose,
    Medium,
    Strict,
}

impl Likeness {
    pub const ALL: [(Likeness, &'static str); 3] =
        [(Likeness::Loose, "Loose"), (Likeness::Medium, "Medium"), (Likeness::Strict, "Strict")];

    fn least(self) -> f32 {
        match self {
            Likeness::Loose => 0.5,
            Likeness::Medium => 0.85,
            Likeness::Strict => 0.93,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Window {
    TenMinutes,
    Hour,
    Day,
    Any,
}

impl Window {
    pub const ALL: [(Window, &'static str); 4] = [
        (Window::TenMinutes, "10 minutes"),
        (Window::Hour, "1 hour"),
        (Window::Day, "The same day"),
        (Window::Any, "Any time"),
    ];

    fn holds(self, from: f64, to: f64) -> bool {
        match self {
            Window::TenMinutes => to - from <= 600.0,
            Window::Hour => to - from <= 3600.0,
            Window::Day => (from / 86400.0).floor() == (to / 86400.0).floor(),
            Window::Any => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub groups: bool,
    /// How alike photos of a group are, from 30 to 100.
    pub group_likeness: u8,
    pub group_window: Window,
    pub split_on_lens: bool,
    pub brackets: bool,
    /// Tenths of an EV.
    pub bracket_step: u8,
    pub bracket_gap: u32,
    pub bursts: bool,
    pub burst_fallback: bool,
    pub burst_gap: u32,
    pub burst_likeness: Likeness,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            groups: true,
            group_likeness: 60,
            group_window: Window::Hour,
            split_on_lens: true,
            brackets: true,
            bracket_step: 10,
            bracket_gap: 5,
            bursts: true,
            burst_fallback: true,
            burst_gap: 2,
            burst_likeness: Likeness::Medium,
        }
    }
}

const GRID: (usize, usize) = (24, 16);
/// How far a photo is moved over another to compare them, in cells.
const SHIFT: isize = 3;

/// What of a picture is compared with others.
pub struct Features {
    /// Brightness in a coarse grid, evened out to average 0 and spread 1.
    cells: [f32; GRID.0 * GRID.1],
    /// How much of the picture has each of 64 colors.
    colors: [f32; 64],
}

impl Features {
    pub fn of(img: &RgbImage) -> Features {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let mut sums = [(0.0f32, 0.0f32); GRID.0 * GRID.1];
        let mut colors = [0.0f32; 64];
        for (x, y, px) in img.enumerate_pixels() {
            let cell = y as usize * GRID.1 / h * GRID.0 + x as usize * GRID.0 / w;
            let [r, g, b] = px.0;
            sums[cell].0 += r as f32 * 0.3 + g as f32 * 0.59 + b as f32 * 0.11;
            sums[cell].1 += 1.0;
            colors[(r >> 6) as usize * 16 + (g >> 6) as usize * 4 + (b >> 6) as usize] += 1.0;
        }
        let mut cells = sums.map(|(sum, n)| if n > 0.0 { sum / n } else { 0.0 });
        even_out(&mut cells);
        let all = (w * h).max(1) as f32;
        Features { cells, colors: colors.map(|c| c / all) }
    }

    /// 1 for the same picture, about 0 for unrelated ones. Notices movement.
    pub fn same_view(&self, other: &Features) -> f32 {
        self.cells.iter().zip(&other.cells).map(|(a, b)| a * b).sum::<f32>() / self.cells.len() as f32
    }

    /// From 0 to 1: how likely both show the same scene, also when the camera
    /// was moved a little in between.
    pub fn same_scene(&self, other: &Features) -> f32 {
        let colors: f32 = self.colors.iter().zip(&other.colors).map(|(a, b)| a.min(*b)).sum();
        let mut best = 0.0f32;
        for dy in -SHIFT..=SHIFT {
            for dx in -SHIFT..=SHIFT {
                best = best.max(self.shifted(other, dx, dy));
            }
        }
        0.65 * best + 0.35 * colors
    }

    /// How alike the overlapping parts are when `other` is moved.
    fn shifted(&self, other: &Features, dx: isize, dy: isize) -> f32 {
        let (w, h) = (GRID.0 as isize, GRID.1 as isize);
        let (mut n, mut a1, mut b1, mut a2, mut b2, mut ab) = (0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0);
        for y in dy.max(0)..(h + dy).min(h) {
            let from = |y: isize, x: isize| (y * w + x) as usize;
            let (x0, x1) = (dx.max(0), (w + dx).min(w));
            let own = &self.cells[from(y, x0)..from(y, x1)];
            let its = &other.cells[from(y - dy, x0 - dx)..from(y - dy, x1 - dx)];
            for (a, b) in own.iter().zip(its) {
                a1 += a;
                b1 += b;
                a2 += a * a;
                b2 += b * b;
                ab += a * b;
            }
            n += own.len() as f32;
        }
        let spread = ((a2 - a1 * a1 / n) * (b2 - b1 * b1 / n)).sqrt();
        if spread < 1e-3 { 0.0 } else { (ab - a1 * b1 / n) / spread }
    }
}

fn even_out(cells: &mut [f32]) {
    let n = cells.len() as f32;
    let mean = cells.iter().sum::<f32>() / n;
    let spread = (cells.iter().map(|c| (c - mean).powi(2)).sum::<f32>() / n).sqrt().max(1e-3);
    for cell in cells {
        *cell = (*cell - mean) / spread;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub kind: Kind,
    /// In the order they were taken.
    pub photos: Vec<usize>,
}

#[derive(Default)]
pub struct Grouping {
    pub stacks: Vec<Stack>,
    /// For each photo, the number of its stack and of its group.
    pub stack_of: HashMap<usize, usize>,
    pub group_of: HashMap<usize, usize>,
    pub groups: usize,
}

/// Remembers how alike photos are, which takes the longest to find out.
#[derive(Default)]
pub struct Memory(RefCell<HashMap<(usize, usize), f32>>);

/// Groups the photos with these numbers, which must be in the order they
/// were taken.
pub fn group(photos: &[Photo], order: &[usize], settings: &Settings, memory: &Memory) -> Grouping {
    let mut out = Grouping { stacks: find_stacks(photos, order, settings), ..Grouping::default() };
    for (i, stack) in out.stacks.iter().enumerate() {
        for photo in &stack.photos {
            out.stack_of.insert(*photo, i);
        }
    }
    find_groups(photos, settings, memory, &mut out);
    out
}

fn find_stacks(photos: &[Photo], order: &[usize], settings: &Settings) -> Vec<Stack> {
    // two cameras can shoot at the same time, so each has its own last stack,
    // and nothing goes across two cards
    let mut last: HashMap<(usize, &str, &str), usize> = HashMap::new();
    let mut stacks: Vec<Stack> = Vec::new();
    for &i in order {
        let photo = &photos[i];
        let camera = (photo.place.index, photo.meta.model.as_str(), photo.meta.serial.as_str());
        if let Some(at) = last.get(&camera) {
            let stack = &mut stacks[*at];
            let before = &photos[*stack.photos.last().expect("stacks are never empty")];
            let kind = link(before, photo, settings);
            if kind != Kind::Single && (stack.kind == Kind::Single || stack.kind == kind) {
                stack.kind = kind;
                stack.photos.push(i);
                continue;
            }
        }
        last.insert(camera, stacks.len());
        stacks.push(Stack { kind: Kind::Single, photos: vec![i] });
    }
    stacks
}

/// The kind of stack that holds both photos, or `Single` if none does.
fn link(a: &Photo, b: &Photo, settings: &Settings) -> Kind {
    let gap = b.time - a.time;
    let (first, second) = (&*a.meta, &*b.meta);
    if a.problem.is_some() || b.problem.is_some() || first.time.is_none() || second.time.is_none() {
        return Kind::Single;
    }
    let bracketing = first.drive == Drive::Bracket && second.drive == Drive::Bracket;
    if settings.brackets && bracketing {
        // the number restarts with each bracket
        let goes_on = match (first.sequence, second.sequence) {
            (Some(a), Some(b)) => b > a,
            _ => true,
        };
        let step = settings.bracket_step as f64 / 10.0;
        if goes_on
            && gap <= settings.bracket_gap as f64 + long_exposure(second)
            && exposure_step(first, second) >= step - 0.1
        {
            return Kind::Bracket;
        }
    }
    if settings.bursts {
        let is_burst = match (first.sequence, second.sequence) {
            (Some(_), Some(_)) => same_press(first, second, gap),
            (None, None) if settings.burst_fallback => {
                let alike = |least| match (&a.features, &b.features) {
                    (Some(a), Some(b)) => a.same_view(b) >= least,
                    _ => false,
                };
                gap <= settings.burst_gap as f64 && alike(settings.burst_likeness.least())
            }
            _ => false,
        };
        if is_burst {
            return Kind::Burst;
        }
    }
    Kind::Single
}

/// Seconds a shot takes if that is long enough to matter.
fn long_exposure(meta: &Meta) -> f64 {
    meta.exposure.unwrap_or(0.0)
}

/// Whether two photos come from one press of the shutter.
fn same_press(a: &Meta, b: &Meta, gap: f64) -> bool {
    let (Some(first), Some(second)) = (a.sequence, b.sequence) else { return false };
    if second <= first || a.drive == Drive::Single || b.drive == Drive::Single {
        return false;
    }
    let shots = second - first;
    // The camera also counts all shots it ever took. Within one press both
    // counts go up together, also when some photos were deleted since. The
    // electronic shutter doesn't count, so then only the time can tell.
    if let (Some(all_a), Some(all_b)) = (a.shutter_count, b.shutter_count)
        && all_a != all_b
        && all_b != all_a + shots
    {
        return false;
    }
    // the slowest continuous drive takes about 2.5 photos a second; without
    // fractions the times are up to a second off
    let slack = if a.millis.is_some() && b.millis.is_some() { 0.2 } else { 1.0 };
    gap <= shots as f64 * (0.5 + long_exposure(b)) + slack
}

/// How many EV apart two photos were exposed.
pub fn exposure_step(a: &Meta, b: &Meta) -> f64 {
    let by_setting = match (a.compensation, b.compensation) {
        (Some(a), Some(b)) => (a - b).abs(),
        _ => 0.0,
    };
    by_setting.max(match (exposure(a), exposure(b)) {
        (Some(a), Some(b)) => (a - b).abs(),
        _ => 0.0,
    })
}

/// How much light a photo got, in EV. Higher is brighter.
pub fn exposure(m: &Meta) -> Option<f64> {
    let aperture = m.aperture.unwrap_or(1.0);
    Some((m.exposure? * m.iso? as f64 / 100.0 / (aperture * aperture)).log2())
}

/// How many of the latest groups a stack is compared with.
const RECENT: usize = 24;

fn find_groups(photos: &[Photo], settings: &Settings, memory: &Memory, out: &mut Grouping) {
    struct Group {
        number: usize,
        last: usize, // the photo taken last
        first: usize,
    }
    let mut open: Vec<Group> = Vec::new();
    let least = settings.group_likeness as f32 / 100.0;
    let mut known = memory.0.borrow_mut();
    let mut alike = |a: usize, b: usize| {
        *known.entry((a, b)).or_insert_with(|| match (&photos[a].features, &photos[b].features) {
            (Some(x), Some(y)) if Arc::ptr_eq(x, y) => 1.0,
            (Some(x), Some(y)) => x.same_scene(y),
            _ => 0.0,
        })
    };
    for stack in &out.stacks {
        let (first, last) = (stack.photos[0], *stack.photos.last().expect("stacks are never empty"));
        let fits = open.iter().rposition(|g| {
            let (before, now) = (&photos[g.last], &photos[first]);
            before.place.index == now.place.index
                && settings.group_window.holds(before.time, now.time)
                && (!settings.split_on_lens || before.meta.lens == now.meta.lens)
                && (alike(g.last, first) >= least || alike(g.first, first) >= least)
        });
        // the group goes to the end, as the latest one
        let mut group = match fits {
            Some(i) => open.remove(i),
            None => {
                out.groups += 1;
                Group { number: out.groups - 1, last, first }
            }
        };
        group.last = last;
        for photo in &stack.photos {
            out.group_of.insert(*photo, group.number);
        }
        open.push(group);
        if open.len() > RECENT {
            open.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::PhotoFiles;
    use crate::marks::Marks;

    fn photo(time: f64, change: impl FnOnce(&mut Meta)) -> Photo {
        let mut meta = Meta { model: "ILCE-7RM6".into(), time: Some(time as i64), ..Meta::default() };
        meta.millis = Some(((time - time.floor()) * 1000.0) as u32);
        change(&mut meta);
        Photo {
            files: PhotoFiles { main: "x.ARW".into(), jpeg: None },
            name: "x.ARW".into(),
            form: crate::files::Form::Raw,
            bytes: 0,
            main_bytes: 0,
            meta: Arc::new(meta),
            problem: None,
            time,
            own_time: time,
            place: Arc::default(),
            has_twin: false,
            tiny: None,
            features: None,
            marks: Marks::default(),
            saved: Marks::default(),
            not_saved: None,
            seen: 0,
        }
    }

    fn shot(time: f64, number: u32) -> Photo {
        photo(time, |m| (m.sequence, m.drive) = (Some(number), Drive::Continuous))
    }

    fn picture(seed: u32) -> Option<Arc<Features>> {
        let img = RgbImage::from_fn(160, 107, |x, y| {
            let v = ((x / 20 + seed * 7) * (y / 15 + seed * 3) * 37 % 200) as u8;
            image::Rgb([v, v / (seed as u8 + 1), 255 - v])
        });
        Some(Arc::new(Features::of(&img)))
    }

    fn sizes(photos: &[Photo], settings: &Settings) -> Vec<(Kind, usize)> {
        let order: Vec<usize> = (0..photos.len()).collect();
        find_stacks(photos, &order, settings).iter().map(|s| (s.kind, s.photos.len())).collect()
    }

    #[test]
    fn each_press_of_the_shutter_is_a_burst() {
        // two quick presses, and the second lost its first photo
        let photos = [shot(10.0, 1), shot(10.07, 2), shot(10.14, 3), shot(10.4, 1), shot(15.5, 2), shot(15.6, 4)];
        let s = Settings::default();
        assert_eq!(sizes(&photos, &s), [(Kind::Burst, 3), (Kind::Single, 1), (Kind::Burst, 2)]);
        assert_eq!(sizes(&photos, &Settings { bursts: false, ..s }).len(), 6);
    }

    #[test]
    fn the_shutter_count_tells_presses_apart() {
        let counted = |time, number, all| {
            photo(time, |m| {
                (m.sequence, m.drive) = (Some(number), Drive::Continuous);
                (m.shutter_count, m.millis) = (Some(all), None);
            })
        };
        let s = Settings::default();
        assert_eq!(
            sizes(&[counted(10.0, 1, 100), counted(10.0, 2, 101), counted(11.0, 4, 103)], &s),
            [(Kind::Burst, 3)]
        );
        // photo 2 of another press, whose first photo is gone
        assert_eq!(sizes(&[counted(10.0, 1, 100), counted(11.0, 2, 104)], &s).len(), 2);
        // the electronic shutter doesn't count
        assert_eq!(sizes(&[counted(10.0, 1, 100), counted(10.0, 2, 100)], &s), [(Kind::Burst, 2)]);
    }

    #[test]
    fn brackets_need_different_exposures() {
        let bracket = |time, number, ev: f64| {
            photo(time, |m| {
                (m.sequence, m.drive) = (Some(number), Drive::Bracket);
                m.compensation = Some(ev);
            })
        };
        let photos = [
            bracket(5.0, 1, 0.0),
            bracket(5.3, 2, -2.0),
            bracket(5.6, 3, 2.0),
            bracket(6.0, 1, 0.0),
            bracket(6.3, 2, -2.0),
        ];
        let s = Settings::default();
        assert_eq!(sizes(&photos, &s), [(Kind::Bracket, 3), (Kind::Bracket, 2)]);
        let shutter = |time, number, exposure: f64| {
            photo(time, |m| {
                (m.sequence, m.drive) = (Some(number), Drive::Bracket);
                (m.exposure, m.iso, m.aperture) = (Some(exposure), Some(100), Some(8.0));
            })
        };
        assert_eq!(sizes(&[shutter(1.0, 1, 0.01), shutter(1.2, 2, 0.02)], &s), [(Kind::Bracket, 2)]);
    }

    #[test]
    fn without_a_counter_time_and_likeness_decide() {
        let seen = |time, seed| Photo { features: picture(seed), ..photo(time, |_| {}) };
        let photos = [seen(1.0, 1), seen(2.0, 1), seen(3.0, 2), seen(9.0, 2)];
        let s = Settings::default();
        let kinds = [(Kind::Burst, 2), (Kind::Single, 1), (Kind::Single, 1)];
        assert_eq!(sizes(&photos, &s), kinds);
        assert_eq!(sizes(&photos, &Settings { burst_fallback: false, ..s }).len(), 4);
    }

    #[test]
    fn a_second_camera_does_not_break_a_burst() {
        let other = photo(10.05, |m| (m.model, m.sequence, m.drive) = ("other".into(), Some(1), Drive::Continuous));
        assert_eq!(
            sizes(&[shot(10.0, 1), other, shot(10.1, 2)], &Settings::default()),
            [(Kind::Burst, 2), (Kind::Single, 1)]
        );
    }

    #[test]
    fn groups_hold_the_same_scene_within_the_time() {
        let seen = |time, seed, lens: &str| Photo { features: picture(seed), ..photo(time, |m| m.lens = lens.into()) };
        let photos =
            [seen(0.0, 1, "a"), seen(60.0, 2, "a"), seen(120.0, 1, "a"), seen(180.0, 1, "b"), seen(9000.0, 1, "a")];
        let groups = |s: &Settings| {
            let g = group(&photos, &[0, 1, 2, 3, 4], s, &Memory::default());
            (0..5).map(|i| g.group_of[&i]).collect::<Vec<_>>()
        };
        let s = Settings::default();
        assert_eq!(groups(&s), [0, 1, 0, 2, 3]);
        assert_eq!(groups(&Settings { split_on_lens: false, ..s.clone() }), [0, 1, 0, 0, 2]);
        assert_eq!(groups(&Settings { group_window: Window::Any, ..s }), [0, 1, 0, 2, 0]);
    }

    #[test]
    fn a_moved_camera_still_sees_the_same_scene() {
        let scene = |dx: u32| {
            Features::of(&RgbImage::from_fn(160, 107, |x, y| {
                let v = (((x + dx) / 9 * 53 + y / 9 * 31) % 211) as u8;
                image::Rgb([v, v, v])
            }))
        };
        assert!(scene(0).same_view(&scene(0)) > 0.99);
        assert!(scene(0).same_view(&scene(20)) < 0.5);
        assert!(scene(0).same_scene(&scene(20)) > 0.8);
    }
}
