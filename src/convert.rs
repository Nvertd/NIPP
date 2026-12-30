//! UV/IR Convert: white balance and channel swap for photos from ultraviolet,
//! infrared and full-spectrum cameras, with a view of before and after.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use egui::{
    Align, Align2, Color32, ColorImage, CursorIcon, Id, Pos2, Rect, RectAlign, RichText, ScrollArea, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use image::RgbImage;

use crate::app::{App, Pop};
use crate::cards;
use crate::color::Space;
use crate::develop::{Mode, SWAPS, Swap};
use crate::dialogs::Dialog;
use crate::exports::{STRIP, View};
use crate::facts::{self, count};
use crate::file_page::{badge_on, foot, page_title};
use crate::icons::Icon;
use crate::keys::Action;
use crate::loader::{Size, WHOLE, paint_texture};
use crate::log;
use crate::page::{BAR, FILM_GAP, Film, config_button};
use crate::picture;
use crate::raw::{Balance, Picture16, Raw, share_rows};
use crate::settings::Settings;
use crate::tasks::{Job, Op, State};
use crate::theme::{self, Btn, FIELD, Label, Look, bold, caption, palette, regular};
use crate::viewer::Viewer;

/// Photos opened as RAW that are kept, with one or two pictures each.
const KEPT: usize = 7;
/// The long edge of the picture that follows the sliders.
const QUICK: u32 = 1500;

const LEAST: f32 = 0.25;
const MOST: f32 = 4.0;

/// A white balance, to find its picture again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Camera,
    Auto,
    Manual([u32; 3]),
}

impl Key {
    fn new(balance: Balance) -> Key {
        match balance {
            Balance::Camera => Key::Camera,
            Balance::Auto => Key::Auto,
            Balance::Manual(f) => Key::Manual(f.map(f32::to_bits)),
        }
    }

    fn balance(self) -> Balance {
        match self {
            Key::Camera => Balance::Camera,
            Key::Auto => Balance::Auto,
            Key::Manual(f) => Balance::Manual(f.map(f32::from_bits)),
        }
    }
}

/// A RAW as it looks with one white balance, half as wide as it is.
struct Shot {
    whole: RgbImage,
    small: RgbImage,
}

enum News {
    /// The factors of the camera and of the auto white balance.
    Factors(usize, [Option<[f32; 3]>; 2]),
    Shot(usize, Key, Result<Arc<Shot>, String>),
}

#[derive(Default)]
struct Wanted {
    /// What to make, the most urgent first.
    all: Vec<(usize, PathBuf, Key)>,
    is_closed: bool,
}

#[derive(Default)]
struct Desk {
    wanted: Mutex<Wanted>,
    wake: Condvar,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Opens RAWs one after the other, on its own thread. A photo stays open for
/// as long as its white balance changes.
fn open_raws(desk: &Desk, tell: &Sender<News>, ctx: &egui::Context) {
    let next = |stay: Option<usize>| -> Option<(usize, PathBuf, Key)> {
        let mut wanted = desk.lock();
        loop {
            if wanted.is_closed {
                return None;
            }
            if let Some(first) = wanted.all.first() {
                return (stay.is_none() || stay == Some(first.0)).then(|| first.clone());
            }
            wanted = desk.wake.wait(wanted).unwrap_or_else(|e| e.into_inner());
        }
    };
    let send = |news: News| {
        if let News::Shot(id, key, _) = &news {
            desk.lock().all.retain(|(i, _, k)| (i, k) != (id, key));
        }
        _ = tell.send(news);
        ctx.request_repaint();
    };
    loop {
        let Some((id, path, first)) = next(None) else {
            if desk.lock().is_closed {
                return;
            }
            continue;
        };
        let started = std::time::Instant::now();
        let bytes = std::fs::read(&path).map_err(|e| e.to_string());
        let raw = bytes.as_ref().map_err(String::clone).and_then(|bytes| Raw::open(bytes));
        let raw = match raw {
            Ok(raw) => raw,
            Err(why) => {
                log::write(&format!("ERROR {} can't be opened as RAW: {why}", path.display()));
                send(News::Shot(id, first, Err(why)));
                continue;
            }
        };
        send(News::Factors(id, [raw.factors(Balance::Camera), raw.factors(Balance::Auto)]));
        let mut is_first = true;
        while let Some((_, _, key)) = next(Some(id)) {
            let threads = picture::threads();
            let made = raw.quick_preview(key.balance(), threads).map(Ok);
            // cameras without the quick way take a whole development each
            let made = made.unwrap_or_else(|| {
                Raw::open(bytes.as_ref().map_err(String::clone)?)?.preview(key.balance(), threads)
            });
            if std::mem::take(&mut is_first) {
                log::write(&format!("{} opened as RAW in {:.1} s", path.display(), started.elapsed().as_secs_f32()));
            }
            send(News::Shot(id, key, made.map(|made| Arc::new(shot(&made, threads)))));
        }
    }
}

fn shot(made: &Picture16, threads: usize) -> Shot {
    let mut data = vec![0u8; made.data.len()];
    let row = made.width * 3;
    share_rows(&mut data, row, threads, |first, rows| {
        for (out, value) in rows.iter_mut().zip(&made.data[first * row..]) {
            *out = ((*value as u32 + 128) / 257) as u8;
        }
    });
    let whole = RgbImage::from_raw(made.width as u32, made.height as u32, data).unwrap_or_default();
    let small = picture::fit_within(&whole, QUICK);
    Shot { whole, small }
}

/// The picture with its channels swapped, for the screen.
fn on_screen(image: &RgbImage, swap: Option<Swap>, table: Option<&[Vec<u8>; 3]>) -> ColorImage {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let order = swap.map_or([0, 1, 2], Swap::order);
    let mut pixels = vec![Color32::BLACK; w * h];
    let from = image.as_raw().as_chunks::<3>().0;
    share_rows(&mut pixels, w.max(1), picture::threads(), |first, rows| {
        for (out, px) in rows.iter_mut().zip(&from[first * w..]) {
            let px = match table {
                Some(t) => [t[0][px[0] as usize], t[1][px[1] as usize], t[2][px[2] as usize]],
                None => *px,
            };
            *out = Color32::from_rgb(px[order[0]], px[order[1]], px[order[2]]);
        }
    });
    ColorImage::new([w, h], pixels)
}

/// Raises or lowers each color of an sRGB picture.
fn tables(by: [f32; 3]) -> [Vec<u8>; 3] {
    let least = by.iter().copied().fold(f32::MAX, f32::min).max(1e-3);
    // like the RAW: nothing gets darker than it was
    by.map(|by| {
        let change = |v: u8| {
            let light = Space::Srgb.decode(v as f64 / 255.0) * (by / least) as f64;
            (Space::Srgb.encode(light.min(1.0)) * 255.0).round() as u8
        };
        (0..=255).map(change).collect()
    })
}

/// A texture, and what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shows {
    photo: usize,
    key: Key,
    swap: Option<Swap>,
    is_exact: bool,
}

