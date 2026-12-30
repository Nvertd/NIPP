//! What the jobs are doing: a window, small or with all details, and a bar
//! at the top while that is closed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::{Mesh, Shape};
use egui::{Align2, Color32, FontId, Id, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::app::{App, Quit};
use crate::facts::{self, count};
use crate::icons::Icon;
use crate::places::Kind;
use crate::system;
use crate::tasks::{self, Job, Line, Live, Op, Record, State};
use crate::theme::{self, Btn, Look, bold, caption, heavy, palette, regular};

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Files,
    Status,
    Log,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Show {
    #[default]
    All,
    Done,
    Failed,
    Left,
}

/// The job that is looked at.
#[derive(Clone, PartialEq)]
enum View {
    Job(u64),
    Past(PathBuf),
}

pub struct Progress {
    is_open: bool,
    is_small: bool,
    view: Option<View>,
    tab: Tab,
    show: Show,
    follows: bool,
    /// Jobs whose window opens by itself.
    shows: Vec<u64>,
    /// The job that ended last, as long as the bar shows it.
    last: Option<(Arc<Job>, Instant)>,
    scrolled_to: Option<(u64, usize)>,
}

impl Default for Progress {
    fn default() -> Self {
        Progress {
            is_open: false,
            is_small: true,
            view: None,
            tab: Tab::Files,
            show: Show::All,
            follows: true,
            shows: Vec::new(),
            last: None,
            scrolled_to: None,
        }
    }
}

impl Progress {
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn added(&mut self, job: &Job) {
        if !job.is_quick && !matches!(job.op, Op::Rename | Op::Undo | Op::Convert) {
            self.shows.push(job.number);
        }
        self.last = None;
    }

    pub fn is_over(&mut self, job: &Arc<Job>) {
        self.shows.retain(|n| *n != job.number);
        self.last = Some((job.clone(), Instant::now()));
    }

    pub fn open(&mut self, is_small: bool) {
        self.is_open = true;
        self.is_small = is_small;
        self.view = None;
    }
}

impl Progress {
    /// Opens the window with this job.
    pub fn look_at(&mut self, job: u64) {
        self.open(self.is_small);
        self.view = Some(View::Job(job));
    }
}

enum Act {
    Pause(bool),
    Stop,
    Rest,
    UndoNames,
    Open(PathBuf),
    Next(u64),
    Drop(u64),
    Look(View),
    Clear,
    Resize,
    Close,
    Stay,
}

/// A job as it is drawn.
struct Sight<'a> {
    record: &'a Record,
    live: Option<&'a Live>,
    job: Option<&'a Job>,
    /// How many jobs go before it, unless it runs.
    waits: Option<usize>,
    /// How many jobs there are.
    jobs: usize,
    quit: Quit,
    /// Cards that must stay in.
    cards: Vec<String>,
}

impl Sight<'_> {
    fn is_running(&self) -> bool {
        self.live.is_some_and(|l| l.is_running)
    }

    fn is_over(&self) -> bool {
        self.live.is_none_or(|l| l.is_over)
    }

    fn is_held(&self) -> bool {
        self.job.is_some_and(Job::is_paused) || self.live.is_some_and(|l| l.lost.is_some())
    }

    fn at(&self) -> Option<&Line> {
        self.live.and_then(|l| l.at).map(|n| &self.record.lines[n])
    }

    /// Icon and color for how it ended.
    fn end(&self, p: &theme::Palette) -> (Icon, Color32) {
        let r = self.record;
        match (r.failed(), r.done() < r.lines.len()) {
            (0, false) => (Icon::Check, p.keep),
            (0, true) => (Icon::Stop, p.pick),
            _ => (Icon::Cross, p.error),
        }
    }

    fn what(&self) -> String {
        let r = self.record;
        if self.is_over() {
            let mut text = crate::jobs::done_words(r.op, r.done(), r.part);
            if r.failed() > 0 {
                text += &format!(", {} failed", r.failed());
            }
            return text;
        }
        if let Some(place) = self.waits {
            return App::waiting_words(place);
        }
        if let Some(name) = self.live.and_then(|l| l.lost.as_ref()) {
            return format!("{name} was taken out. Put it back in to go on.");
        }
        match (self.job, self.at()) {
            (Some(job), _) if job.is_stopped() => "Finishing the photo in work ...".to_owned(),
            (Some(job), _) if job.is_paused() => "Paused".to_owned(),
            (_, Some(line)) if line.state == State::Checking => format!("{}, checking", line.name),
            (_, Some(line)) => line.name.clone(),
            _ => "Starting ...".to_owned(),
        }
    }
}

pub fn speed_words(op: Op, speed: f32) -> String {
    let number = |v: f32| if v < 9.95 { format!("{v:.1}") } else { format!("{v:.0}") };
    if op.is_copying() {
        format!("{} MB/s", number(speed / 1e6))
    } else if op.is_making() {
        format!("{} photos/min", number(speed * 60.0))
    } else {
        format!("{} photos/s", number(speed))
    }
}

fn average(record: &Record) -> f32 {
    let work: f32 = if record.op.is_copying() {
        let done = record.lines.iter().filter(|l| l.state == State::Done);
        done.flat_map(|l| &l.files).map(|f| f.bytes).sum::<u64>() as f32
    } else {
        record.done() as f32
    };
    if record.ms == 0 { 0.0 } else { work / record.ms as f32 * 1000.0 }
}

fn icon_of(op: Op) -> Icon {
    match op {
        Op::Copy => Icon::Copy,
        Op::Move => Icon::Move,
        Op::Delete => Icon::Bin,
        Op::Rename => Icon::Pencil,
        Op::Undo => Icon::Reset,
        Op::Export => Icon::Export,
        Op::Convert => Icon::Swap,
    }
}

/// Where the photos go, in words.
fn target_words(record: &Record) -> &'static str {
    const TRASH: bool = !cfg!(windows);
    match record.op {
        Op::Delete if TRASH && record.for_good => "For good, not to the Trash",
        Op::Delete if TRASH => "To the Trash",
        Op::Delete if record.for_good => "For good, not to the Recycle Bin",
        Op::Delete => "To the Recycle Bin",
        Op::Undo => "Get their old names back",
        Op::Rename => "Get new names",
        _ => "",
    }
}

/// A folder in two colors: what all have in common, and where it is now.
fn paint_path(ui: &Ui, at: egui::Pos2, all: &[PathBuf], now: Option<&Path>, size: f32, width: f32) {
    let p = palette(ui.ctx());
    let base = now.and_then(|now| all.iter().find(|a| now.starts_with(a))).or(all.first());
    let Some(base) = base else { return };
    let rest = now.and_then(|n| n.strip_prefix(base).ok()).filter(|r| !r.as_os_str().is_empty());
    let base = base.display().to_string();
    let divider = std::path::MAIN_SEPARATOR;
    let mut more = rest.map(|r| format!("{}{}", if base.ends_with(divider) { "" } else { "\\" }, r.display()));
    if let Some(more) = more.as_mut().filter(|_| divider == '/') {
        *more = more.replace('\\', "/");
    }
    let mut more = more.unwrap_or_default();
    if all.len() > 1 {
        more += &format!("  and {} more", all.len() - 1);
    }
    let first = theme::fit_text(ui.painter(), &base, bold(size), p.text, width);
    let x = first.size().x;
    let height = first.size().y;
    ui.painter().galley(at - vec2(0.0, height / 2.0), first, p.text);
    if !more.is_empty() && width - x > 30.0 {
        let second = theme::fit_text(ui.painter(), &more, regular(size), p.muted, width - x);
        ui.painter().galley(at + vec2(x, -height / 2.0), second, p.muted);
    }
}

fn text_at(ui: &Ui, at: egui::Pos2, align: Align2, text: &str, font: FontId, color: Color32) -> f32 {
    ui.painter().text(at, align, text, font, color).width()
}

fn fitted(ui: &Ui, at: egui::Pos2, text: &str, font: FontId, color: Color32, width: f32) {
    let text = theme::fit_text(ui.painter(), text, font, color, width.max(0.0));
    ui.painter().galley(at - vec2(0.0, text.size().y / 2.0), text, color);
}

