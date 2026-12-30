//! Gets pictures from the photos' files in the background, most urgent first.
//!
//! Three sizes are kept: small ones for the grid, screen-sized ones, and the
//! full size to magnify. While drawing, the app asks for whatever it wants to
//! show and draws the best that is there. What it didn't ask for in a frame
//! is no longer worked on.
//!
//! The previews are also kept as they are in the files. They are small that
//! way, so many can be read ahead, and reading is what takes long on a slow
//! memory card.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Instant;

use egui::{Color32, Context, CornerRadius, Painter, Rect, TextureFilter, TextureHandle, TextureOptions, pos2, vec2};
use image::{GenericImageView, RgbImage};

use crate::exif::{Embedded, Meta};
use crate::files::Form;
use crate::log;
use crate::opened;
use crate::photo::Photo;
use crate::picture::{self, Levels};
use crate::sensor;
use crate::slow::{Sample, Waits};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    /// Only reads the preview from the file, to have it ready.
    Unopened,
    Small,
    Screen,
    Full,
}

type Key = (usize, Size);

/// Longest side of a small picture.
const SMALL: u32 = 480;
/// Width of the preview that Sony cameras put in every photo.
const SCREEN: u32 = 1000;
const MAX_TINY: usize = 1000;
const MAX_SMALL: usize = 500;
const MAX_SCREEN: usize = 48;
/// Unopened previews are kept up to this many bytes, enough for over 1000.
const MAX_UNOPENED_BYTES: usize = 400 << 20;
/// Full-size pictures are kept up to this many bytes.
const MAX_FULL_BYTES: usize = 900 << 20;
/// Full-size pictures are cut into textures of this size.
const TILE: u32 = 1024;
const MAX_TILES: usize = 48;
/// Tiles sent to the graphics card in one frame.
const NEW_TILES: usize = 4;
const READ_STEP: usize = 1 << 20;
/// Larger pictures than this are not kept unopened.
const MAX_PREVIEW_BYTES: usize = 3 << 20;
const NO_PICTURE: &str = "the file holds no picture";

struct Job {
    key: Key,
    path: PathBuf,
    meta: Arc<Meta>,
}

#[derive(Default)]
struct Queue {
    /// The most urgent first.
    jobs: Vec<Job>,
    running: HashMap<Key, Arc<AtomicBool>>, // with the switch that cancels it
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    added: Condvar,
    unopened: Mutex<Unopened>,
    /// How long the latest pictures took.
    samples: Mutex<Vec<Sample>>,
}

/// Previews as they are in the files, by photo.
#[derive(Default)]
struct Unopened {
    previews: HashMap<usize, (Arc<Vec<u8>>, u64)>, // with when it was last used
    bytes: usize,
    uses: u64,
}

impl Unopened {
    fn get(&mut self, id: usize) -> Option<Arc<Vec<u8>>> {
        self.uses += 1;
        let (preview, used) = self.previews.get_mut(&id)?;
        *used = self.uses;
        Some(preview.clone())
    }

    fn add(&mut self, id: usize, preview: Arc<Vec<u8>>, limit: usize) {
        self.uses += 1;
        self.bytes += preview.len();
        if let Some((old, _)) = self.previews.insert(id, (preview, self.uses)) {
            self.bytes -= old.len();
        }
        while self.bytes > limit {
            let oldest = self.previews.iter().min_by_key(|(_, (_, used))| *used).map(|(id, _)| *id);
            let Some((gone, _)) = oldest.and_then(|id| self.previews.remove(&id)) else { return };
            self.bytes -= gone.len();
        }
    }
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn unopened(&self) -> MutexGuard<'_, Unopened> {
        self.unopened.lock().unwrap_or_else(|e| e.into_inner())
    }
}

const MAX_SAMPLES: usize = 60;

impl Shared {
    fn add_sample(&self, sample: Sample) {
        let mut samples = self.samples.lock().unwrap_or_else(|e| e.into_inner());
        if samples.len() == MAX_SAMPLES {
            samples.remove(0);
        }
        samples.push(sample);
    }
}

