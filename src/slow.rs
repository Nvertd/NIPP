//! Notices when photos load slowly, and says what holds them up.

use std::collections::HashMap;
use std::hash::Hash;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Color32, Rect, RectAlign, RichText, Sense, Ui, pos2, vec2};

use crate::app::{App, Pop};
use crate::icons::Icon;
use crate::log;
use crate::system;
use crate::theme::{self, DARK_TEXT, LAMP, bold, heavy, palette, regular};

/// How long a photo may take until it counts as waited for: the open one,
/// and those in the grid.
const LARGE: Duration = Duration::from_millis(400);
const SMALL: Duration = Duration::from_millis(1500);
/// This many waits in this time are slow.
const MANY: usize = 3;
const WITHIN: Duration = Duration::from_secs(10);

/// One picture that was read from its file, or decoded.
#[derive(Clone, Debug)]
pub struct Sample {
    pub path: PathBuf,
    pub start: Instant,
    pub end: Instant,
    /// Bytes read. `None` for decoding.
    pub read: Option<u64>,
}

/// Photos in sight that are not there yet.
pub struct Waits<K> {
    since: HashMap<K, (Instant, Duration, bool)>,
    late: Vec<Instant>,
}

impl<K> Default for Waits<K> {
    fn default() -> Self {
        Waits { since: HashMap::new(), late: Vec::new() }
    }
}

impl<K: Copy + Eq + Hash> Waits<K> {
    /// Takes the photos that are missing now, each with whether it is the
    /// open one.
    pub fn update(&mut self, missing: impl Iterator<Item = (K, bool)>, now: Instant) {
        let mut before = std::mem::take(&mut self.since);
        let mut late = 0;
        for (key, is_large) in missing {
            let limit = if is_large { LARGE } else { SMALL };
            let (since, _, counted) = before.remove(&key).unwrap_or((now, limit, false));
            let is_late = now - since >= limit;
            if is_late && !counted {
                late += if is_large { 1 } else { usize::from(late == 0) }; // a full grid is one wait
            }
            self.since.insert(key, (since, limit, is_late));
        }
        self.late.extend(std::iter::repeat_n(now, late));
        self.late.retain(|at| now - *at < WITHIN);
    }

    pub fn are_many(&self, now: Instant) -> bool {
        self.late.iter().filter(|at| now - **at < WITHIN).count() >= MANY
    }

    /// When something can change without anything else happening.
    pub fn next_check(&self, now: Instant) -> Option<Duration> {
        let soon = self.since.values().filter(|(.., counted)| !counted);
        let soon = soon.map(|(since, limit, _)| limit.saturating_sub(now - *since));
        let ends = self.late.iter().map(|at| WITHIN.saturating_sub(now - *at));
        soon.chain(ends).min().map(|t| t + Duration::from_millis(20))
    }
}

/// What the latest pictures tell.
#[derive(Clone, Debug, PartialEq)]
struct Report {
    /// Seconds for one photo.
    reading: f64,
    decoding: f64,
    /// Bytes read for one photo.
    bytes: f64,
    /// Bytes a second, over the time that anything was read.
    speed: f64,
}

fn report(samples: &[Sample]) -> Option<Report> {
    let part = |is_read: bool| samples.iter().filter(move |s| s.read.is_some() == is_read);
    let mean = |is_read| {
        let n = part(is_read).count().max(1) as f64;
        part(is_read).map(|s| (s.end - s.start).as_secs_f64()).sum::<f64>() / n
    };
    let count = part(true).count();
    if count == 0 {
        return None;
    }
    let bytes: u64 = part(true).filter_map(|s| s.read).sum();
    // several are read at the same time, so their times must not add up
    let mut spans: Vec<(Instant, Instant)> = part(true).map(|s| (s.start, s.end)).collect();
    spans.sort();
    let mut busy = Duration::ZERO;
    let mut until = spans[0].0;
    for (start, end) in spans {
        busy += end.saturating_duration_since(start.max(until));
        until = until.max(end);
    }
    Some(Report {
        reading: mean(true),
        decoding: mean(false),
        bytes: bytes as f64 / count as f64,
        speed: bytes as f64 / busy.as_secs_f64().max(1e-6),
    })
}

/// "0.4 MB/s", with a digit after the point as long as that says something.
fn speed(bytes: f64) -> String {
    let mb = bytes / 1e6;
    if mb < 10.0 { format!("{mb:.1} MB/s") } else { format!("{mb:.0} MB/s") }
}

/// How busy the computer is, looked up twice a second.
#[derive(Default)]
pub struct Slow {
    is_shown: bool,
    checked: Option<Instant>,
    times: Option<(u64, u64)>,
    busy: Option<f32>,
    memory: Option<(u64, u64)>,
}