#[derive(Default)]
struct Pane {
    shows: Option<Shows>,
    texture: Option<TextureHandle>,
}

pub struct Convert {
    /// The photo in view.
    cur: Option<usize>,
    viewer: Viewer,
    /// Where the line between two pictures is, 0 to 1 across the photo.
    cut: f32,
    /// Where the photo was painted last.
    place: Rect,
    panes: HashMap<View, Pane>,
    shots: Vec<(usize, Key, Result<Arc<Shot>, String>)>,
    factors: HashMap<usize, [Option<[f32; 3]>; 2]>,
    desk: Arc<Desk>,
    news: Receiver<News>,
    shows_log: bool,
    strip_shown: Option<(usize, u32)>,
    /// Photos that were left out, as they aren't RAW.
    left_out: usize,
    /// The job that ran last here, for the log.
    job: Option<Arc<Job>>,
}

impl Drop for Convert {
    fn drop(&mut self) {
        self.desk.lock().is_closed = true;
        self.desk.wake.notify_all();
    }
}

impl Convert {
    pub fn new(ctx: &egui::Context) -> Convert {
        let (tell, news) = channel();
        let desk = Arc::new(Desk::default());
        let (own, ctx) = (desk.clone(), ctx.clone());
        std::thread::spawn(move || open_raws(&own, &tell, &ctx));
        Convert {
            cur: None,
            viewer: Viewer::default(),
            cut: 0.5,
            place: Rect::NOTHING,
            panes: HashMap::new(),
            shots: Vec::new(),
            factors: HashMap::new(),
            desk,
            news,
            shows_log: false,
            strip_shown: None,
            left_out: 0,
            job: None,
        }
    }

    pub fn start(&mut self, photos: &[usize], left_out: usize) {
        if !self.cur.is_some_and(|c| photos.contains(&c)) {
            self.cur = photos.first().copied();
        }
        self.left_out = left_out;
        self.viewer.zoom = None;
        self.job = None;
        self.shows_log = false;
    }

    /// Follows photos that got other numbers.
    pub fn renumber(&mut self, new: &HashMap<usize, usize>) {
        self.cur = self.cur.and_then(|c| new.get(&c).copied());
        self.shots.clear();
        self.factors.clear();
        self.panes.clear();
        self.desk.lock().all.clear();
    }

    pub fn step(&mut self, all: &[usize], by: isize) {
        let Some(at) = self.cur.and_then(|c| all.iter().position(|i| *i == c)) else { return };
        self.cur = Some(all[at.saturating_add_signed(by).min(all.len() - 1)]);
    }

    pub fn step_back(&mut self) -> bool {
        self.viewer.zoom.take().is_some()
    }

    pub fn toggle_zoom(&mut self, settings: &Settings, pointer: Option<Pos2>) {
        self.viewer.toggle(settings.magnify, settings.magnify_to, pointer);
    }

    pub fn resize_zoom(&mut self, scale: f32) {
        if let Some(zoom) = &mut self.viewer.zoom {
            zoom.scale = scale;
        }
    }

    fn shot(&self, photo: usize, key: Key) -> Option<&Result<Arc<Shot>, String>> {
        self.shots.iter().find(|(i, k, _)| (*i, *k) == (photo, key)).map(|s| &s.2)
    }

    fn take_news(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Factors(id, factors) => _ = self.factors.insert(id, factors),
                News::Shot(id, key, shot) => {
                    // of those set by hand only the last one counts
                    let is_manual = |k: &Key| matches!(k, Key::Manual(_));
                    self.shots.retain(|(i, k, _)| *i != id || *k != key && !(is_manual(k) && is_manual(&key)));
                    self.shots.push((id, key, shot));
                }
            }
        }
        while self.shots.len() > KEPT {
            let old = self.shots.iter().position(|s| Some(s.0) != self.cur).unwrap_or(0);
            _ = self.shots.remove(old);
        }
    }

    fn want(&mut self, all: Vec<(usize, PathBuf, Key)>) {
        let is_missing = |w: &(usize, PathBuf, Key)| self.shot(w.0, w.2).is_none();
        let mut all: Vec<_> = all.into_iter().filter(is_missing).collect();
        all.dedup();
        let mut wanted = self.desk.lock();
        if wanted.all != all {
            wanted.all = all;
            drop(wanted);
            self.desk.wake.notify_all();
        }
    }

    /// Puts what a view shows into its texture. Returns whether it is the
    /// exact picture, or nothing if there is none yet.
    fn prepare(&mut self, ctx: &egui::Context, view: View, photo: usize, key: Key, swap: Option<Swap>) -> Option<bool> {
        let exact = self.shot(photo, key).and_then(|s| s.as_ref().ok()).cloned();
        let shows = Shows { photo, key, swap, is_exact: exact.is_some() };
        if self.panes.get(&view).is_some_and(|p| p.shows == Some(shows)) {
            return Some(shows.is_exact);
        }
        let image = match exact {
            Some(shot) => on_screen(&shot.whole, swap, None),
            None => {
                // until then another picture with its colors moved
                let [camera, auto] = self.factors.get(&photo).copied()?;
                let known = |key: Key| match key {
                    Key::Camera => camera,
                    Key::Auto => auto,
                    Key::Manual(f) => Some(f.map(f32::from_bits)),
                };
                let to = known(key)?;
                let mine = self.shots.iter().filter(|s| s.0 == photo);
                let (from, shot) = mine.filter_map(|(_, k, s)| Some((known(*k)?, s.as_ref().ok()?))).next()?;
                let by: [f32; 3] = std::array::from_fn(|c| to[c] / from[c].max(1e-3));
                on_screen(&shot.small, swap, Some(&tables(by)))
            }
        };
        let options = TextureOptions { magnification: egui::TextureFilter::Linear, ..TextureOptions::LINEAR };
        let texture = ctx.load_texture("converted", image, options);
        self.panes.insert(view, Pane { shows: Some(shows), texture: Some(texture) });
        Some(shows.is_exact)
    }
}