type Loaded = Result<Levels, String>;

struct Small {
    texture: TextureHandle,
    used: u64,
}

struct Large {
    levels: Levels,
    /// Whole levels for the screen size, by level.
    whole: HashMap<usize, TextureHandle>,
    /// Pieces of the full size, by level, column and row.
    tiles: HashMap<(usize, u32, u32), TextureHandle>,
    used: u64,
}

pub struct Loader {
    ctx: Context,
    shared: Arc<Shared>,
    done: Receiver<(Key, Loaded)>,
    /// Made from what the scan already got, to show something at once.
    tiny: HashMap<usize, Small>,
    small: HashMap<usize, Small>,
    screen: HashMap<usize, Large>,
    full: HashMap<usize, Large>,
    failed: HashMap<Key, String>,
    wanted: Vec<(u8, Job)>,
    asked: HashSet<Key>,
    frame: u64,
    waits: Waits<Key>,
    /// Reads no files while it is set.
    pub is_paused: bool,
}

impl Drop for Loader {
    fn drop(&mut self) {
        let mut queue = self.shared.queue();
        queue.closed = true;
        queue.jobs.clear();
        queue.running.values().for_each(|cancel| cancel.store(true, Ordering::Relaxed));
        self.shared.added.notify_all();
    }
}

impl Loader {
    pub fn new(ctx: Context) -> Loader {
        let shared = Arc::new(Shared::default());
        let (tx, done) = channel();
        for _ in 0..picture::threads().clamp(2, 8) {
            let (shared, tx, ctx) = (shared.clone(), tx.clone(), ctx.clone());
            thread::spawn(move || work(&shared, &tx, &ctx));
        }
        Loader {
            ctx,
            shared,
            done,
            tiny: HashMap::new(),
            small: HashMap::new(),
            screen: HashMap::new(),
            full: HashMap::new(),
            failed: HashMap::new(),
            wanted: Vec::new(),
            asked: HashSet::new(),
            frame: 0,
            waits: Waits::default(),
            is_paused: false,
        }
    }