/// The speed so far as hills behind the header, and how far it is below.
/// While a job runs, they glide to the left with the time.
fn paint_speed(ui: &Ui, rect: Rect, sight: &Sight, radius: u8) {
    /// Seconds that a running job shows at most, and at least.
    const SHOWN: f32 = 60.0;
    const LEAST: f32 = 24.0;
    /// So late that the next measurement is always there already.
    const LATE: f32 = 0.3;
    let p = palette(ui.ctx());
    let color = if sight.is_held() { p.muted } else { p.pick };
    let speeds = &sight.record.speeds;
    let running = sight.live.filter(|_| !sight.is_over());
    let hills = rect.shrink2(vec2(0.0, 1.0));
    let fill = color.gamma_multiply(0.24);
    match running {
        Some(live) => {
            let now = (live.ms() as f32 / 1000.0 - LATE).max(0.0);
            let from = (now - SHOWN).max(0.0);
            let first = speeds.partition_point(|s| s[0] < from).saturating_sub(1);
            paint_hills(ui, hills, &speeds[first..], fill, from..now, (now - from).max(LEAST), true);
        }
        None => {
            let end = speeds.last().map_or(0.0, |s| s[0]);
            let start = speeds.first().map_or(0.0, |s| s[0]);
            paint_hills(ui, hills, speeds, fill, start..end, end - start, false);
        }
    }
    if let Some(live) = running {
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max);
        let line = line.with_max_x(rect.left() + rect.width() * live.share());
        ui.painter().rect_filled(line, radius.min(2), color);
    }
}

/// Where the hills go over a span of time: time and speed, with both ends cut.
fn hill_points(speeds: &[[f32; 2]], span: &std::ops::Range<f32>) -> Vec<[f32; 2]> {
    let mut points: Vec<[f32; 2]> = Vec::with_capacity(speeds.len() + 1);
    for (i, s) in speeds.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| speeds[i]);
        let between = |t: f32| {
            let Some(b) = before.filter(|b| s[0] > b[0]) else { return s[1] };
            b[1] + (s[1] - b[1]) * ((t - b[0]) / (s[0] - b[0])).clamp(0.0, 1.0)
        };
        if s[0] < span.start {
            continue;
        }
        if before.is_none_or(|b| b[0] < span.start) {
            points.push([span.start, between(span.start)]);
        }
        if s[0] > span.end {
            points.push([span.end, between(span.end)]);
            return points;
        }
        points.push(*s);
    }
    if let Some(last) = speeds.last().filter(|s| s[0] < span.end) {
        points.push([span.end, last[1]]);
    }
    points
}

fn paint_hills(
    ui: &Ui,
    rect: Rect,
    speeds: &[[f32; 2]],
    color: Color32,
    span: std::ops::Range<f32>,
    width: f32,
    glides: bool,
) {
    let points = hill_points(speeds, &span);
    if points.len() < 2 || width <= 0.0 {
        return;
    }
    let mut top = points.iter().map(|s| s[1]).fold(0.0, f32::max).max(1e-6) * 1.12;
    if glides {
        top = ui.ctx().animate_value_with_time(ui.scope_id().with("highest speed"), top, 0.5).max(1e-6);
    }
    let mut mesh = Mesh::default();
    for (i, [time, speed]) in points.iter().enumerate() {
        let x = rect.left() + rect.width() * ((time - span.start) / width).min(1.0);
        mesh.colored_vertex(pos2(x, rect.bottom() - rect.height() * (0.92 * speed / top).min(1.0)), color);
        mesh.colored_vertex(pos2(x, rect.bottom()), color);
        if i > 0 {
            let n = i as u32 * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
}

fn paint_ring(ui: &Ui, center: egui::Pos2, sight: &Sight) {
    const RADIUS: f32 = 16.0;
    let p = palette(ui.ctx());
    ui.painter().circle_stroke(center, RADIUS, Stroke::new(3.0, p.line));
    if sight.is_over() {
        let (icon, color) = sight.end(p);
        icon.paint_lines(ui.painter(), Rect::from_center_size(center, Vec2::splat(17.0)), color, 3.0);
        return;
    }
    let share = sight.live.map_or(0.0, |l| {
        let bytes = l.at.map_or(0, |n| sight.record.lines[n].files.iter().map(|f| f.bytes).sum::<u64>());
        let all = bytes * if sight.record.check { 2 } else { 1 };
        if all == 0 { 0.0 } else { (l.part_work as f32 / all as f32).min(1.0) }
    });
    let points = 40;
    let arc = (0..=(points as f32 * share) as usize).map(|i| {
        let turn = i as f32 / points as f32 * std::f32::consts::TAU;
        center + RADIUS * vec2(turn.sin(), -turn.cos())
    });
    ui.painter().line(arc.collect(), Stroke::new(3.0, p.pick));
    let text = format!("{:.0}", share * 100.0);
    text_at(ui, center, Align2::CENTER_CENTER, &text, bold(12.0), p.text);
}

fn round_button(ui: &mut Ui, center: egui::Pos2, icon: Icon, tip: &str, is_on: bool) -> bool {
    let p = palette(ui.ctx());
    let rect = Rect::from_center_size(center, Vec2::splat(36.0));
    let sense = if is_on { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.scope_id().with(tip), sense);
    let color = if is_on { p.pick } else { p.pick.gamma_multiply(0.4) };
    let fill = if is_on && response.hovered() { p.raised } else { p.surface };
    ui.painter().circle(center, 16.8, fill, Stroke::new(2.5, color));
    icon.paint_lines(ui.painter(), rect.shrink(9.0), color, 2.8);
    theme::focus_ring(ui, &response, rect, 18);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, is_on, tip));
    response.on_hover_text(tip).clicked()
}

fn steer(ui: &mut Ui, left: egui::Pos2, sight: &Sight) -> Option<Act> {
    let job = sight.job?;
    let is_on = !job.is_stopped();
    let (icon, tip) = if job.is_paused() { (Icon::Play, "Go on") } else { (Icon::Pause, "Pause") };
    let mut act = None;
    if round_button(ui, left + vec2(18.0, 0.0), icon, tip, is_on) {
        act = Some(Act::Pause(!job.is_paused()));
    }
    if round_button(ui, left + vec2(62.0, 0.0), Icon::Stop, "Stop after this photo", is_on) {
        act = Some(Act::Stop);
    }
    act
}

/// "Verify on", and what to be careful with.
fn paint_signs(ui: &mut Ui, at: egui::Pos2, sight: &Sight, size: f32, right: f32) -> Option<Act> {
    let p = palette(ui.ctx());
    let mut x = at.x;
    let mut sign = |icon: Icon, text: &str, color: Color32| {
        let rect = Rect::from_center_size(pos2(x + 8.0, at.y), Vec2::splat(size + 1.0));
        icon.paint_lines(ui.painter(), rect, color, 2.4);
        let text = theme::fit_text(ui.painter(), text, bold(size), color, (right - x - 20.0).max(0.0));
        x += 20.0 + text.size().x + 16.0;
        ui.painter().galley(pos2(rect.left() + size + 6.0, at.y - text.size().y / 2.0), text, color);
    };
    if sight.record.op.is_copying() && !sight.record.is_local() {
        let on = sight.record.check;
        sign(if on { Icon::Check } else { Icon::Cross }, if on { "Verify on" } else { "Verify off" }, p.muted);
    }
    if sight.is_running() && sight.quit != Quit::No {
        let what = if sight.quit == Quit::Stopping { "this photo is" } else { "all is" };
        sign(Icon::Info, &format!("NIPP closes when {what} done"), theme::LAMP);
        let rect = Rect::from_min_size(pos2(x, at.y - 13.0), vec2(84.0, 26.0));
        let mut act = None;
        theme::area(ui, rect, theme::row_layout(), |ui| {
            if Btn::new("Stay open").small().show(ui).clicked() {
                act = Some(Act::Stay);
            }
        });
        return act;
    }
    if !sight.is_over() && sight.live.is_some_and(|l| l.lost.is_none()) && !sight.cards.is_empty() {
        sign(Icon::Warning, &format!("Don't take out {}", sight.cards.join(" or ")), theme::LAMP);
    }
    None
}