impl Convert {
    /// The line between two pictures, to drag.
    fn cut_line(&mut self, ui: &mut Ui, frame: Rect) {
        let seen = self.place.intersect(frame);
        if seen.width() < 1.0 {
            return;
        }
        let x = seen.left() + seen.width() * self.cut;
        let hit = Rect::from_center_size(pos2(x, seen.center().y), vec2(26.0, seen.height()));
        self.viewer.covered = Some(hit);
        let response = ui.interact(hit, Id::unique("before and after"), Sense::click_and_drag());
        if let Some(at) = response.interact_pointer_pos().filter(|_| response.dragged()) {
            self.cut = ((at.x - seen.left()) / seen.width()).clamp(0.0, 1.0);
        }
        if response.double_clicked() {
            self.cut = 0.5;
        }
        let painter = ui.painter().with_clip_rect(frame.expand(16.0));
        painter.vline(x, seen.y_range(), Stroke::new(4.0, Color32::from_black_alpha(70)));
        painter.vline(x, seen.y_range(), Stroke::new(2.0, Color32::WHITE));
        let middle = pos2(x, seen.center().y);
        painter.circle(middle, 14.0, Color32::WHITE, Stroke::new(1.0, Color32::from_black_alpha(70)));
        Icon::Ends.paint(&painter, Rect::from_center_size(middle, Vec2::splat(18.0)), theme::DARK_TEXT);
        response.widget_info(|| egui::WidgetInfo::slider(true, self.cut as f64, "Before and after"));
        response.on_hover_cursor(CursorIcon::ResizeHorizontal).on_hover_text("Drag to compare. Double-click: middle.");
    }
}

const RED: Color32 = Color32::from_rgb(0xff, 0x6b, 0x6f);
const GREEN: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const BLUE: Color32 = Color32::from_rgb(0x4c, 0x8d, 0xff);
/// Cold to warm, as sliders for the white balance show it.
const WARMTH: [Color32; 3] = [BLUE, Color32::from_rgb(0xe4, 0xe6, 0xea), Color32::from_rgb(0xff, 0xc4, 0x2e)];

const VIEWS: [(View, &str, &str); 3] = [
    (View::Original, "Original", "As the camera made it: its own white balance, no swap"),
    (View::Balanced, "After WB", "With the white balance chosen here"),
    (View::Swapped, "After swap", "With the white balance and the channel swap"),
];

/// A thin line around a button with these colors from left to right: running
/// into each other, or each with its own part.
fn color_border(ui: &Ui, rect: Rect, colors: &[Color32], runs: bool) {
    const RADIUS: f32 = 10.0;
    const CORNER: usize = 8;
    const STEPS: usize = 24;
    let rect = rect.shrink(0.75);
    let n = colors.len();
    let mut cuts: Vec<f32> = (1..STEPS).map(|i| i as f32 / STEPS as f32).collect();
    if !runs {
        // two points at each border between colors keep it sharp
        cuts = (1..n).flat_map(|i| [i as f32 / n as f32 - 0.001, i as f32 / n as f32 + 0.001]).collect();
    }
    let xs = cuts.iter().map(|c| rect.left() + c * rect.width());
    let xs: Vec<f32> = xs.filter(|x| (rect.left() + RADIUS..rect.right() - RADIUS).contains(x)).collect();
    let corner = |center: Pos2, from: f32| {
        (0..=CORNER).map(move |i| {
            let angle = (from + i as f32 / CORNER as f32) * std::f32::consts::FRAC_PI_2;
            center + RADIUS * vec2(angle.cos(), angle.sin())
        })
    };
    let inner = rect.shrink(RADIUS);
    let mut points: Vec<Pos2> = corner(inner.left_top(), 2.0).collect();
    points.extend(xs.iter().map(|x| pos2(*x, rect.top())));
    points.extend(corner(inner.right_top(), 3.0));
    points.extend(corner(inner.right_bottom(), 0.0));
    points.extend(xs.iter().rev().map(|x| pos2(*x, rect.bottom())));
    points.extend(corner(inner.left_bottom(), 1.0));
    let colors = colors.to_vec();
    let color = move |_: Rect, at: Pos2| {
        let part = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        if !runs {
            return colors[((part * n as f32) as usize).min(n - 1)];
        }
        let place = part * (n - 1) as f32;
        let i = (place as usize).min(n - 2);
        colors[i].lerp_to_gamma(colors[i + 1], place - i as f32)
    };
    ui.painter().add(egui::epaint::PathShape {
        points,
        closed: true,
        fill: Color32::TRANSPARENT,
        stroke: egui::epaint::PathStroke::new_uv(1.5, color),
    });
}

/// The channels a swap moves, in its order.
fn colors_of(swap: Swap) -> &'static [Color32] {
    match swap {
        Swap::RedBlue => &[RED, BLUE],
        Swap::RedGreen => &[RED, GREEN],
        Swap::GreenBlue => &[GREEN, BLUE],
        Swap::Forward => &[RED, GREEN, BLUE],
        Swap::Backward => &[RED, BLUE, GREEN],
    }
}

/// One or two views at a time. The only one goes to another when it is
/// clicked, and a third one takes the place of one of the two.
fn pick_view(views: &mut Vec<View>, view: View) {
    if views.contains(&view) {
        if views.len() > 1 {
            views.retain(|v| *v != view);
        } else {
            *views = vec![if view == View::Swapped { View::Balanced } else { View::Swapped }];
        }
        return;
    }
    if views.len() > 1 {
        let gone = if views.contains(&View::Original) { View::Original } else { View::Balanced };
        views.retain(|v| *v != gone);
    }
    views.push(view);
    views.sort_by_key(|v| VIEWS.iter().position(|(w, ..)| w == v));
}