impl Slow {
    fn check(&mut self, ctx: &egui::Context) {
        const EVERY: Duration = Duration::from_millis(500);
        ctx.request_repaint_after(EVERY);
        if self.checked.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        self.checked = Some(Instant::now());
        let times = system::processor_times();
        if let (Some((idle, all)), Some((old_idle, old_all))) = (times, self.times) {
            let all = all.saturating_sub(old_all);
            let idle = idle.saturating_sub(old_idle).min(all);
            if all > 0 {
                self.busy = Some(1.0 - idle as f32 / all as f32);
            }
        }
        self.times = times;
        self.memory = system::memory();
    }
}

/// So little free memory that Windows starts to move it to the disk.
const LITTLE: f64 = 0.06;

impl App {
    /// Where the latest photos were read from, such as "card E:".
    fn read_from(&self, samples: &[Sample]) -> String {
        let Some(sample) = samples.iter().rev().find(|s| s.read.is_some()) else { return "the drive".to_owned() };
        let places = self.places.iter();
        let place = places.filter(|p| sample.path.starts_with(&p.path)).max_by_key(|p| p.path.as_os_str().len());
        let kind = match place.map(|p| p.kind) {
            Some(crate::places::Kind::Card) => "card",
            Some(crate::places::Kind::Stick) => "drive",
            _ => "drive",
        };
        match system::letter(&sample.path) {
            Some(letter) => format!("{kind} {letter}:"),
            None => format!("the {kind}"),
        }
    }

    /// The button that says so, and its popup. Only there while it is true.
    pub fn slow_button(&mut self, ui: &mut Ui) {
        let is_open = self.pop == Some(Pop::Slow);
        if !self.loader.is_slow() && !is_open {
            self.slow.is_shown = false;
            return;
        }
        if !self.slow.is_shown {
            self.slow.is_shown = true;
            let samples = self.loader.samples();
            let from = self.read_from(&samples);
            log::write(&match report(&samples) {
                Some(r) => format!(
                    "photos load slowly: reading {:.0} ms, decoding {:.0} ms, {:.2} MB each, {:.1} MB/s from {from}",
                    r.reading * 1e3,
                    r.decoding * 1e3,
                    r.bytes / 1e6,
                    r.speed / 1e6
                ),
                None => format!("photos load slowly: nothing read yet from {from}"),
            });
        }
        self.slow.check(ui.ctx());
        let wide = ui.available_width() > 190.0;
        let text = theme::layout_text(ui, if wide { "Photos load slowly" } else { "" }, bold(13.0));
        let width = 24.0 + 16.0 + 7.0 + if wide { text.size().x + 7.0 } else { 0.0 } + 12.0;
        let (rect, response) = ui.allocate_exact_size(vec2(width, theme::FIELD), Sense::click());
        let fill = if response.hovered() { LAMP.lerp_to_gamma(Color32::WHITE, 0.12) } else { LAMP };
        ui.painter().rect_filled(rect, 16, fill);
        let icon = |x: f32, size: f32| Rect::from_center_size(pos2(x, rect.center().y), egui::Vec2::splat(size));
        Icon::Info.paint_lines(ui.painter(), icon(rect.left() + 20.0, 16.0), DARK_TEXT, 2.3);
        Icon::Down.paint_lines(ui.painter(), icon(rect.right() - 18.0, 12.0), DARK_TEXT, 3.0);
        ui.painter().galley(pos2(rect.left() + 35.0, rect.center().y - text.size().y / 2.0), text, DARK_TEXT);
        theme::focus_ring(ui, &response, rect, 16);
        let name = "Photos load slowly";
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let response = if is_open { response } else { response.on_hover_text("What holds them up") };
        self.popup(Pop::Slow, &response, RectAlign::BOTTOM_START, 370.0, |app, ui| app.slow_details(ui));
    }