/// Numbers at the right end: time, speed, photos and bytes.
fn numbers(sight: &Sight) -> [String; 3] {
    let r = sight.record;
    let over = sight.is_over();
    let time = match sight.live.filter(|_| !over) {
        None => {
            let (day, time) = facts::moment(r.began);
            format!("{day}, {time} · {}", facts::duration(r.ms as f32 / 1000.0))
        }
        Some(_) if sight.waits.is_some() => "Waiting".to_owned(),
        Some(live) => {
            let left = live.left().map_or("...".to_owned(), facts::duration);
            format!("{left} · {:.1} %", live.share() * 100.0)
        }
    };
    let speed = match sight.live.filter(|_| !over) {
        None if r.ms > 0 && !r.is_local() => format!("{} on average", speed_words(r.op, average(r))),
        Some(live) if live.is_running && !sight.is_held() => speed_words(r.op, live.speed),
        _ => String::new(),
    };
    let bytes = match sight.live {
        Some(live) if r.op.is_copying() => live.bytes(),
        _ => r.lines.iter().filter(|l| l.state == State::Done).flat_map(|l| &l.files).map(|f| f.bytes).sum(),
    };
    // How large new files get is a guess until they are there.
    let sizes = match over && r.op.is_making() {
        true => facts::size(bytes),
        false => format!("{} / {}", facts::size(bytes), facts::size(r.bytes)),
    };
    [time, speed, sizes]
}

fn paint_counts(ui: &Ui, right: egui::Pos2, sight: &Sight, size: f32) {
    let p = palette(ui.ctx());
    let r = sight.record;
    let (done, failed) = (r.done(), r.failed());
    let mut x = right.x - text_at(ui, right, Align2::RIGHT_CENTER, &format!(" of {}", r.lines.len()), regular(size), p.muted);
    let mut one = |icon: Icon, n: usize, color: Color32| {
        x -= text_at(ui, pos2(x, right.y), Align2::RIGHT_CENTER, &n.to_string(), bold(size), color) + 3.0;
        let rect = Rect::from_center_size(pos2(x - 7.0, right.y), Vec2::splat(14.0));
        icon.paint_lines(ui.painter(), rect, color, 2.6);
        x -= 22.0;
    };
    if failed > 0 {
        one(Icon::Cross, failed, p.error);
    }
    one(Icon::Check, done, p.text);
}

/// The upper part of the window.
fn header(ui: &mut Ui, rect: Rect, sight: &Sight, radius: u8) -> Option<Act> {
    let p = palette(ui.ctx());
    ui.painter().rect_filled(rect, radius, p.surface);
    paint_speed(ui, rect, sight, radius);
    let r = sight.record;
    let inner = rect.shrink2(vec2(16.0, 14.0));
    let big = Rect::from_min_size(inner.min + vec2(4.0, 0.0), Vec2::splat(44.0));
    icon_of(r.op).paint_lines(ui.painter(), big, p.text, 1.6);
    let left = inner.left() + 70.0;
    let [time, speed, bytes] = numbers(sight);
    let widest = [&time, &speed, &bytes].map(|t| theme::layout_text(ui, t.as_str(), heavy(15.0)).size().x);
    let width = inner.right() - widest.into_iter().fold(120.0, f32::max) - 16.0 - left;
    let y = |row: usize| inner.top() + 11.0 + row as f32 * 25.0;

    let now = sight.at().and_then(|l| l.files.first());
    let from = now.and_then(|f| f.from.parent());
    paint_path(ui, pos2(left, y(0)), &r.from, from, 16.0, width);
    if r.op.is_copying() || r.op.is_making() {
        paint_path(ui, pos2(left, y(1)), &r.to, now.and_then(|f| f.to.parent()), 16.0, width);
    } else {
        fitted(ui, pos2(left, y(1)), target_words(r), regular(15.0), p.muted, width);
    }
    if !sight.is_over() {
        let text = theme::layout_text(ui, sight.jobs.to_string(), bold(14.0));
        let x = big.center().x - (18.0 + text.size().x) / 2.0;
        let icon = Rect::from_center_size(pos2(x + 7.0, y(2)), Vec2::splat(15.0));
        Icon::Queue.paint(ui.painter(), icon, p.muted);
        ui.painter().galley(pos2(x + 19.0, y(2) - text.size().y / 2.0), text, p.text);
    }
    let lost = sight.live.is_some_and(|l| l.lost.is_some());
    fitted(ui, pos2(left, y(2)), &sight.what(), regular(15.0), if lost { theme::LAMP } else { p.text }, width);

    let right = inner.right();
    text_at(ui, pos2(right, y(0)), Align2::RIGHT_CENTER, &time, heavy(15.0), p.text);
    text_at(ui, pos2(right, y(1)), Align2::RIGHT_CENTER, &speed, regular(15.0), p.muted);
    paint_counts(ui, pos2(right, y(2)), sight, 15.0);

    let foot = inner.bottom() - 18.0;
    let mut act = None;
    let mut x = inner.left();
    if sight.is_running() {
        act = steer(ui, pos2(x, foot), sight);
        x += 96.0;
    }
    paint_ring(ui, pos2(right - 18.0, foot), sight);
    let bytes_left = right - 48.0 - text_at(ui, pos2(right - 48.0, foot), Align2::RIGHT_CENTER, &bytes, regular(15.0), p.muted);

    // what can be done with it now
    let mut buttons: Vec<(&str, Act, bool)> = Vec::new();
    if sight.is_over() {
        if !r.rest.is_empty() {
            let again = r.done() + r.failed() == r.lines.len();
            buttons.push((if again { "Try the failed again" } else { "Do the rest" }, Act::Rest, true));
        }
        if r.op == Op::Rename && r.done() > 0 && sight.job.is_some() {
            buttons.push(("Undo the new names", Act::UndoNames, false));
        }
        if let Some(to) = r.to.first() {
            buttons.push(("Open folder", Act::Open(to.clone()), false));
        }
    } else if let (Some(job), Some(place)) = (sight.job, sight.waits) {
        if place > 1 {
            buttons.push(("Do this one next", Act::Next(job.number), false));
        }
        buttons.push(("Take off the queue", Act::Drop(job.number), false));
    }
    let row = Rect::from_min_max(pos2(x, foot - 18.0), pos2(bytes_left - 16.0, foot + 18.0));
    theme::area(ui, row, theme::row_layout(), |ui| {
        for (text, what, is_first) in buttons {
            let look = if is_first { Look::Primary } else { Look::Plain };
            if Btn::new(text).small().look(look).show(ui).clicked() {
                act = Some(what);
            }
        }
        x = ui.min_rect().right() + if ui.min_rect().width() > 1.0 { 14.0 } else { 0.0 };
    });
    paint_signs(ui, pos2(x, foot), sight, 14.0, bytes_left - 16.0).or(act)
}

const HEADER: f32 = 145.0;
/// The bar at the top is as wide as the small window, if there is room.
const WIDE: f32 = 900.0;