impl App {
    pub fn show_convert(&mut self, ui: &mut Ui, area: Rect) {
        self.prepare_files(ui.ctx());
        self.convert.take_news();
        let sent = &self.file_page.sent;
        if !self.convert.cur.is_some_and(|c| sent.contains(&c)) {
            self.convert.cur = sent.first().copied();
        }
        self.file_page.set_sample(Op::Convert, self.convert.cur);
        self.make_going(Op::Convert);

        let width = self.settings.more.file_left.clamp(320.0, 560.0).min(area.width() * 0.5);
        let left = area.with_max_x(area.left() + width);
        let right = area.with_min_x(left.right() + 12.0);
        self.file_splitter(ui, Rect::from_min_max(left.right_top(), pos2(right.left(), area.bottom())), width);
        let strip = self.settings.more.out.strip.min(area.height() * 0.5) + 48.0;
        let center = right.with_max_y(right.bottom() - strip - 12.0);
        let bottom = right.with_min_y(center.bottom() + 12.0);
        self.strip_splitter(ui, Rect::from_min_max(center.left_bottom(), bottom.right_top()));
        let p = palette(ui.ctx());
        for rect in [left, center, bottom] {
            ui.painter().rect_filled(rect, 14, p.surface);
        }
        self.convert_panel(ui, left.shrink2(vec2(10.0, 9.0)));
        self.convert_view(ui, center.shrink2(vec2(10.0, 9.0)));
        self.convert_strip(ui, bottom.shrink2(vec2(10.0, 7.0)));
    }