    /// Takes in what was loaded. Call before drawing.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        for ((photo, size), loaded) in self.done.try_iter() {
            let levels = match loaded {
                Ok(levels) => levels,
                Err(why) => {
                    log::write(&format!("ERROR picture {photo} {size:?}: {why}"));
                    self.failed.insert((photo, size), why);
                    continue;
                }
            };
            match size {
                Size::Unopened => {}
                Size::Small => {
                    let options = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
                    let texture = self.ctx.load_texture("small", picture::to_texture(&levels.0[0]), options);
                    self.small.insert(photo, Small { texture, used: self.frame });
                }
                Size::Screen | Size::Full => {
                    let large = Large { levels, whole: HashMap::new(), tiles: HashMap::new(), used: self.frame };
                    let store = if size == Size::Screen { &mut self.screen } else { &mut self.full };
                    store.insert(photo, large);
                }
            }
        }
    }

    /// Asks for a picture if it isn't there. The lowest `urgency` goes first.
    /// Returns whether it is there.
    pub fn want(&mut self, id: usize, photo: &Photo, size: Size, urgency: u8) -> bool {
        let frame = self.frame;
        let there = match size {
            Size::Unopened => self.shared.unopened().get(id).map(|_| ()),
            Size::Small => self.small.get_mut(&id).map(|s| s.used = frame),
            Size::Screen => self.screen.get_mut(&id).map(|s| s.used = frame),
            Size::Full => self.full.get_mut(&id).map(|s| s.used = frame),
        };
        let key = (id, size);
        if there.is_some() {
            return true;
        }
        if photo.problem.is_none() && !self.failed.contains_key(&key) && self.asked.insert(key) {
            let job = Job { key, path: photo.files.main.clone(), meta: photo.meta.clone() };
            self.wanted.push((urgency, job));
        }
        false
    }

    /// Has the previews of these photos read from their files, as many as may
    /// be kept.
    pub fn read_ahead<'a>(&mut self, photos: impl Iterator<Item = (usize, &'a Photo)>, urgency: u8) {
        let mut bytes = 0;
        for (id, photo) in photos.filter(|(_, photo)| !photo.form.is_finished()) {
            let len = photo.meta.picture_for(SCREEN).map_or(0, |p| p.len as usize);
            bytes += len;
            if bytes > MAX_UNOPENED_BYTES / 4 * 3 {
                return;
            }
            if len <= MAX_PREVIEW_BYTES {
                self.want(id, photo, Size::Unopened, urgency);
            }
        }
    }

    /// Tries again what failed, for example because its file got a new name
    /// in the meantime.
    pub fn retry(&mut self) {
        self.failed.clear();
    }

    /// Why a picture can't be shown.
    pub fn problem(&self, id: usize, size: Size) -> Option<&str> {
        self.failed.get(&(id, size)).map(String::as_str)
    }

    /// Hands out the work asked for and drops what wasn't used for longest.
    /// Call after drawing.
    pub fn end_frame(&mut self) {
        self.asked.clear();
        let mut wanted = std::mem::take(&mut self.wanted);
        if self.is_paused {
            wanted.clear();
        }
        wanted.sort_by_key(|(urgency, _)| *urgency);
        // the first two are for what is in sight
        let in_sight = |(urgency, job): &&(u8, Job)| match job.key.1 {
            Size::Screen => *urgency == 0,
            Size::Small => *urgency <= 2,
            _ => false,
        };
        let now = Instant::now();
        self.waits.update(wanted.iter().filter(in_sight).map(|(_, job)| (job.key, job.key.1 == Size::Screen)), now);
        if let Some(next) = self.waits.next_check(now) {
            self.ctx.request_repaint_after(next);
        }
        let mut queue = self.shared.queue();
        for (key, cancel) in &queue.running {
            if !wanted.iter().any(|(_, job)| job.key == *key) {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        queue.jobs = wanted.into_iter().map(|(_, job)| job).filter(|j| !queue.running.contains_key(&j.key)).collect();
        if !queue.jobs.is_empty() {
            self.shared.added.notify_all();
        }
        drop(queue);

        let frame = self.frame;
        drop_oldest(&mut self.tiny, |s| s.used, frame, |all| all.len() > MAX_TINY);
        drop_oldest(&mut self.small, |s| s.used, frame, |all| all.len() > MAX_SMALL);
        drop_oldest(&mut self.screen, |s| s.used, frame, |all| all.len() > MAX_SCREEN);
        drop_oldest(
            &mut self.full,
            |s| s.used,
            frame,
            |all| all.values().map(|f| f.levels.bytes()).sum::<usize>() > MAX_FULL_BYTES,
        );
    }

    /// Whether photos had to be waited for again and again just now.
    pub fn is_slow(&self) -> bool {
        self.waits.are_many(Instant::now())
    }

    pub fn samples(&self) -> Vec<Sample> {
        self.shared.samples.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Bytes that the pictures take, and the most they may.
    pub fn memory(&self) -> (usize, usize) {
        const SCREEN_BYTES: usize = 8 << 20; // about
        let large = |all: &HashMap<usize, Large>| all.values().map(|f| f.levels.bytes()).sum::<usize>();
        let used = self.shared.unopened().bytes + large(&self.screen) + large(&self.full);
        let most = MAX_UNOPENED_BYTES + MAX_FULL_BYTES + MAX_SCREEN * SCREEN_BYTES;
        (used, most.max(used))
    }

    /// Pictures that are asked for and not there yet.
    pub fn waiting(&self) -> usize {
        let queue = self.shared.queue();
        queue.jobs.len() + queue.running.len()
    }

    pub fn has_full(&self, id: usize) -> bool {
        self.full.contains_key(&id)
    }

    /// The best picture there is for a small view of a photo.
    pub fn small(&mut self, id: usize, photo: &Photo) -> Option<TextureHandle> {
        if let Some(small) = self.small.get(&id) {
            return Some(small.texture.clone());
        }
        let frame = self.frame;
        if let Some(tiny) = self.tiny.get_mut(&id) {
            tiny.used = frame;
            return Some(tiny.texture.clone());
        }
        let image = picture::to_texture(photo.tiny.as_ref()?);
        let texture = self.ctx.load_texture("tiny", image, TextureOptions::LINEAR);
        self.tiny.insert(id, Small { texture: texture.clone(), used: frame });
        Some(texture)
    }

    /// Draws the whole photo into `rect` from its screen-sized picture.
    /// Returns whether there is one.
    pub fn paint_screen(
        &mut self,
        painter: &Painter,
        id: usize,
        rect: Rect,
        rounding: impl Into<CornerRadius>,
        tint: Color32,
    ) -> bool {
        let Some(picture) = self.screen.get_mut(&id) else { return false };
        let level = picture.levels.pick(rect.width() * painter.pixels_per_point());
        let image = &picture.levels.0[level];
        let texture = picture
            .whole
            .entry(level)
            .or_insert_with(|| self.ctx.load_texture("screen", picture::to_texture(image), TextureOptions::LINEAR));
        paint_texture(painter, texture.id(), rect, WHOLE, rounding, tint);
        true
    }

    /// Whether the screen-sized picture has too few pixels for this width.
    pub fn needs_full(&self, id: usize, meta: &Meta, pixels_wide: f32) -> bool {
        let screen = self.screen.get(&id).map_or(1616, |s| s.levels.largest().0);
        pixels_wide > screen as f32 * 1.02 && meta.width > screen
    }

    /// Draws the full-size photo into `rect`, as far as it is in sight.
    pub fn paint_full(&mut self, painter: &Painter, id: usize, rect: Rect) {
        let Some(picture) = self.full.get_mut(&id) else { return };
        let seen = painter.clip_rect().intersect(rect);
        if !seen.is_positive() {
            return;
        }
        let level = picture.levels.pick(rect.width() * painter.pixels_per_point());
        let image = &picture.levels.0[level];
        let (w, h) = image.dimensions();
        let points = rect.size() / vec2(w as f32, h as f32);
        let (from, to) = ((seen.min - rect.min) / points, (seen.max - rect.min) / points);
        let range = |from: f32, to: f32, size: u32| (from as u32 / TILE)..=((to as u32).min(size - 1) / TILE);
        let (columns, rows) = (range(from.x, to.x, w), range(from.y, to.y, h));

        let mut new = 0;
        for row in rows.clone() {
            for column in columns.clone() {
                let (x, y) = (column * TILE, row * TILE);
                let (tile_w, tile_h) = (TILE.min(w - x), TILE.min(h - y));
                // one pixel more on each side, so that no seams show
                let (x0, y0) = (x.saturating_sub(1), y.saturating_sub(1));
                let (x1, y1) = ((x + tile_w + 1).min(w), (y + tile_h + 1).min(h));
                let key = (level, column, row);
                if !picture.tiles.contains_key(&key) {
                    if new == NEW_TILES {
                        self.ctx.request_repaint();
                        continue;
                    }
                    new += 1;
                    let part = image.view(x0, y0, x1 - x0, y1 - y0).to_image();
                    // shows single pixels as they are when enlarged
                    let options = TextureOptions { magnification: TextureFilter::Nearest, ..TextureOptions::LINEAR };
                    picture.tiles.insert(key, self.ctx.load_texture("full", picture::to_texture(&part), options));
                }
                let at = |x: u32, y: u32| rect.min + vec2(x as f32, y as f32) * points;
                let part = vec2((x1 - x0) as f32, (y1 - y0) as f32);
                let uv = |x: u32, y: u32| (vec2((x - x0) as f32, (y - y0) as f32) / part).to_pos2();
                painter.image(
                    picture.tiles[&key].id(),
                    Rect::from_min_max(at(x, y), at(x + tile_w, y + tile_h)),
                    Rect::from_min_max(uv(x, y), uv(x + tile_w, y + tile_h)),
                    Color32::WHITE,
                );
            }
        }
        if picture.tiles.len() > MAX_TILES {
            picture.tiles.retain(|(l, c, r), _| *l == level && columns.contains(c) && rows.contains(r));
        }
    }
}

pub const WHOLE: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

pub fn paint_texture(
    painter: &Painter,
    id: egui::TextureId,
    rect: Rect,
    uv: Rect,
    rounding: impl Into<CornerRadius>,
    tint: Color32,
) {
    painter.add(egui::epaint::RectShape::filled(rect, rounding, tint).with_texture(id, uv));
}

/// Drops the entries used longest ago while there are too many, but none
/// that were used in this frame or the last.
fn drop_oldest<T>(
    all: &mut HashMap<usize, T>,
    used: impl Fn(&T) -> u64,
    frame: u64,
    too_many: impl Fn(&HashMap<usize, T>) -> bool,
) {
    while too_many(all) {
        let oldest = all.iter().min_by_key(|(_, item)| used(item)).map(|(id, item)| (*id, used(item)));
        match oldest {
            Some((id, last)) if last + 1 < frame => all.remove(&id),
            _ => return,
        };
    }
}

fn work(shared: &Shared, tell: &Sender<(Key, Loaded)>, ctx: &Context) {
    loop {
        let mut queue = shared.queue();
        let (job, cancel) = loop {
            if queue.closed {
                return;
            }
            // one full-size picture at a time: each needs a lot of memory
            let full_runs = queue.running.keys().any(|(_, size)| *size == Size::Full);
            let next = queue.jobs.iter().position(|j| j.key.1 != Size::Full || !full_runs);
            if let Some(next) = next {
                let job = queue.jobs.remove(next);
                let cancel = Arc::new(AtomicBool::new(false));
                queue.running.insert(job.key, cancel.clone());
                break (job, cancel);
            }
            queue = shared.added.wait(queue).unwrap_or_else(|e| e.into_inner());
        };
        drop(queue);

        // a damaged file must not stop this thread
        let load = std::panic::AssertUnwindSafe(|| load(&job, shared, &cancel));
        let loaded = std::panic::catch_unwind(load).unwrap_or_else(|_| Err("the file is damaged".into()));
        let cancelled = cancel.load(Ordering::Relaxed);
        shared.queue().running.remove(&job.key);
        shared.added.notify_all();
        if !(cancelled && loaded.is_err()) && tell.send((job.key, loaded)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn load(job: &Job, shared: &Shared, cancel: &AtomicBool) -> Loaded {
    let meta = &*job.meta;
    let upright = |img: RgbImage| picture::upright(img, meta.orientation);
    let form = Form::of(&job.path).filter(|f| f.is_finished());
    if let Some(form) = form {
        // there is no preview in it
        let open = |edge| opened::picture(&job.path, form, meta.orientation, edge, 4, cancel);
        return timed(job, shared, || {
            Ok(match job.key.1 {
                Size::Unopened => Levels(Vec::new()),
                Size::Small => Levels(vec![picture::fit_within(&open(SMALL)?, SMALL)]),
                Size::Screen => Levels::new(picture::fit_within(&open(2400)?, 2400)),
                Size::Full => Levels::new(open(u32::MAX)?),
            })
        });
    }
    match job.key.1 {
        Size::Unopened => preview(job, shared, cancel).map(|_| Levels(Vec::new())),
        Size::Small => {
            let preview = preview(job, shared, cancel)?;
            timed(job, shared, || {
                let picture = picture::decode_jpeg(&preview)?;
                Ok(Levels(vec![upright(picture::fit_within(&picture, SMALL))]))
            })
        }
        Size::Screen => {
            let preview = preview(job, shared, cancel)?;
            timed(job, shared, || {
                let picture = picture::decode_jpeg(&preview)?;
                Ok(Levels::new(upright(picture::fit_within(&picture, 2400))))
            })
        }
        Size::Full => load_full(job, cancel).map(|img| Levels::new(upright(img))),
    }
}

/// Notes how long making a picture from its preview takes.
fn timed(job: &Job, shared: &Shared, make: impl FnOnce() -> Loaded) -> Loaded {
    let start = Instant::now();
    let made = make()?;
    shared.add_sample(Sample { path: job.path.clone(), start, end: Instant::now(), read: None });
    Ok(made)
}

/// The preview as it is in the file, kept for the next time.
fn preview(job: &Job, shared: &Shared, cancel: &AtomicBool) -> Result<Arc<Vec<u8>>, String> {
    if let Some(preview) = shared.unopened().get(job.key.0) {
        return Ok(preview);
    }
    let place = job.meta.picture_for(SCREEN).ok_or(NO_PICTURE)?;
    let start = Instant::now();
    let preview = Arc::new(read_part(&job.path, place.offset, place.len, cancel)?);
    let read = Some(preview.len() as u64);
    shared.add_sample(Sample { path: job.path.clone(), start, end: Instant::now(), read });
    // not for JPEGs without a preview, which are read whole
    if preview.len() <= MAX_PREVIEW_BYTES {
        shared.unopened().add(job.key.0, preview.clone(), MAX_UNOPENED_BYTES);
    }
    Ok(preview)
}

/// The largest picture in the file if it is as large as the photo, else one
/// made from the sensor data.
fn load_full(job: &Job, cancel: &AtomicBool) -> Result<RgbImage, String> {
    let meta = &*job.meta;
    let photo = meta.width.max(meta.height);
    let largest = meta.largest_picture();
    if largest.is_some_and(|l| l.width as f32 >= photo as f32 * 0.9) {
        return decode(&job.path, largest, cancel);
    }
    let sensor = meta.sensor.as_ref().filter(|s| sensor::can_decode(s));
    let sensor = sensor.ok_or("this kind of raw can't be shown at full size yet")?;
    let preview = decode(&job.path, meta.picture_for(SCREEN), cancel)?;
    let data = read_part(&job.path, sensor.offset, sensor.len, cancel)?;
    sensor::decode(sensor, &data, &preview).ok_or_else(|| "the raw data can't be read".into())
}

fn decode(path: &Path, picture: Option<Embedded>, cancel: &AtomicBool) -> Result<RgbImage, String> {
    let picture = picture.ok_or(NO_PICTURE)?;
    picture::decode_jpeg(&read_part(path, picture.offset, picture.len, cancel)?)
}

/// Reads part of a file in steps, to stop soon when it isn't needed anymore.
fn read_part(path: &Path, offset: u64, len: u64, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        if offset.checked_add(len).is_none_or(|end| file.metadata().is_ok_and(|m| end > m.len())) {
            return Err(std::io::Error::other("the file is shorter than it says"));
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut out = vec![0; len as usize];
        for part in out.chunks_mut(READ_STEP) {
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::other("not needed anymore"));
            }
            file.read_exact(part)?;
        }
        Ok(out)
    };
    read().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_go_first_but_never_what_is_in_use() {
        let mut all: HashMap<usize, u64> = (0..10).map(|i| (i, i as u64)).collect();
        drop_oldest(&mut all, |v| *v, 9, |all| all.len() > 4);
        let mut left: Vec<usize> = all.keys().copied().collect();
        left.sort();
        assert_eq!(left, [6, 7, 8, 9]);
        drop_oldest(&mut all, |v| *v, 9, |all| !all.is_empty());
        assert_eq!(all.len(), 2); // of this frame and the last
    }

    #[test]
    fn unopened_previews_stay_within_their_limit() {
        let mut all = Unopened::default();
        let preview = |len| Arc::new(vec![0u8; len]);
        for id in 0..4 {
            all.add(id, preview(10), 40);
        }
        assert!(all.get(0).is_some()); // so 1 is the oldest now
        all.add(4, preview(10), 40);
        all.add(4, preview(5), 40);
        let mut left: Vec<usize> = all.previews.keys().copied().collect();
        left.sort();
        assert_eq!((left, all.bytes), (vec![0, 2, 3, 4], 35));
    }
}