impl App {
    /// The button at the top right, with a thin line under it that shows how
    /// far the running job is.
    pub fn jobs_button(&mut self, ui: &mut Ui) {
        let button = theme::icon_button(ui, Icon::Jobs, "Jobs and history");
        if let Some(job) = self.jobs.tasks.running() {
            let p = palette(ui.ctx());
            let live = job.live();
            let color = if job.is_paused() || live.lost.is_some() { p.muted } else { p.pick };
            let line = button.rect.shrink2(vec2(4.0, 0.0));
            let line = Rect::from_min_max(pos2(line.left(), line.bottom() - 1.0), pos2(line.right(), line.bottom() + 2.0));
            ui.painter().rect_filled(line, 2, p.line);
            let done = line.with_max_x(line.left() + line.width() * live.share().clamp(0.0, 1.0));
            ui.painter().rect_filled(done, 2, color);
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if button.clicked() {
            self.pop = None;
            self.jobs.window.open(false);
        }
    }

    fn cards_of(&self, job: &Job) -> Vec<String> {
        let drives = self.watcher.drives();
        let known = |root: &PathBuf| {
            let drive = drives.iter().find(|d| d.volume.root == *root)?;
            let what = if drive.kind == Kind::Card { "card" } else { "drive" };
            Some(format!("{what} {}", tasks::drive_name(root)))
        };
        job.drives.iter().filter_map(known).collect()
    }

    fn do_act(&mut self, act: Act, job: Option<Arc<Job>>, record: Option<Record>) {
        match act {
            Act::Pause(on) => job.iter().for_each(|j| j.pause(on)),
            Act::Stop => job.iter().for_each(|j| j.stop()),
            Act::Rest => {
                if let Some(record) = record {
                    self.do_the_rest(&record);
                    self.jobs.window.view = self.jobs.tasks.all().last().map(|j| View::Job(j.number));
                }
            }
            Act::UndoNames => {
                self.undo_rename();
                self.jobs.window.view = None;
            }
            Act::Open(folder) => crate::dialogs::open_file(&folder),
            Act::Next(number) => self.jobs.tasks.put_next(number),
            Act::Drop(number) => {
                if self.jobs.tasks.drop_waiting(number).is_some() {
                    self.jobs.window.shows.retain(|n| *n != number);
                    self.jobs.window.view = None;
                    self.toast("Taken off the queue");
                }
            }
            Act::Look(view) => self.jobs.window.view = Some(view),
            Act::Clear => self.jobs.history.clear(),
            Act::Resize => self.jobs.window.is_small = !self.jobs.window.is_small,
            Act::Close => {
                self.jobs.window.is_open = false;
                self.jobs.window.last = None;
            }
            Act::Stay => self.quit = Quit::No,
        }
    }

    /// The files of a job in a part of a page.
    pub fn job_list(&mut self, ui: &mut Ui, rect: Rect, job: &Arc<Job>) {
        let live = job.live();
        let sight = Sight {
            record: &live.record,
            live: Some(&live),
            job: Some(job),
            waits: None,
            jobs: 0,
            quit: Quit::No,
            cards: Vec::new(),
        };
        self.jobs.window.file_list(ui, rect, &sight);
    }

    // ---- the bar

    /// The bar that shows what runs, or what ended just now, if the window is
    /// closed. It goes to the right end of `room`. Returns where it starts.
    pub fn show_progress_bar(&mut self, ui: &mut Ui, room: Rect) -> Option<f32> {
        const STAYS: Duration = Duration::from_secs(6);
        let running = self.jobs.tasks.running();
        if let (None, Some((job, since))) = (&running, &self.jobs.window.last) {
            let is_clean = job.live().record.rest.is_empty();
            match STAYS.checked_sub(since.elapsed()) {
                Some(left) if is_clean => ui.ctx().request_repaint_after(left),
                None if is_clean => self.jobs.window.last = None,
                _ => {}
            }
        }
        let is_over = running.is_none();
        let job = running.or(self.jobs.window.last.as_ref().map(|(job, _)| job.clone()))?;
        if self.page == crate::app::Page::Convert && job.op == Op::Convert {
            return None; // the page shows it itself
        }
        if self.jobs.window.is_open {
            return None;
        }
        let p = palette(ui.ctx());
        let rect = room.with_min_x(room.right() - room.width().min(WIDE));
        // what there is no room for is left out
        let (has_steer, has_words, has_paths) = (rect.width() >= 230.0, rect.width() >= 400.0, rect.width() >= 760.0);
        let live = job.live();
        let sight = Sight {
            record: &live.record,
            live: Some(&live),
            job: Some(&job),
            waits: None,
            jobs: self.jobs.tasks.all().len(),
            quit: self.quit,
            cards: self.cards_of(&job),
        };
        let r = sight.record;
        let mut whole = ui.interact(rect, Id::unique("progress bar"), Sense::click());
        whole.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Show progress"));
        ui.painter().rect_filled(rect, 10, p.surface);
        paint_speed(ui, rect, &sight, 10);
        let mid = rect.center().y;
        let (upper, lower) = (mid - 9.0, mid + 8.5);
        let mut act = None;
        let mut x = rect.left() + 6.0;
        if !is_over && has_steer {
            act = steer(ui, pos2(x, mid), &sight);
            x += 88.0;
        }
        let icon = Rect::from_center_size(pos2(x + 12.0, mid), Vec2::splat(22.0));
        icon_of(r.op).paint(ui.painter(), icon, p.text);
        x += 34.0;

        let mut right = rect.right() - 36.0;
        let (icon, tip) = if is_over { (Icon::Cross, "Close") } else { (Icon::Expand, "Show progress") };
        theme::area(ui, Rect::from_center_size(pos2(right + 15.0, mid), Vec2::splat(30.0)), theme::row_layout(), |ui| {
            if theme::icon_button_with(ui, icon, tip, 30.0, false, false).clicked() {
                act = is_over.then_some(Act::Close);
                if !is_over {
                    self.jobs.window.open(true);
                }
            }
        });
        paint_ring(ui, pos2(right - 19.0, mid), &sight);
        right -= 46.0;
        let [time, speed, bytes] = numbers(&sight);
        if has_words {
            if has_paths {
                paint_counts(ui, pos2(right, upper), &sight, 12.5);
                let wide = text_at(ui, pos2(right, lower), Align2::RIGHT_CENTER, &bytes, regular(12.5), p.muted);
                right -= wide.max(92.0) + 14.0;
            }
            let first = text_at(ui, pos2(right, upper), Align2::RIGHT_CENTER, &time, heavy(13.0), p.text);
            let second = text_at(ui, pos2(right, lower), Align2::RIGHT_CENTER, &speed, regular(12.5), p.muted);
            right -= first.max(second).max(78.0) + 14.0;
            let mut left = x;
            if has_paths {
                let width = (right - left - 14.0) * 0.55;
                let now = sight.at().and_then(|l| l.files.first());
                paint_path(ui, pos2(left, upper), &r.from, now.and_then(|f| f.from.parent()), 13.0, width);
                if r.op.is_copying() || r.op.is_making() {
                    paint_path(ui, pos2(left, lower), &r.to, now.and_then(|f| f.to.parent()), 13.0, width);
                } else {
                    fitted(ui, pos2(left, lower), target_words(r), regular(12.5), p.muted, width);
                }
                left += width + 14.0;
            }
            let mut at = left;
            if !is_over && sight.jobs > 1 {
                Icon::Queue.paint(ui.painter(), Rect::from_center_size(pos2(at + 7.0, upper), Vec2::splat(14.0)), p.muted);
                at += 18.0;
                at += text_at(ui, pos2(at, upper), Align2::LEFT_CENTER, &sight.jobs.to_string(), bold(13.0), p.text) + 9.0;
            }
            fitted(ui, pos2(at, upper), &sight.what(), regular(13.0), p.text, right - at);
            act = paint_signs(ui, pos2(left, lower), &sight, 12.0, right).or(act);
        } else if right - x > 40.0 {
            let share = format!("{:.0} %", live.share() * 100.0);
            text_at(ui, pos2(right, mid), Align2::RIGHT_CENTER, &share, heavy(13.0), p.text);
        }
        if !has_paths {
            whole = whole.on_hover_text(format!("{}\n{}\n{speed}", sight.what(), time));
        }
        drop(live);
        if let Some(act) = act {
            self.do_act(act, Some(job), None);
        } else if whole.clicked() {
            self.jobs.window.open(self.jobs.window.is_small);
            self.jobs.window.view = Some(View::Job(job.number));
        }
        Some(rect.left())
    }

    // ---- the window

    pub fn show_progress(&mut self, ctx: &egui::Context) {
        self.jobs.history.update();
        let running = self.jobs.tasks.running();
        if let Some(job) = &running {
            // often enough for the speed to glide
            ctx.request_repaint_after(Duration::from_millis(if job.is_paused() { 150 } else { 25 }));
            let window = &mut self.jobs.window;
            if window.shows.contains(&job.number) {
                window.shows.retain(|n| *n != job.number);
                if self.dialog.is_none() && !window.is_open {
                    window.open(true);
                }
            }
        }
        if !self.jobs.window.is_open || self.dialog.is_some() {
            return;
        }
        let all = self.jobs.tasks.all();
        let last = self.jobs.window.last.as_ref().map(|(job, _)| job.clone());
        // what to look at, if that is still there
        let view = self.jobs.window.view.clone();
        let find = |n: u64| all.iter().chain(&last).find(|j| j.number == n).cloned();
        let past = |path: &Path| self.jobs.history.records.iter().find(|(file, _)| file == path).map(|(_, r)| r.clone());
        let (job, record) = match &view {
            Some(View::Job(n)) => (find(*n), None),
            Some(View::Past(path)) => (None, past(path)),
            None => (None, None),
        };
        let (job, record) = if job.is_none() && record.is_none() {
            let first = all.first().cloned().or(last);
            let record = if first.is_none() { self.jobs.history.records.first().map(|(_, r)| r.clone()) } else { None };
            (first, record)
        } else {
            (job, record)
        };
        let has_none = job.is_none() && record.is_none();
        let is_small = self.jobs.window.is_small && !has_none;

        let screen = ctx.content_rect().size();
        let size = if is_small {
            vec2((screen.x - 56.0).min(900.0), 30.0 + HEADER + 4.0)
        } else {
            vec2((screen.x - 56.0).min(1280.0), (screen.y - 56.0).min(860.0))
        };
        let p = palette(ctx);
        let frame = egui::Frame::new()
            .fill(p.background)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(9)
            .shadow(theme::popup_frame(ctx, 0).shadow);
        let backdrop = Color32::from_rgba_unmultiplied_const(0x1b, 0x20, 0x36, 0x99);
        let mut acts: Vec<Act> = Vec::new();
        let shown = egui::Modal::new(Id::unique("jobs")).backdrop_color(backdrop).frame(frame).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let title = rect.with_max_y(rect.top() + 30.0).shrink2(vec2(6.0, 0.0));
            acts.extend(self.window_title(ui, title, running.as_deref(), is_small, has_none));
            let body = Rect::from_min_max(pos2(rect.left() + 4.0, title.bottom()), rect.max - vec2(4.0, 4.0));
            let mut main = body;
            if !is_small {
                let left = body.with_max_x(body.left() + 272.0);
                let chosen = job.as_ref().map(|j| j.number);
                acts.extend(self.job_cards(ui, left, &all, chosen, record.as_ref()));
                main.min.x = left.right() + 12.0;
            }
            let live = job.as_ref().map(|j| j.live());
            let Some(record) = live.as_ref().map(|l| &l.record).or(record.as_ref()) else { return };
            let waits = |j: &Arc<Job>| all.iter().position(|o| o.number == j.number).filter(|_| !j.live.try_lock().is_ok_and(|l| l.is_running));
            let is_waiting = live.as_ref().is_some_and(|l| !l.is_running && !l.is_over);
            let sight = Sight {
                record,
                live: live.as_deref(),
                job: job.as_deref(),
                waits: job.as_ref().filter(|_| is_waiting).and_then(waits),
                jobs: all.len(),
                quit: self.quit,
                cards: job.as_ref().map_or(Vec::new(), |j| self.cards_of(j)),
            };
            acts.extend(header(ui, main.with_max_y(main.top() + HEADER), &sight, 6));
            if !is_small {
                let below = main.with_min_y(main.top() + HEADER + 8.0);
                self.jobs.window.details(ui, below, &sight);
            }
        });
        if shown.should_close() {
            acts.push(Act::Close);
        }
        for act in acts {
            let record = record.clone().or_else(|| job.as_ref().map(|j| j.live().record.clone()));
            self.do_act(act, job.clone(), record);
        }
    }

    fn window_title(&self, ui: &mut Ui, rect: Rect, running: Option<&Job>, small: bool, empty: bool) -> Option<Act> {
        let mut act = None;
        theme::area(ui, rect, theme::row_layout_right(), |ui| {
            let (icon, tip) = match running {
                Some(_) => (Icon::Shrink, "Shrink to the bar at the top (Esc)"),
                None => (Icon::Cross, "Close (Esc)"),
            };
            if theme::icon_button_with(ui, icon, tip, 25.0, false, false).clicked() {
                act = Some(Act::Close);
            }
        });
        theme::area(ui, rect.with_max_x(rect.right() - 30.0), theme::row_layout(), |ui| {
            if !empty {
                let tip = if small { "Show all jobs, files and the log" } else { "Show only the progress" };
                if theme::icon_button_with(ui, Icon::Side, tip, 25.0, !small, false).clicked() {
                    act = Some(Act::Resize);
                }
            }
            let text = match running {
                None => "Jobs and history".to_owned(),
                Some(job) => {
                    let live = job.live();
                    let more = match (&live.lost, job.is_paused()) {
                        (Some(_), _) => "waiting".to_owned(),
                        (_, true) => "paused".to_owned(),
                        _ => speed_words(job.op, live.speed),
                    };
                    format!("{:.1} % done, {more}", live.share() * 100.0)
                }
            };
            ui.label(RichText::new(text).font(heavy(13.0)));
        });
        act
    }

    /// The left column: jobs that run and wait, and those of before.
    fn job_cards(&self, ui: &mut Ui, rect: Rect, all: &[Arc<Job>], chosen: Option<u64>, record: Option<&Record>) -> Vec<Act> {
        let p = palette(ui.ctx());
        ui.painter().rect_filled(rect, 6, p.surface);
        let mut acts = Vec::new();
        let is_past = |file: &PathBuf, r: &Record| match &self.jobs.window.view {
            Some(View::Past(path)) => path == file,
            _ => chosen.is_none() && record == Some(r),
        };
        theme::area(ui, rect.shrink2(vec2(0.0, 6.0)), egui::Layout::top_down(egui::Align::Min), |ui| {
            ScrollArea::vertical().id_salt("jobs").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                card_title(ui, "Running", false);
                if all.is_empty() {
                    nothing_here(ui, "Nothing is running");
                }
                for (place, job) in all.iter().enumerate() {
                    let live = job.live();
                    let is_running = live.is_running;
                    let words = match (&live.lost, job.is_paused()) {
                        _ if !is_running => format!("{}: {}", place + 1, job.op.name()),
                        (Some(_), _) => format!("Waiting ({:.1} %)", live.share() * 100.0),
                        (_, true) => format!("Paused ({:.1} %)", live.share() * 100.0),
                        _ => format!("{} ({:.1} %)", job.op.name(), live.share() * 100.0),
                    };
                    let end = is_running.then_some((if job.is_paused() { Icon::Pause } else { Icon::Play }, p.keep));
                    let share = is_running.then(|| live.share());
                    let hit = job_card(ui, &live.record, &words, end, share, chosen == Some(job.number));
                    if !is_running {
                        let mut at = hit.rect.right_top() + vec2(-24.0, 20.0);
                        let mut small = |icon, tip: &str, what: Act| {
                            let area = Rect::from_center_size(at, Vec2::splat(26.0));
                            theme::area(ui, area, theme::row_layout(), |ui| {
                                ui.push_id((job.number, tip), |ui| {
                                    if theme::icon_button_with(ui, icon, tip, 26.0, false, false).clicked() {
                                        acts.push(what);
                                    }
                                });
                            });
                            at.x -= 28.0;
                        };
                        small(Icon::Cross, "Take off the queue", Act::Drop(job.number));
                        if place > 1 {
                            small(Icon::Next, "Do this one next", Act::Next(job.number));
                        }
                    }
                    if hit.clicked() {
                        acts.push(Act::Look(View::Job(job.number)));
                    }
                }
                ui.add_space(8.0);
                let records = &self.jobs.history.records;
                if card_title(ui, "History", !records.is_empty()) {
                    acts.push(Act::Clear);
                }
                if records.is_empty() {
                    nothing_here(ui, "Nothing yet");
                }
                for (file, r) in records {
                    let sight = Sight { record: r, live: None, job: None, waits: None, jobs: 0, quit: Quit::No, cards: Vec::new() };
                    let (day, time) = facts::moment(r.began);
                    if job_card(ui, r, &format!("{day}, {time}"), Some(sight.end(p)), None, is_past(file, r)).clicked() {
                        acts.push(Act::Look(View::Past(file.clone())));
                    }
                }
            });
        });
        acts
    }
}