    fn strip_splitter(&mut self, ui: &mut Ui, rect: Rect) {
        let id = Id::unique("convert strip splitter");
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let p = palette(ui.ctx());
        let color = if response.hovered() || response.dragged() { p.accent } else { p.line };
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), vec2(36.0, 4.0)), 2, color);
        let height = &mut self.settings.more.out.strip;
        if response.dragged() {
            *height = (*height - response.drag_delta().y).clamp(STRIP.0, STRIP.1);
        }
        if response.drag_stopped() {
            *height = height.round();
        }
        if response.double_clicked() {
            *height = crate::exports::Exports::default().strip;
        }
        response.on_hover_cursor(CursorIcon::ResizeVertical);
    }

    // ---- the settings

    fn convert_panel(&mut self, ui: &mut Ui, area: Rect) {
        let p = palette(ui.ctx());
        let job = self.job_of(Op::Convert);
        if let Some((_, job)) = &job {
            self.convert.job = Some(job.clone());
        }
        let result = self.convert.job.clone().filter(|_| job.is_none());
        let going = self.file_page.going_of(Op::Convert).clone();
        let error = going.error.clone();

        let height = 10.0
            + 42.0
            + if self.convert.left_out > 0 { 19.0 } else { 0.0 }
            + if job.is_some() { 42.0 } else { 0.0 }
            + if result.is_some() { 76.0 } else { 0.0 };
        let low = foot(ui, area, height);
        let body = area.with_max_y(low.top() - 10.0);
        let mut flow = ui.new_child(egui::UiBuilder::new().max_rect(body.expand2(vec2(4.0, 0.0))));
        flow.shrink_clip_rect(body.expand(4.0));
        ScrollArea::vertical().id_salt("convert").auto_shrink(false).show(&mut flow, |ui| {
            let inner = egui::Frame::new().inner_margin(egui::Margin { left: 4, right: 4, top: 1, bottom: 6 });
            inner.show(ui, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing.y = 8.0;
                caption(ui, "For photos from ultraviolet, infrared and full-spectrum cameras.");
                ui.add_space(2.0);
                self.balance_rows(ui);
                ui.add_space(4.0);
                theme::title(ui, "Channel swap");
                let size = vec2(ui.available_width(), FIELD);
                let choices = SWAPS.map(|s| (s, s.name()));
                let swap = &mut self.settings.more.out.colors.swap;
                if let Some(new) = theme::dropdown(ui, "channel swap", *swap, &choices, size) {
                    *swap = new;
                }
                ui.add_space(4.0);
                theme::separator(ui);
                ui.add_space(2.0);
                self.export_summary(ui);
                if !error.is_empty() {
                    let text = format!("{}.", error.trim_end_matches('.'));
                    ui.label(RichText::new(text).font(bold(12.5)).color(p.error));
                }
                ui.add_space(2.0);
                theme::separator(ui);
                ui.add_space(2.0);
                self.at_once_row(ui);
            });
        });
        self.convert_foot(ui, low, job, result, going.waits);
    }

    fn balance_rows(&mut self, ui: &mut Ui) {
        theme::title(ui, "White balance");
        let known = self.convert.cur.and_then(|c| self.convert.factors.get(&c)).copied().unwrap_or_default();
        let out = &mut self.settings.more.out;
        let choices = [
            (Mode::Auto, Label::Text("Auto"), "LibRaw's auto white balance"),
            (Mode::Camera, Label::Text("Camera"), "The white balance the camera used"),
            (Mode::Manual, Label::Text("Manual"), "Set red, green and blue yourself"),
        ];
        if let Some(mode) = theme::wide_segment(ui, "white balance", out.colors.balance, &choices, &[]) {
            out.colors.balance = mode;
        }
        if out.colors.balance != Mode::Manual {
            return;
        }
        let [camera, auto] = known;
        // starts from what the camera used
        if !out.is_set
            && let Some(camera) = camera
        {
            (out.colors.factors, out.is_set) = (camera, true);
        }
        let colors = [("Red", RED), ("Green", GREEN), ("Blue", BLUE)];
        for (c, (name, color)) in colors.into_iter().enumerate() {
            let value = &mut out.colors.factors[c];
            let old = *value;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (rect, _) = ui.allocate_exact_size(vec2(46.0, FIELD), Sense::hover());
                ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, name, regular(14.0), palette(ui.ctx()).text);
                let width = ui.available_width() - 72.0;
                if let Some(new) = factor_slider(ui, name, *value, color, width, camera.map(|f| f[c])) {
                    *value = new;
                }
                ui.scope(|ui| {
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = palette(ui.ctx()).background;
                    ui.spacing_mut().interact_size = vec2(64.0, FIELD);
                    ui.add(egui::DragValue::new(value).range(LEAST..=MOST).speed(0.005).fixed_decimals(2));
                });
            });
            out.is_set |= *value != old;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut from = |text: &str, tip: &str, factors: Option<[f32; 3]>| {
                let button = Btn::new(text).small().tip(tip);
                if ui.add_enabled_ui(factors.is_some(), |ui| button.show(ui).clicked()).inner
                    && let Some(factors) = factors
                {
                    (out.colors.factors, out.is_set) = (factors.map(|f| (f * 100.0).round() / 100.0), true);
                }
            };
            from("From camera", "Start again from what the camera used for this photo", camera);
            from("From auto", "Start again from the auto white balance", auto);
        });
    }

    /// What the window with the export settings says, in short.
    fn export_summary(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let mut open = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 30.0;
            theme::title(ui, "Export");
            ui.with_layout(theme::row_layout_right(), |ui| {
                open = Btn::new("Export settings").small().show(ui).clicked();
            });
        });
        let plan = self.plan(Op::Convert).clone();
        let look = plan.look.unwrap_or_default();
        let out = &self.settings.more.out;
        let preset = out.presets.iter().find(|x| x.name == out.convert_preset);
        let preset = match preset {
            Some(x) if x.plan.is_same(&plan) => x.name.clone(),
            Some(x) => format!("{} *", x.name),
            None => "None".to_owned(),
        };
        let going = self.file_page.going_of(Op::Convert);
        let paths: Vec<String> =
            going.rows.iter().filter(|r| r.goes()).flat_map(|r| r.paths()).map(|f| f.display().to_string()).collect();
        const GAP: &str = "\u{2003}";
        let mut format = look.words();
        format.push(look.used_space().name().to_owned());
        let size = match look.resize {
            true => format!("{} px{GAP}Sharpen {}", look.edge, look.sharpen.name().to_lowercase()),
            false => "Off".to_owned(),
        };
        let data = if look.keep_data { "Kept, with marks" } else { "Left out" };
        let mut lines =
            vec![("Preset", preset), ("Format", format.join(GAP)), ("Resize", size), ("Photo data", data.to_owned())];
        let more = if paths.len() > 1 { format!("  +{}\u{a0}more", paths.len() - 1) } else { String::new() };
        let typed = plan.to.first().map(|t| t.trim()).filter(|t| !t.is_empty());
        let folder = if plan.beside { "Beside each photo" } else { typed.unwrap_or("No folder") };
        lines.push(("To", paths.first().cloned().unwrap_or(folder.to_owned())));
        for (name, text) in lines {
            const BESIDE: f32 = 82.0;
            const MOST_ROWS: usize = 4;
            let room = ui.available_width() - BESIDE;
            let shown = if name == "To" {
                // the whole path, on as many lines as it takes
                let lay = |path: &str| {
                    let mut job = egui::text::LayoutJob::simple(path.to_owned(), regular(13.0), p.text, room);
                    job.append(&more, 0.0, egui::TextFormat::simple(regular(13.0), p.muted));
                    ui.painter().layout_job(job)
                };
                let whole = lay(&text);
                if whole.rows.len() > MOST_ROWS { lay(&short_path(ui, &text, room * 2.0)) } else { whole }
            } else {
                theme::fit_text(ui.painter(), &text, regular(13.0), p.text, room)
            };
            let height = 19f32.max(shown.size().y + 3.0);
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            let top = rect.top() + (19.0 - shown.size().y / shown.rows.len().max(1) as f32) / 2.0;
            ui.painter().text(pos2(rect.left(), rect.top() + 9.5), Align2::LEFT_CENTER, name, regular(13.0), p.muted);
            ui.painter().galley(pos2(rect.left() + BESIDE, top), shown, p.text);
            if name == "To" && paths.len() > 1 {
                const MOST: usize = 12;
                let mut all = paths.iter().take(MOST).cloned().collect::<Vec<_>>();
                all.extend((paths.len() > MOST).then(|| format!("+{} more", paths.len() - MOST)));
                response.on_hover_text(all.join("\n"));
            } else {
                response.on_hover_text(text);
            }
        }
        if open {
            self.file_page.window = Some(plan);
            self.pop = None;
            self.dialog = Some(Dialog::Export);
        }
    }

    fn at_once_row(&mut self, ui: &mut Ui) {
        let suggested = self.suggested_at_once();
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = FIELD;
            theme::title(ui, "Parallel workers");
            ui.with_layout(theme::row_layout_right(), |ui| {
                let own = &mut self.settings.more.out.at_once;
                let mut n = if *own == 0 { suggested } else { *own };
                if theme::number(ui, &mut n, 1..=64, 64.0) {
                    // the suggested number follows the photos and free memory
                    *own = if n == suggested { 0 } else { n };
                }
            });
        });
        row.response.on_hover_ui(|ui| {
            ui.label("Photos processed at once. More is faster, but uses more memory.");
            ui.label(RichText::new(format!("Suggested for this PC: {suggested}")).font(bold(13.0)));
        });
    }

    fn convert_foot(
        &mut self,
        ui: &mut Ui,
        low: Rect,
        job: Option<(usize, Arc<Job>)>,
        result: Option<Arc<Job>>,
        waits: bool,
    ) {
        let p = palette(ui.ctx());
        let going = self.file_page.going_of(Op::Convert);
        let (n, is_bad) = (going.rows.iter().filter(|r| r.goes()).count(), !going.error.is_empty());
        let mut go = false;
        theme::area(ui, low, crate::trees::top_down(), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if self.convert.left_out > 0 {
                ui.spacing_mut().item_spacing.y = 2.0;
                caption(ui, format!("{} not RAW, left out", count(self.convert.left_out, "photo")));
                ui.spacing_mut().item_spacing.y = 8.0;
            }
            if let Some(job) = &result {
                let live = job.live();
                let (done, failed) = (live.record.done(), live.record.failed());
                let left = job.items.len() - done - failed;
                drop(live);
                let mut text = format!("Converted {}", count(done, "photo"));
                if failed > 0 {
                    text += &format!(", {failed} failed");
                }
                if left > 0 {
                    text += &format!(", {left} not started");
                }
                let color = if failed > 0 { p.error } else { p.text };
                ui.label(RichText::new(text).font(bold(16.0)).color(color));
                let button = Btn::new("Back to Photos").look(Look::Primary).height(38.0).width(ui.available_width());
                if button.show(ui).clicked() {
                    self.leave_files();
                }
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let is_running = job.as_ref().is_some_and(|(_, j)| j.live().is_running);
                let steers = if is_running { 2.0 * 82.0 } else { 0.0 };
                let text = if waits && !is_bad { "Looking at the folders ...".to_owned() } else { format!("Convert {}", count(n, "photo")) };
                let look = if result.is_some() || job.is_some() { Look::Plain } else { Look::Primary };
                let button = Btn::new(&text).look(look).height(40.0).width(ui.available_width() - steers);
                let ready = n > 0 && !is_bad && !waits && job.is_none();
                go = ui.add_enabled_ui(ready, |ui| button.show(ui).clicked()).inner;
                if let Some((_, job)) = job.as_ref().filter(|_| is_running) {
                    let is_stopped = job.is_stopped();
                    ui.add_enabled_ui(!is_stopped, |ui| {
                        let text = if job.is_paused() { "Resume" } else { "Pause" };
                        let tip = "Photos in work are finished first";
                        if Btn::new(text).height(40.0).width(75.0).tip(tip).show(ui).clicked() {
                            job.pause(!job.is_paused());
                        }
                        if Btn::new("Stop").height(40.0).width(75.0).tip(tip).show(ui).clicked() {
                            job.stop();
                        }
                    });
                }
            });
            if let Some((place, job)) = &job {
                ui.ctx().request_repaint_after(Duration::from_millis(300));
                let live = job.live();
                let (done, all) = (live.record.done() + live.record.failed(), job.items.len());
                let text = match (live.is_running, job.is_stopped(), job.is_paused()) {
                    (false, ..) => App::waiting_words(*place),
                    (_, true, _) => "Finishing the photos in work ...".to_owned(),
                    (_, _, true) => "Paused".to_owned(),
                    _ => match live.left() {
                        Some(left) => format!("Converting, {} left", facts::duration(left)),
                        None => "Converting".to_owned(),
                    },
                };
                let share = live.share();
                drop(live);
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, text, regular(13.0), p.muted);
                let text = format!("{done}/{all}");
                ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, text, bold(13.0), p.text);
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                crate::copied::bar_of(ui, bar, share, true);
            }
        });
        if go {
            let going = self.file_page.going_of(Op::Convert).clone();
            if going.rows.iter().any(|r| r.asks) {
                self.dialog = Some(Dialog::Clash);
            } else {
                self.start_going(Op::Convert, &going);
            }
        }
    }

    // ---- the photo

    fn convert_view(&mut self, ui: &mut Ui, area: Rect) {
        let p = palette(ui.ctx());
        let head = area.with_max_y(area.top() + theme::CONTROL);
        theme::area(ui, head, theme::row_layout(), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let out = &mut self.settings.more.out;
            for (view, name, about) in VIEWS {
                let is_on = out.views.contains(&view);
                let button = Btn::new(name).height(theme::CONTROL).on(is_on).tip(about).show(ui);
                match view {
                    View::Original => {}
                    View::Balanced => color_border(ui, button.rect, &WARMTH, true),
                    View::Swapped => color_border(ui, button.rect, colors_of(out.colors.swap), false),
                }
                if button.clicked() {
                    pick_view(&mut out.views, view);
                }
            }
            if out.views.len() > 1 {
                ui.add_space(6.0);
                let choices = [
                    (false, Label::Icon(Icon::Both), "Side by side"),
                    (true, Label::Icon(Icon::Split), "Before and after, with a line to drag"),
                ];
                if let Some(split) = theme::segment(ui, "compare", out.is_split, &choices, None) {
                    out.is_split = split;
                }
            }
            ui.with_layout(theme::row_layout_right(), |ui| {
                let scale = self.convert.viewer.zoom.map_or(self.settings.magnify, |z| z.scale);
                let text = format!("{:.0}%", scale * 100.0);
                let (config, toggle) = theme::split(ui, |ui| {
                    ui.with_layout(theme::row_layout_right(), |ui| {
                        let config = config_button(ui, self.pop == Some(Pop::Magnify), "Magnify settings");
                        let tip = self.settings.keys.tip("Magnify on or off", Action::Magnify)
                            + ". Or hold the mouse button on the photo.";
                        let is_on = self.convert.viewer.zoom.is_some();
                        let toggle = Btn::new(&text).icon(Icon::Magnify).icon_size(17.0).width(88.0);
                        (config, toggle.on(is_on).tip(&tip).first().show(ui))
                    })
                    .inner
                });
                if toggle.clicked() {
                    self.convert.toggle_zoom(&self.settings, None);
                }
                self.popup(Pop::Magnify, &config, RectAlign::BOTTOM_END, 160.0, |app, ui| app.magnify_choices(ui));
            });
        });
        let line = Rect::from_min_size(head.left_bottom() + vec2(0.0, 7.0), vec2(area.width(), 20.0));
        let stage = area.with_min_y(line.bottom() + 7.0);
        let Some(id) = self.convert.cur else {
            ui.painter().text(stage.center(), Align2::CENTER_CENTER, "No photos left here", bold(18.0), p.muted);
            return;
        };
        let photo = &self.cull.photos[id];
        let m = &photo.meta;
        let facts = [facts::shutter(m), facts::aperture(m), facts::iso(m), facts::focal(m)];
        let about = facts.into_iter().flatten().chain([facts::or_unknown(&m.model).to_owned()]);
        page_title(ui, line, &photo.name, &about.collect::<Vec<_>>().join("   "));

        // what to open, the photo in view first and then the next ones
        let out = &self.settings.more.out;
        let (views, is_split, colors) = (out.views.clone(), out.is_split, out.colors);
        let key_of = |view: View| if view == View::Original { Key::Camera } else { Key::new(colors.balance()) };
        let sent = &self.file_page.sent;
        let at = sent.iter().position(|i| *i == id).unwrap_or(0);
        let near = [Some(id), sent.get(at + 1).copied(), at.checked_sub(1).map(|i| sent[i])];
        let mut wanted: Vec<(usize, PathBuf, Key)> = Vec::new();
        for photo in near.into_iter().flatten() {
            let path = &self.cull.photos[photo].files.main;
            for key in views.iter().rev().map(|v| key_of(*v)) {
                if !wanted.iter().any(|w| (w.0, w.2) == (photo, key)) {
                    wanted.push((photo, path.clone(), key));
                }
            }
        }
        self.convert.want(wanted);

        let size = vec2(photo.meta.width.max(1) as f32, photo.meta.height.max(1) as f32);
        let split = is_split && views.len() > 1;
        const CAPTION: f32 = 24.0;
        const BETWEEN: f32 = 12.0;
        let n = if split { 1 } else { views.len() };
        let fits = |w: f32, h: f32| (w / size.x).min(h / size.y);
        let is_stacked = n > 1
            && fits(stage.width(), (stage.height() - BETWEEN) / 2.0 - CAPTION)
                > fits((stage.width() - BETWEEN) / 2.0, stage.height() - CAPTION);
        let magnify = self.settings.magnify;
        let pane_of = |i: usize| match (n, is_stacked) {
            (1, _) => stage,
            (_, true) => {
                let h = (stage.height() - BETWEEN) / 2.0;
                Rect::from_min_size(stage.min + vec2(0.0, i as f32 * (h + BETWEEN)), vec2(stage.width(), h))
            }
            _ => {
                let w = (stage.width() - BETWEEN) / 2.0;
                Rect::from_min_size(stage.min + vec2(i as f32 * (w + BETWEEN), 0.0), vec2(w, stage.height()))
            }
        };
        let mut is_exact = true;
        let mut problem = None;
        for (i, view) in views.iter().enumerate() {
            let swap = (*view == View::Swapped).then_some(colors.swap);
            let key = key_of(*view);
            if let Some(Err(why)) = self.convert.shot(id, key) {
                problem = Some(why.clone());
            }
            let ready = self.convert.prepare(ui.ctx(), *view, id, key, swap);
            is_exact &= ready == Some(true);
            let pane = pane_of(if split { 0 } else { i });
            let frame = pane.with_min_y(pane.top() + CAPTION);
            let rect = if split && i == 1 {
                self.convert.place
            } else {
                self.convert.viewer.place(ui, i, frame, size, magnify)
            };
            self.convert.place = rect;
            let seen = rect.intersect(frame);
            let cut = seen.left() + seen.width() * self.convert.cut;
            let clip = if split && i == 1 { seen.with_min_x(cut) } else { seen };
            let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
            let texture = self.convert.panes.get(view).filter(|p| ready.is_some() && p.shows.is_some_and(|s| s.photo == id));
            match texture.and_then(|p| p.texture.as_ref()) {
                Some(texture) => paint_texture(&painter, texture.id(), rect, WHOLE, 0, Color32::WHITE),
                None => {
                    let photo = &self.cull.photos[id];
                    self.loader.want(id, photo, Size::Screen, 0);
                    cards::paint_large(&painter, &mut self.loader, id, photo, rect, 0);
                }
            }
            // just above the photo
            let name = VIEWS.iter().find(|v| v.0 == *view).map_or("", |v| v.1);
            let y = seen.top() - 12.0;
            let (at, align) = match (split, i) {
                (true, 0) => (pos2(seen.left(), y), Align2::LEFT_CENTER),
                (true, _) => (pos2(seen.right(), y), Align2::RIGHT_CENTER),
                _ => (pos2(seen.center().x, y), Align2::CENTER_CENTER),
            };
            ui.painter().text(at, align, name, bold(13.0), p.muted);
        }
        self.convert.viewer.covered = None;
        if split {
            let pane = pane_of(0);
            let frame = pane.with_min_y(pane.top() + CAPTION);
            self.convert.cut_line(ui, frame);
        }
        let corner = stage.left_bottom();
        if let Some(why) = problem {
            theme::floating_note(ui.painter(), corner, &format!("This RAW can't be opened: {why}"));
        } else if !is_exact {
            theme::floating_note(ui.painter(), corner, "Opening the RAW ...");
        }
    }

    // ---- the strip

    fn convert_strip(&mut self, ui: &mut Ui, area: Rect) {
        let p = palette(ui.ctx());
        let head = area.with_max_y(area.top() + 30.0);
        let sent = self.file_page.sent.clone();
        theme::area(ui, head, theme::row_layout(), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let choices = [(false, Label::Text("Photos"), ""), (true, Label::Text("Log"), "")];
            if let Some(log) = theme::segment(ui, "strip or log", self.convert.shows_log, &choices, None) {
                self.convert.shows_log = log;
            }
            ui.label(RichText::new(format!("{} sent", count(sent.len(), "photo"))).weak());
            ui.with_layout(theme::row_layout_right(), |ui| {
                if self.convert.shows_log {
                    if Btn::new("Open log file").small().show(ui).clicked() {
                        crate::dialogs::open_file(&log::path());
                    }
                    return;
                }
                let more = &mut self.settings.more;
                let tip = "Fit all photos, in several rows if there is room";
                if theme::icon_button_with(ui, Icon::Fit, tip, 28.0, more.film_fits, false).clicked() {
                    more.film_fits = !more.film_fits;
                }
                let (low, high) = crate::more::FILM;
                if theme::thumb_slider(ui, &mut more.film_thumb, low..=high, 4.0, 100.0, "Thumbnail size").changed() {
                    more.film_fits = false;
                }
            });
        });
        let body = area.with_min_y(head.bottom() + 6.0);
        if self.convert.shows_log {
            return self.convert_log(ui, body);
        }
        if sent.is_empty() {
            return;
        }
        let size = (!self.settings.more.film_fits).then_some(self.settings.more.film_thumb);
        let film = Film::new(body.size(), size, sent.len(), |_, height| height * 1.5);
        let current = self.convert.cur.unwrap_or(sent[0]);
        let at = sent.iter().position(|i| *i == current).unwrap_or(0);
        let shown = Some((current, (film.size.x * 7.0) as u32 ^ (film.size.y as u32) << 16 ^ body.width() as u32));
        let scroll_to = shown != self.convert.strip_shown;
        self.convert.strip_shown = shown;
        let one_row = film.rows == 1;
        let wheel = if one_row && ui.rect_contains_pointer(body) { ui.input(|i| i.smooth_scroll_delta().y) } else { 0.0 };
        let states: HashMap<usize, State> = match self.job_of(Op::Convert) {
            Some((_, job)) => {
                let live = job.live();
                let ids = sent.iter().map(|i| (&self.cull.photos[*i].files.main, *i)).collect::<HashMap<_, _>>();
                let lines = job.items.iter().zip(&live.record.lines);
                lines.filter_map(|(item, line)| Some((*ids.get(&item.files.main)?, line.state.clone()))).collect()
            }
            None => HashMap::new(),
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        theme::show_scroll_bars(&mut child);
        let scroll = if one_row { ScrollArea::horizontal() } else { ScrollArea::vertical() };
        scroll.id_salt(("convert film", one_row)).auto_shrink(false).show_viewport(&mut child, |ui, view| {
            let origin = ui.max_rect().min.to_vec2();
            let room = if one_row { vec2(body.width(), 0.0) } else { vec2(body.width() - BAR, body.height()) };
            ui.allocate_exact_size(film.size.max(room), Sense::hover());
            if scroll_to {
                ui.scroll_to_rect(film.places[at].translate(origin), Some(Align::Center));
            }
            if wheel != 0.0 {
                ui.scroll_with_delta(vec2(wheel, 0.0));
            }
            for (n, id) in sent.iter().enumerate() {
                if !view.expand(FILM_GAP).intersects(film.places[n]) {
                    continue;
                }
                let rect = film.places[n].translate(origin);
                let response = ui.interact(rect, ui.scope_id().with(("sent", n)), Sense::click());
                let photo = &self.cull.photos[*id];
                self.loader.want(*id, photo, Size::Small, 2);
                cards::paint_cover(ui.painter(), &mut self.loader, *id, photo, rect, 6.into());
                badge_on(ui, &self.places, photo, rect);
                match states.get(id) {
                    Some(State::Done) => mark(ui, rect, Icon::Check, p.keep),
                    Some(State::Failed(_)) => mark(ui, rect, Icon::Cross, p.reject),
                    Some(State::Working) => mark(ui, rect, Icon::Dots, p.pick),
                    _ => {}
                }
                if *id == current {
                    ui.painter().rect_stroke(rect.expand(2.0), 8, Stroke::new(3.0, p.pick), egui::StrokeKind::Inside);
                } else if response.hovered() {
                    ui.painter().rect_stroke(rect, 6, Stroke::new(1.5, p.muted), egui::StrokeKind::Inside);
                }
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *id == current, &photo.name));
                if response.clicked() {
                    self.convert.cur = Some(*id);
                }
                response.on_hover_text_at_pointer(&photo.name);
            }
        });
    }

    /// What the conversion said so far.
    fn convert_log(&mut self, ui: &mut Ui, body: Rect) {
        let p = palette(ui.ctx());
        ui.painter().rect_filled(body, 10, p.background);
        let lines: Vec<(bool, String)> = match &self.convert.job {
            None => vec![(false, "Nothing was converted yet".to_owned())],
            Some(job) => {
                let live = job.live();
                let record = &live.record;
                let said = record.log.iter().map(|(at, text)| (text.starts_with('!'), format!("{}  {text}", facts::moment(*at).1)));
                let done = record.lines.iter().filter(|l| l.state == State::Done).filter_map(|l| l.files.first());
                let done = done.map(|f| (false, format!("  ok: {}", f.to.display())));
                let mut all: Vec<_> = said.collect();
                let end = if live.is_over { all.pop() } else { None };
                all.extend(done);
                all.extend(end);
                all
            }
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(10.0, 6.0))));
        child.spacing_mut().item_spacing.y = 2.0;
        let scroll = ScrollArea::vertical().id_salt("convert log").auto_shrink(false).stick_to_bottom(true);
        scroll.show_rows(&mut child, 17.0, lines.len(), |ui, range| {
            for (is_bad, text) in &lines[range] {
                let color = if *is_bad { p.error } else { p.text };
                let text = theme::fit_text(ui.painter(), text, regular(12.5), color, ui.available_width());
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
                ui.painter().galley(rect.min, text, color);
            }
        });
    }
}