    fn slow_details(&mut self, ui: &mut Ui) {
        const WAITING: Color32 = Color32::from_rgb(0xf4, 0x72, 0xb6);
        let p = palette(ui.ctx());
        let samples = self.loader.samples();
        let from = self.read_from(&samples);
        let Some(report) = report(&samples) else {
            ui.label(RichText::new("Nothing was read yet").font(heavy(16.0)));
            ui.weak(format!("Waiting for the first photo from {from}."));
            return;
        };
        let is_short = self.slow.memory.is_some_and(|(free, all)| (free as f64) < all as f64 * LITTLE);
        let is_reading = report.reading >= report.decoding;
        let title = if is_short {
            "Memory is the bottleneck".to_owned()
        } else if is_reading {
            format!("Reading from {from} is the bottleneck")
        } else {
            "Decoding on the processor is the bottleneck".to_owned()
        };
        ui.label(RichText::new(title).font(heavy(16.0)));

        // the two parts of a photo's time
        let both = (report.reading + report.decoding).max(1e-6);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
        ui.painter().rect_filled(bar, 5, p.pick);
        let middle = bar.left() + bar.width() * (report.reading / both) as f32;
        let corner = egui::CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 };
        ui.painter().rect_filled(bar.with_max_x(middle), corner, p.accent);
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            for (name, time, color) in [("Reading", report.reading, p.accent), ("Decoding", report.decoding, p.pick)] {
                let (dot, _) = ui.allocate_exact_size(egui::Vec2::splat(10.0), Sense::hover());
                ui.painter().rect_filled(dot, 3, color);
                ui.label(RichText::new(format!("{name} {}", seconds(time))).font(regular(13.0)));
                ui.add_space(6.0);
            }
        });

        let mut row = |name: &str, value: String, color: Option<Color32>| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
            ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, name, regular(13.0), p.muted);
            let color = color.unwrap_or(p.text);
            ui.painter().text(rect.right_center(), egui::Align2::RIGHT_CENTER, value, bold(13.0), color);
        };
        row("Time per photo", seconds(both), None);
        row("Read per photo", format!("{:.1} MB", report.bytes / 1e6), None);
        row("Read speed", format!("{} from {from}", speed(report.speed)), None);
        if let Some(busy) = self.slow.busy {
            row("Processor busy", format!("{:.0}%", busy * 100.0), None);
        }
        let gb = |bytes: f64| format!("{:.1}", bytes / 1e9);
        let (used, most) = self.loader.memory();
        row("Memory for photos", format!("{} of {} GB used", gb(used as f64), gb(most as f64)), None);
        if let Some((free, all)) = self.slow.memory {
            let text = format!("{} of {} GB", gb(free as f64), gb(all as f64));
            row("Memory free on this PC", text, is_short.then_some(WAITING));
        }
        row("Photos waiting", self.loader.waiting().to_string(), None);
        ui.add_space(2.0);
        let tip = if is_short {
            "Other programs use most of the memory. Closing some of them helps."
        } else if is_reading {
            "NIPP reads ahead while you look at a photo. A faster card reader, or the photos on a drive inside the PC, \
             helps most."
        } else if self.slow.busy.is_some_and(|b| b > 0.85) {
            "The processor is busy. Closing other programs helps."
        } else {
            "The photos are decoded one after another. Those ahead are ready when you pause for a moment."
        };
        ui.label(RichText::new(tip).font(regular(12.5)).weak());
    }
}

fn seconds(time: f64) -> String {
    if time < 1.0 { format!("{:.0} ms", time * 1e3) } else { format!("{time:.1} s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_waits_in_ten_seconds_are_slow() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut waits = Waits::default();
        for photo in 0..3u64 {
            let from = photo * 1000;
            waits.update([(photo, true)].into_iter(), at(from));
            assert!(!waits.are_many(at(from)));
            waits.update([(photo, true)].into_iter(), at(from + 450));
            waits.update([(photo, true)].into_iter(), at(from + 600)); // still the same wait
        }
        assert!(waits.are_many(at(2700)));
        waits.update([].into_iter(), at(2700));
        assert!(!waits.are_many(at(10_500))); // the first one is long ago
    }

    #[test]
    fn quick_photos_and_one_full_grid_are_not_slow() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut waits = Waits::default();
        for photo in 0..9u64 {
            waits.update([(photo, true)].into_iter(), at(photo * 300));
        }
        assert!(!waits.are_many(at(3000)));
        let mut waits = Waits::default();
        for time in [0, 1600, 1700] {
            waits.update((0..40).map(|photo| (photo, false)), at(time));
        }
        assert!(!waits.are_many(at(1700)));
    }

    #[test]
    fn times_and_speed_come_from_the_samples() {
        let start = Instant::now();
        let sample = |from: u64, to: u64, read| Sample {
            path: PathBuf::new(),
            start: start + Duration::from_millis(from),
            end: start + Duration::from_millis(to),
            read,
        };
        assert_eq!(report(&[sample(0, 10, None)]), None);
        // two at the same time, then a pause, then one more
        let all = [
            sample(0, 100, Some(1_000_000)),
            sample(0, 100, Some(1_000_000)),
            sample(500, 600, Some(1_000_000)),
            sample(100, 120, None),
        ];
        let r = report(&all).unwrap();
        assert!((r.reading - 0.1).abs() < 1e-9 && (r.decoding - 0.02).abs() < 1e-9);
        assert!((r.speed - 15e6).abs() < 1.0 && r.bytes == 1e6);
    }
}