/// Returns whether the bin beside the title was clicked.
fn card_title(ui: &mut Ui, text: &str, with_bin: bool) -> bool {
    let p = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line));
    ui.painter().text(rect.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, text, bold(14.0), p.muted);
    let mut hit = false;
    if with_bin {
        let at = Rect::from_center_size(rect.right_center() - vec2(24.0, 0.0), Vec2::splat(28.0));
        theme::area(ui, at, theme::row_layout(), |ui| {
            hit = theme::icon_button_with(ui, Icon::Bin, "Clear the history", 28.0, false, false).clicked();
        });
    }
    hit
}

fn nothing_here(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let p = palette(ui.ctx());
    ui.painter().text(rect.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, text, regular(13.0), p.muted);
}

fn job_card(
    ui: &mut Ui,
    r: &Record,
    title: &str,
    end: Option<(Icon, Color32)>,
    share: Option<f32>,
    is_chosen: bool,
) -> egui::Response {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 82.0), Sense::click());
    if is_chosen || response.hovered() {
        ui.painter().rect_filled(rect, 0, p.raised);
    }
    if is_chosen {
        ui.painter().rect_filled(rect.with_max_x(rect.left() + 3.0), 0, p.pick);
    }
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let (left, right) = (rect.left() + 14.0, rect.right() - 16.0);
    let y = |row: usize| rect.top() + 20.0 + row as f32 * 22.0;
    icon_of(r.op).paint(ui.painter(), Rect::from_center_size(pos2(left + 8.0, y(0)), Vec2::splat(17.0)), p.muted);
    fitted(ui, pos2(left + 25.0, y(0)), title, bold(13.0), p.text, right - left - 50.0);
    if let Some((icon, color)) = end {
        icon.paint_lines(ui.painter(), Rect::from_center_size(pos2(right - 8.0, y(0)), Vec2::splat(17.0)), color, 3.0);
    }
    if let Some(share) = share {
        let line = Rect::from_min_size(pos2(left, y(0) + 12.0), vec2(right - left, 3.0));
        ui.painter().rect_filled(line, 1, p.line);
        ui.painter().rect_filled(line.with_max_x(left + line.width() * share), 1, p.pick);
    }
    let end = match r.op {
        Op::Copy | Op::Move | Op::Export | Op::Convert => r.to.first().map(|t| t.display().to_string()).unwrap_or_default(),
        Op::Delete if r.for_good => "For good".to_owned(),
        Op::Delete => crate::system::BIN.to_owned(),
        _ => "New names".to_owned(),
    };
    let from = r.from.first().map(|f| f.display().to_string()).unwrap_or_default();
    for (row, text, number) in [(1, from, r.lines.len().to_string()), (2, end, facts::size(r.bytes))] {
        let width = text_at(ui, pos2(right, y(row)), Align2::RIGHT_CENTER, &number, regular(13.0), p.muted);
        fitted(ui, pos2(left, y(row)), &text, regular(13.0), p.text, right - left - width - 10.0);
    }
    theme::focus_ring(ui, &response, rect, 0);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_chosen, title));
    let folders = r.from.iter().chain(&r.to).map(|f| f.display().to_string()).collect::<Vec<_>>().join("\n");
    response.on_hover_text(folders)
}