fn mark(ui: &Ui, rect: Rect, icon: Icon, color: Color32) {
    let at = rect.right_bottom() - vec2(12.0, 12.0);
    ui.painter().circle_filled(at, 9.0, color);
    icon.paint(ui.painter(), Rect::from_center_size(at, Vec2::splat(12.0)), theme::DARK_TEXT);
}

/// The start and the end of a path, if there is no room for all.
fn short_path(ui: &Ui, path: &str, width: f32) -> String {
    let fits = |text: &str| theme::layout_text(ui, text, regular(13.0)).size().x <= width;
    if fits(path) {
        return path.to_owned();
    }
    let parts: Vec<&str> = path.split_inclusive(['\\', '/']).collect();
    let first = parts.iter().take(if path.starts_with('/') { 2 } else { 1 }).copied().collect::<String>();
    for from in 2..parts.len() {
        let text = format!("{first}...{}{}", std::path::MAIN_SEPARATOR, parts[from..].concat());
        if fits(&text) {
            return text;
        }
    }
    path.to_owned()
}

/// Times 0.25 to 4, with 1 in the middle. Double-click goes to `usual`.
fn factor_slider(ui: &mut Ui, name: &str, value: f32, color: Color32, width: f32, usual: Option<f32>) -> Option<f32> {
    const KNOB: f32 = 7.0;
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
    let round = |v: f32| (v.clamp(LEAST, MOST) * 100.0).round() / 100.0;
    let mut new = value;
    if response.double_clicked() {
        new = round(usual.unwrap_or(1.0));
    } else if let Some(at) = response.interact_pointer_pos().filter(|_| response.dragged() || response.clicked()) {
        let part = ((at.x - rect.left() - KNOB) / (width - 2.0 * KNOB)).clamp(0.0, 1.0);
        new = round((part * 4.0 - 2.0).exp2());
    }
    if response.has_focus() {
        ui.memory_mut(|m| {
            let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            m.set_focus_lock_filter(response.id, filter);
        });
        let steps = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        if steps != 0.0 {
            new = round(value + steps * 0.01);
        }
    }
    let part = (new.max(LEAST).log2() + 2.0) / 4.0;
    let x = rect.left() + KNOB + (width - 2.0 * KNOB) * part.clamp(0.0, 1.0);
    let rail = Rect::from_center_size(rect.center(), vec2(width, 6.0));
    ui.painter().rect_filled(rail, 3, p.line);
    ui.painter().rect_filled(rail.with_max_x(x), 3, color);
    ui.painter().circle_filled(pos2(x, rect.center().y), KNOB, color);
    theme::focus_ring(ui, &response, rect, 8);
    response.widget_info(|| egui::WidgetInfo::slider(true, new as f64, name));
    response.on_hover_text("Double-click: what the camera used");
    (new != value).then_some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_two_views_and_never_none() {
        use View::{Balanced, Original, Swapped};
        let mut views = vec![Original, Swapped];
        pick_view(&mut views, Balanced);
        assert_eq!(views, [Balanced, Swapped]);
        pick_view(&mut views, Original);
        assert_eq!(views, [Original, Swapped]);
        pick_view(&mut views, Original);
        assert_eq!(views, [Swapped]);
        pick_view(&mut views, Swapped);
        assert_eq!(views, [Balanced]);
        pick_view(&mut views, Balanced);
        assert_eq!(views, [Swapped]);
    }

    #[test]
    fn swapped_pictures_for_the_screen() {
        let image = RgbImage::from_raw(1, 1, vec![10, 20, 30]).unwrap();
        assert_eq!(on_screen(&image, Some(Swap::RedBlue), None).pixels(), [Color32::from_rgb(30, 20, 10)]);
        // twice the light for red only
        let table = tables([2.0, 1.0, 1.0]);
        let shown = on_screen(&image, None, Some(&table)).pixels()[0];
        assert!(shown.r() > 10 && (shown.g(), shown.b()) == (20, 30));
    }
}