impl Progress {
    fn details(&mut self, ui: &mut Ui, rect: Rect, sight: &Sight) {
        let p = palette(ui.ctx());
        ui.painter().rect_filled(rect, 6, p.surface);
        let tabs = rect.with_max_y(rect.top() + 40.0);
        let mut x = tabs.left() + 16.0;
        for (tab, name) in [(Tab::Files, "File list"), (Tab::Status, "Status"), (Tab::Log, "Log")] {
            let text = theme::layout_text(ui, name, bold(14.0));
            let area = Rect::from_min_size(pos2(x, tabs.top()), vec2(text.size().x, 40.0));
            let hit = ui.interact(area.expand2(vec2(8.0, 0.0)), ui.scope_id().with(name), Sense::click());
            let is_on = self.tab == tab;
            let color = if is_on || hit.hovered() { p.text } else { p.muted };
            if is_on {
                let line = Rect::from_min_max(pos2(area.left(), area.bottom() - 3.0), area.max);
                ui.painter().rect_filled(line, 1, p.pick);
            }
            ui.painter().galley(area.center() - text.size() / 2.0, text, color);
            theme::focus_ring(ui, &hit, hit.rect.shrink(2.0), 5);
            hit.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_on, name));
            if hit.clicked() {
                self.tab = tab;
            }
            x += area.width() + 26.0;
        }
        ui.painter().hline(rect.x_range(), tabs.bottom(), Stroke::new(1.0, p.line));
        let body = rect.with_min_y(tabs.bottom() + 1.0);
        match self.tab {
            Tab::Files => self.file_list(ui, body, sight),
            Tab::Status => status(ui, body.shrink2(vec2(16.0, 12.0)), sight),
            Tab::Log => log_page(ui, body, sight),
        }
    }

    fn file_list(&mut self, ui: &mut Ui, rect: Rect, sight: &Sight) {
        const ROW: f32 = 27.0;
        let p = palette(ui.ctx());
        let r = sight.record;
        let fits = |line: &&Line| match self.show {
            Show::All => true,
            Show::Done => line.state == State::Done,
            Show::Failed => matches!(line.state, State::Failed(_)),
            Show::Left => !matches!(line.state, State::Done | State::Failed(_)),
        };
        let at = sight.live.and_then(|l| l.at);
        // photo, its place in the list, and which file of it
        let shown = r.lines.iter().enumerate().filter(|(_, l)| fits(l));
        let rows: Vec<(usize, usize)> = shown.flat_map(|(n, l)| (0..l.files.len()).map(move |f| (n, f))).collect();
        let photos = rows.iter().filter(|(_, f)| *f == 0).count();

        let foot = rect.with_min_y(rect.bottom() - 46.0).shrink2(vec2(16.0, 0.0));
        ui.painter().hline(rect.x_range(), foot.top(), Stroke::new(1.0, p.line));
        theme::area(ui, foot, theme::row_layout(), |ui| {
            let files = count(rows.len(), "file");
            let text = if r.part == tasks::Part::Stray { files } else { format!("{files}, {}", count(photos, "photo")) };
            caption(ui, text);
        });
        theme::area(ui, foot, theme::row_layout_right(), |ui| {
            let choices =
                [(Show::All, "All items"), (Show::Done, "Done"), (Show::Failed, "Failed"), (Show::Left, "Not done")];
            if let Some(show) = theme::dropdown(ui, "items", self.show, &choices, vec2(130.0, 30.0)) {
                self.show = show;
            }
            ui.add_space(10.0);
            if sight.is_running() {
                theme::tiny_switch(ui, &mut self.follows, "Auto-scroll");
            }
        });

        let with_sums = r.op.is_copying();
        let head = rect.with_max_y(rect.top() + 26.0);
        let end = rect.right() - 20.0;
        let result = 170.0;
        let sum = if with_sums { 96.0 } else { 0.0 };
        let cell = [end - result, end - result - sum - 8.0, end - result - sum - 16.0];
        for (x, align, text) in [
            (rect.left() + 42.0, Align2::LEFT_CENTER, "Path"),
            (cell[2], Align2::RIGHT_CENTER, "Size"),
            (cell[1], Align2::LEFT_CENTER, if with_sums { "Checksum" } else { "" }),
            (cell[0], Align2::LEFT_CENTER, "Result"),
        ] {
            ui.painter().text(pos2(x, head.center().y), align, text, bold(12.0), p.muted);
        }
        let list = Rect::from_min_max(head.left_bottom(), foot.right_top() + vec2(16.0, 0.0));
        ui.painter().rect_filled(list, 0, p.background);
        if rows.is_empty() {
            ui.painter().text(list.center_top() + vec2(0.0, 30.0), Align2::CENTER_CENTER, "No files here", regular(14.0), p.muted);
            return;
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list));
        child.spacing_mut().item_spacing.y = 0.0;
        let mut area = ScrollArea::vertical().id_salt("files").auto_shrink(false);
        if let (Some(job), Some(at)) = (sight.job.filter(|_| self.follows), at)
            && self.scrolled_to != Some((job.number, at))
            && let Some(row) = rows.iter().position(|(n, _)| *n == at)
        {
            self.scrolled_to = Some((job.number, at));
            let most = (rows.len() as f32 * ROW - list.height()).max(0.0);
            area = area.vertical_scroll_offset((row as f32 * ROW - list.height() / 2.0).clamp(0.0, most));
        }
        area.show_rows(&mut child, ROW, rows.len(), |ui, range| {
            for (n, f) in &rows[range] {
                let line = &r.lines[*n];
                let file = &line.files[*f];
                let (row, response) = ui.allocate_exact_size(vec2(list.width() - 8.0, ROW), Sense::hover());
                let is_now = at == Some(*n);
                if is_now {
                    ui.painter().rect_filled(row, 0, p.pick.gamma_multiply(0.16));
                } else if response.hovered() {
                    ui.painter().rect_filled(row, 0, p.surface);
                }
                let mid = row.center().y;
                let is_marks = file.from.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"));
                let icon = if is_marks { Icon::File } else { Icon::Photo };
                icon.paint(ui.painter(), Rect::from_center_size(pos2(row.left() + 24.0, mid), Vec2::splat(15.0)), p.muted);
                let folder = file.from.parent().map(|f| f.display().to_string()).unwrap_or_default();
                let divider = std::path::MAIN_SEPARATOR;
                let name = crate::files::file_name(&file.from);
                let new = crate::files::file_name(&file.to);
                let right = cell[2] - 74.0;
                let mut x = row.left() + 42.0;
                let named = theme::layout_text(ui, name.as_str(), bold(13.0)).size().x;
                let start = theme::fit_text(
                    ui.painter(),
                    &format!("{folder}{divider}"),
                    regular(13.0),
                    p.muted,
                    ((right - x) * 0.6).min(right - x - named).max(0.0),
                );
                let width = start.size().x;
                ui.painter().galley(pos2(x, mid - start.size().y / 2.0), start, p.muted);
                x += width;
                x += text_at(ui, pos2(x, mid), Align2::LEFT_CENTER, &name, bold(13.0), p.text);
                if !new.is_empty() && new != name {
                    let arrow = Rect::from_center_size(pos2(x + 15.0, mid), Vec2::splat(13.0));
                    Icon::Arrow.paint(ui.painter(), arrow, p.muted);
                    fitted(ui, pos2(x + 28.0, mid), &new, bold(13.0), p.text, right - x - 28.0);
                }
                let size = if file.bytes > 0 { facts::size(file.bytes) } else { String::new() };
                text_at(ui, pos2(cell[2], mid), Align2::RIGHT_CENTER, &size, regular(13.0), p.muted);
                if let Some(sum) = file.sum {
                    let short = format!("{:04X}:{:04X}", sum >> 48, sum >> 32 & 0xffff);
                    text_at(ui, pos2(cell[1], mid), Align2::LEFT_CENTER, &short, regular(12.5), p.muted);
                }
                let sign = |icon: Icon, color| {
                    let rect = Rect::from_center_size(pos2(cell[0] + 7.0, mid), Vec2::splat(14.0));
                    icon.paint_lines(ui.painter(), rect, color, 2.8);
                };
                let say = |x: f32, text: &str, color| fitted(ui, pos2(cell[0] + x, mid), text, regular(13.0), color, result - x);
                match &line.state {
                    State::Done => sign(Icon::Check, p.keep),
                    State::Failed(why) => {
                        sign(Icon::Cross, p.error);
                        if *f == 0 {
                            say(20.0, why, p.error);
                        }
                    }
                    State::Checking => say(0.0, "Checking", p.text),
                    State::Working => {
                        let all: u64 = line.files.iter().map(|f| f.bytes).sum::<u64>().max(1);
                        let part = sight.live.map_or(0, |l| l.part.min(all));
                        say(0.0, &format!("{} %", part * 100 / all), p.text);
                    }
                    State::Waiting => say(0.0, "Waiting", p.muted),
                    State::Left => say(0.0, "Not done", p.muted),
                }
                response.on_hover_ui_at_pointer(|ui| {
                    ui.label(file.from.display().to_string());
                    if !new.is_empty() {
                        ui.label(format!("to {}", file.to.display()));
                    }
                    if let Some(sum) = file.sum {
                        ui.label(format!("Checksum (XXH64) {sum:016x}"));
                    }
                    if let State::Failed(why) = &line.state {
                        ui.label(RichText::new(why).color(p.error));
                    }
                });
            }
        });
    }
}

/// How much is done of what, in a table.
fn status(ui: &mut Ui, rect: Rect, sight: &Sight) {
    let p = palette(ui.ctx());
    let r = sight.record;
    let (done, failed): (Vec<&Line>, Vec<&Line>) = {
        let of = |is: fn(&State) -> bool| r.lines.iter().filter(|l| is(&l.state)).collect::<Vec<_>>();
        (of(|s| *s == State::Done), of(|s| matches!(s, State::Failed(_))))
    };
    let rest: Vec<&Line> =
        r.lines.iter().filter(|l| !matches!(l.state, State::Done | State::Failed(_))).collect();
    let all: Vec<&Line> = r.lines.iter().collect();
    let cells = |lines: &[&Line]| -> [String; 4] {
        let folders: std::collections::HashSet<_> =
            lines.iter().filter_map(|l| l.files.first()?.from.parent()).collect();
        let files = lines.iter().flat_map(|l| &l.files);
        let bytes = files.clone().map(|f| f.bytes).sum();
        [folders.len().to_string(), lines.len().to_string(), files.count().to_string(), facts::size(bytes)]
    };
    let ms = sight.live.map_or(r.ms, Live::ms);
    let time = format!("{:02}:{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    let speed = if ms > 0 { speed_words(r.op, average(&Record { ms, ..r.clone() })) } else { String::new() };
    let show = |all: &[PathBuf]| all.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" and ");

    // the first part is a title if there are no cells
    type Row = (String, Option<[String; 4]>, [String; 2], Color32);
    let none = || [String::new(), String::new()];
    let mut rows: Vec<Row> = vec![(show(&r.from), None, [time, speed], p.text)];
    let part = |to_do: &str, did: String| {
        let mut part: Vec<Row> = vec![
            (to_do.to_owned(), Some(cells(&rest)), none(), p.text),
            (did, Some(cells(&done)), none(), p.text),
        ];
        if !failed.is_empty() {
            part.push(("Failed".to_owned(), Some(cells(&failed)), none(), p.error));
        }
        part
    };
    let did = if r.op.is_copying() { "Read".to_owned() } else { r.op.done().to_owned() };
    rows.extend(part(if r.op.is_copying() { "Still to read" } else { "Still to do" }, did));
    for to in &r.to {
        let free = system::free_space(&system::root(to)).map_or(String::new(), |f| format!("Free: {}", facts::size(f)));
        rows.push((to.display().to_string(), None, ["Destination".to_owned(), free], p.text));
        let and = if r.check && !r.is_local() { " and checked" } else { "" };
        rows.extend(part("Still to do", format!("{}{and}", r.op.done())));
    }
    rows.push(("Total".to_owned(), Some(cells(&all)), none(), p.text));

    theme::area(ui, rect, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(sight.what()).font(bold(14.0)));
        });
        let share = sight.live.map_or(1.0, Live::share);
        theme::progress(ui, share);
        ui.add_space(6.0);
        ScrollArea::vertical().id_salt("status").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width() - 8.0;
            let step = (width * 0.62 / 6.0).min(120.0);
            let column = |n: usize| width - step * (5 - n) as f32;
            let mut row = |title: &str, cells: &[String], is_head: bool, color: Color32| {
                let (rect, _) = ui.allocate_exact_size(vec2(width, 29.0), Sense::hover());
                ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line));
                let font = |size| if is_head { bold(size) } else { regular(size) };
                let first = if cells.len() > 2 { column(0) - 60.0 } else { column(3) };
                fitted(ui, rect.left_center() + vec2(if is_head { 4.0 } else { 18.0 }, 0.0), title, font(13.5), color, first - 20.0);
                for (n, text) in cells.iter().enumerate() {
                    let n = if cells.len() == 2 { n + 4 } else { n };
                    let at = pos2(rect.left() + column(n), rect.center().y);
                    ui.painter().text(at, Align2::RIGHT_CENTER, text, font(13.0), if is_head { p.muted } else { color });
                }
            };
            let head = ["Folders", "Photos", "Files", "Size", "Time", "Speed"].map(str::to_owned);
            row("", &head, true, p.muted);
            for (title, cells, more, color) in &rows {
                match cells {
                    Some(cells) => row(title, cells, false, *color),
                    None => row(title, more, true, *color),
                }
            }
            if !sight.is_over() {
                ui.add_space(8.0);
                caption(ui, "The PC stays awake until the queue is done. If a card is taken out, the job waits and goes on when it is back.");
            }
        });
    });
}

/// The next larger round number.
fn round_up(value: f32) -> f32 {
    let base = 10f32.powf(value.max(1e-6).log10().floor());
    [1.0, 2.0, 3.0, 5.0, 10.0].map(|m| m * base).into_iter().find(|v| *v >= value).unwrap_or(value)
}

fn log_page(ui: &mut Ui, rect: Rect, sight: &Sight) {
    let p = palette(ui.ctx());
    let r = sight.record;
    let ms = sight.live.map_or(r.ms, Live::ms);
    let plot = rect.with_max_y(rect.top() + (rect.height() * 0.36).clamp(120.0, 230.0));
    let marks = plot.with_max_y(plot.top() + 28.0);
    let field = plot.with_min_y(marks.bottom());
    let seconds = (ms as f32 / 1000.0).max(8.0);
    let unit = if r.op.is_copying() { 1e6 } else if r.op.is_making() { 1.0 / 60.0 } else { 1.0 };
    let top = round_up(r.speeds.iter().map(|s| s[1] / unit).fold(if r.op.is_making() { 0.1 } else { 1.0 }, f32::max) * 1.02) * unit;
    let x = |s: f32| field.left() + field.width() * s / seconds;
    let y = |v: f32| field.bottom() - field.height() * v / top;
    let steps = [1.0, 2.0, 5.0, 10.0, 15.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 3600.0];
    let step = steps.into_iter().find(|s| seconds / s <= 7.0).unwrap_or(7200.0);
    let mut at = step;
    while at < seconds * 0.9 {
        ui.painter().vline(x(at), field.y_range(), Stroke::new(1.0, p.line));
        let text = match (at as u32 / 60, at as u32 % 60) {
            (0, s) => format!("{s} s"),
            (m, 0) => format!("{m} min"),
            (m, s) => format!("{m} min {s} s"),
        };
        text_at(ui, pos2(x(at), marks.center().y), Align2::CENTER_CENTER, &text, regular(12.0), p.muted);
        at += step;
    }
    let most = marks.right_center() - vec2(12.0, 0.0);
    text_at(ui, most, Align2::RIGHT_CENTER, &speed_words(r.op, top), regular(12.0), p.muted);
    ui.painter().hline(field.x_range(), field.center().y, Stroke::new(1.0, p.line));
    ui.painter().hline(field.x_range(), field.bottom(), Stroke::new(1.0, p.line));
    let mut mesh = Mesh::default();
    let points: Vec<egui::Pos2> = r.speeds.iter().map(|s| pos2(x(s[0]), y(s[1]))).collect();
    let first = points.first().map(|f| pos2(field.left(), f.y));
    let points: Vec<egui::Pos2> = first.into_iter().chain(points).collect();
    let fill = p.pick.gamma_multiply(0.30);
    for (i, point) in points.iter().enumerate() {
        mesh.colored_vertex(*point, fill);
        mesh.colored_vertex(pos2(point.x, field.bottom()), fill);
        if i > 0 {
            let n = i as u32 * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
    ui.painter().line(points, Stroke::new(1.5, p.pick));
    let mean = average(&Record { ms, lines: r.lines.clone(), op: r.op, ..Record::default() });
    if mean > 0.0 && mean <= top && !r.is_local() {
        ui.painter().hline(field.x_range(), y(mean), Stroke::new(1.0, p.text.gamma_multiply(0.6)));
        let at = pos2(field.left() + 10.0, y(mean) - 10.0);
        text_at(ui, at, Align2::LEFT_CENTER, &format!("{} on average", speed_words(r.op, mean)), bold(12.0), p.text);
    }
    let over = ui.interact(field, ui.scope_id().with("plot"), Sense::hover());
    if let Some(mouse) = over.hover_pos() {
        let near = r.speeds.iter().min_by(|a, b| (x(a[0]) - mouse.x).abs().total_cmp(&(x(b[0]) - mouse.x).abs()));
        if let Some(near) = near {
            let at = pos2(x(near[0]), y(near[1]));
            ui.painter().vline(at.x, field.y_range(), Stroke::new(1.0, p.muted));
            ui.painter().circle_filled(at, 4.0, p.pick);
            let text = format!("{}\n{}", speed_words(r.op, near[1]), facts::duration(near[0]));
            over.on_hover_text_at_pointer(text);
        }
    }

    let below = rect.with_min_y(plot.bottom() + 10.0).shrink2(vec2(16.0, 0.0));
    let left = below.with_max_x(below.left() + 220.0);
    let right = below.with_min_x(left.right() + 16.0).with_max_y(below.bottom() - 12.0);
    theme::area(ui, left, egui::Layout::top_down(egui::Align::Min), |ui| {
        ScrollArea::vertical().id_salt("steps").auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for (n, (what, when, _)) in r.steps.iter().enumerate() {
                let is_now = n + 1 == r.steps.len();
                let color = if is_now { p.text } else { p.muted };
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    ui.label(RichText::new(format!("{}. {what}", n + 1)).font(bold(13.0)).color(color));
                    ui.label(RichText::new(facts::moment(*when).1).font(regular(12.5)).color(p.muted));
                });
            }
        });
    });
    ui.painter().rect_filled(right, 6, p.background);
    theme::area(ui, right.shrink(10.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ScrollArea::vertical().id_salt("log").auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (when, what) in &r.log {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().interact_size.y = 17.0;
                    let seconds = when.rem_euclid(60);
                    let time = format!("{}:{seconds:02}", facts::moment(*when).1);
                    ui.label(RichText::new(time).font(regular(12.5)).color(p.muted));
                    let color = if what.starts_with('!') { p.error } else { p.text };
                    ui.label(RichText::new(what).font(regular(13.0)).color(color));
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hills_are_cut_at_both_ends_of_the_time_shown() {
        let speeds = [[1.0, 10.0], [2.0, 20.0], [3.0, 40.0]];
        assert_eq!(hill_points(&speeds, &(1.5..2.5)), [[1.5, 15.0], [2.0, 20.0], [2.5, 30.0]]);
        // before the first and after the last the speed stays the same
        assert_eq!(hill_points(&speeds, &(0.0..4.0)), [[0.0, 10.0], [1.0, 10.0], [2.0, 20.0], [3.0, 40.0], [4.0, 40.0]]);
        assert!(hill_points(&[], &(0.0..4.0)).is_empty());
        // all is over before the part that is shown
        assert_eq!(hill_points(&speeds, &(5.0..6.0)).len(), 1);
    }
}
