//! A photo, and finding all photos of a folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Instant, UNIX_EPOCH};

use image::RgbImage;
use walkdir::WalkDir;

use crate::exif::{self, Meta, Source};
use crate::files::{self, Form, PhotoFiles, is_jpeg};
use crate::group::Features;
use crate::log;
use crate::marks::Marks;
use crate::opened;
use crate::picture;
use crate::places::Place;
use crate::xmp;

/// Longest side of the small picture kept of every photo.
pub const TINY: u32 = 160;

/// Photos NIPP can't open yet. They are counted, so they aren't missed.
const OTHER_PHOTOS: [&str; 13] =
    ["cr2", "cr3", "nef", "raf", "rw2", "dng", "orf", "pef", "hif", "heic", "heif", "avif", "jxl"];

pub struct Photo {
    pub files: PhotoFiles,
    pub name: String,
    pub form: Form,
    /// All files of the photo but the marks, and the main one alone.
    pub bytes: u64,
    pub main_bytes: u64,
    pub meta: Arc<Meta>,
    /// Why the file couldn't be read.
    pub problem: Option<String>,
    /// When it was taken, or else when the file was made. Moved where the
    /// clock of the camera was wrong.
    pub time: f64,
    /// The same as the file has it.
    pub own_time: f64,
    pub place: Arc<Place>,
    /// Whether another of the open folders has the same photo.
    pub has_twin: bool,
    pub tiny: Option<Arc<RgbImage>>,
    pub features: Option<Arc<Features>>,
    pub marks: Marks,
    /// The marks as they are on disk.
    pub saved: Marks,
    pub not_saved: Option<String>,
    /// Grows with every photo looked at; 0 if it wasn't yet.
    pub seen: u64,
}

impl Photo {
    pub fn is_raw(&self) -> bool {
        self.form == Form::Raw
    }

    /// The name, with a note when a JPEG belongs to it.
    pub fn title(&self) -> String {
        if self.files.jpeg.is_some() { format!("{} + JPG", self.name) } else { self.name.clone() }
    }

    pub fn aspect(&self) -> f32 {
        if self.meta.width == 0 || self.meta.height == 0 {
            1.5
        } else {
            self.meta.width as f32 / self.meta.height as f32
        }
    }

    pub fn folder(&self) -> &Path {
        self.files.main.parent().unwrap_or(Path::new(""))
    }
}

/// What a folder turned out to hold.
#[derive(Default)]
pub struct Contents {
    /// In the order they were taken.
    pub photos: Vec<Photo>,
    /// Photos of kinds that can't be opened.
    pub skipped: usize,
}

/// A folder being read in the background.
pub struct Scan {
    folders: Vec<PathBuf>,
    started: Instant,
    news: Receiver<News>,
    cancelled: Arc<AtomicBool>,
    /// A place for every photo found, in the order of their names. They fill
    /// up while the photos are read.
    pub photos: Vec<Option<Photo>>,
    pub read: usize,
    skipped: usize,
}

enum News {
    /// How many photos there are, and how many of kinds that can't be opened.
    Found(usize, usize),
    Read(usize, Box<Photo>),
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Scan {
    /// `clocks` has the seconds to add to the times of each place.
    pub fn start(places: Vec<Arc<Place>>, clocks: Vec<i64>, subfolders: bool, ctx: egui::Context) -> Scan {
        let (tell, news) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let folders = places.iter().map(|p| p.path.clone()).collect();
        let stop = cancelled.clone();
        thread::spawn(move || {
            scan(&places, &clocks, subfolders, &tell, &stop, &ctx);
            drop(tell); // tells that it is done
            ctx.request_repaint();
        });
        Scan { folders, started: Instant::now(), news, cancelled, photos: Vec::new(), read: 0, skipped: 0 }
    }

    /// Takes in the photos read since the last time. Returns them all once
    /// every one is there.
    pub fn update(&mut self) -> Option<Contents> {
        loop {
            match self.news.try_recv() {
                Ok(News::Found(photos, skipped)) => {
                    self.photos.resize_with(photos, || None);
                    self.skipped = skipped;
                }
                Ok(News::Read(place, photo)) => {
                    self.photos[place] = Some(*photo);
                    self.read += 1;
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let mut photos: Vec<Photo> = std::mem::take(&mut self.photos).into_iter().flatten().collect();
        photos.sort_by(|a, b| a.time.total_cmp(&b.time).then_with(|| a.files.main.cmp(&b.files.main)));
        log::write(&format!(
            "read {} photos in {:.1} s, {} of other kinds: {}",
            photos.len(),
            self.started.elapsed().as_secs_f32(),
            self.skipped,
            self.folders.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(" + ")
        ));
        Some(Contents { photos, skipped: self.skipped })
    }
}

fn scan(
    places: &[Arc<Place>],
    clocks: &[i64],
    subfolders: bool,
    tell: &Sender<News>,
    cancelled: &AtomicBool,
    ctx: &egui::Context,
) {
    let mut found = Vec::new();
    let mut skipped = 0;
    for (place, clock) in places.iter().zip(clocks) {
        let (files, others) = find(&place.path, subfolders, || cancelled.load(Ordering::Relaxed));
        found.extend(files.into_iter().map(|files| (files, place, *clock as f64)));
        skipped += others;
    }
    let _ = tell.send(News::Found(found.len(), skipped));
    ctx.request_repaint();

    let order = spread(found.len());
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..picture::threads() {
            scope.spawn(|| {
                while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let (files, place, clock) = &found[i];
                    let mut photo = std::panic::catch_unwind(|| read(files))
                        .unwrap_or_else(|_| unreadable(files, "the file is damaged".into()));
                    photo.place = (*place).clone();
                    photo.time += clock;
                    let _ = tell.send(News::Read(i, Box::new(photo)));
                    ctx.request_repaint();
                }
            });
        }
    });
}

/// At least this many photos from all over the folder are read first.
pub const FIRST: usize = 64;

/// The order to read photos in: first some from all over the folder, to fill
/// the timeline from end to end, then the ones in between as they come, which
/// is quicker on hard disks.
fn spread(count: usize) -> Vec<usize> {
    let mut order = Vec::with_capacity(count);
    let mut taken = vec![false; count];
    let mut step = count.next_power_of_two();
    while step > 0 {
        if order.len() >= FIRST {
            step = 1;
        }
        for i in (0..count).step_by(step) {
            if !std::mem::replace(&mut taken[i], true) {
                order.push(i);
            }
        }
        step /= 2;
    }
    order
}

/// Whether a file, by its name, is a photo of any kind or holds the marks of one.
pub fn is_photo_or_marks(path: &Path) -> bool {
    let kind = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    Form::of(path).is_some() || kind == "xmp" || OTHER_PHOTOS.contains(&kind.as_str())
}

/// The photos in a folder with name, size and when they were changed, without
/// looking into them.
pub fn list(folder: &Path, stop: impl Fn() -> bool) -> Vec<(String, u64, i64)> {
    let about = |files: PhotoFiles| {
        let info = std::fs::metadata(&files.main).ok();
        let changed = info.as_ref().and_then(|i| i.modified().ok()?.duration_since(UNIX_EPOCH).ok());
        let name = files.main.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        (name, info.map_or(0, |i| i.len()), changed.map_or(0, |t| t.as_secs() as i64))
    };
    let found = find(folder, true, &stop).0;
    found.into_iter().take_while(|_| !stop()).map(about).collect()
}

/// The photos in a folder, each raw together with the JPEG of the same name.
fn find(folder: &Path, subfolders: bool, stop: impl Fn() -> bool) -> (Vec<PhotoFiles>, usize) {
    let mut raws = Vec::new();
    let mut others = Vec::new();
    let mut jpegs = HashMap::new();
    let mut skipped = 0;
    let depth = if subfolders { usize::MAX } else { 1 };
    let entries = WalkDir::new(folder).max_depth(depth).into_iter().filter_map(Result::ok).take_while(|_| !stop());
    for entry in entries.filter(|e| e.file_type().is_file()) {
        let path = entry.into_path();
        // macOS leaves files starting with "._" on memory cards
        if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            continue;
        }
        let kind = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        match Form::of(&path) {
            Some(Form::Raw) => raws.push(path),
            Some(Form::Jpeg) => _ = jpegs.insert(path.with_extension("").to_string_lossy().to_lowercase(), path),
            Some(_) => others.push(path),
            None if OTHER_PHOTOS.contains(&kind.as_str()) => skipped += 1,
            None => {}
        }
    }
    let mut found: Vec<PhotoFiles> = raws
        .into_iter()
        .map(|main| {
            let jpeg = jpegs.remove(&main.with_extension("").to_string_lossy().to_lowercase());
            PhotoFiles { main, jpeg }
        })
        .collect();
    found.extend(jpegs.into_values().chain(others).map(|main| PhotoFiles { main, jpeg: None }));
    found.sort_by(|a, b| a.main.cmp(&b.main));
    (found, skipped)
}

fn unreadable(files: &PhotoFiles, problem: String) -> Photo {
    log::write(&format!("ERROR reading {}: {problem}", files.main.display()));
    let info = std::fs::metadata(&files.main).ok();
    let made = info.as_ref().and_then(|i| i.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    Photo {
        files: files.clone(),
        name: files.main.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        form: Form::of(&files.main).unwrap_or(Form::Raw),
        bytes: info.as_ref().map_or(0, |i| i.len()),
        main_bytes: info.map_or(0, |i| i.len()),
        meta: Arc::new(Meta { orientation: 1, ..Meta::default() }),
        problem: Some(problem),
        time: made.map_or(0.0, |t| t.as_secs_f64()),
        own_time: made.map_or(0.0, |t| t.as_secs_f64()),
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

/// Reads a photo of which some files are gone. `clock` is how wrong the
/// camera's was.
pub fn read_again(files: &PhotoFiles, clock: f64) -> Photo {
    let mut photo = std::panic::catch_unwind(|| read(files))
        .unwrap_or_else(|_| unreadable(files, "the file is damaged".into()));
    photo.time += clock;
    photo
}

fn read(files: &PhotoFiles) -> Photo {
    let opened = Source::open(&files.main).map_err(|e| e.to_string());
    let (mut source, meta) = match opened.and_then(|mut s| exif::read(&mut s).map(|m| (s, m))) {
        Ok(read) => read,
        Err(problem) => return unreadable(files, problem),
    };
    let form = Form::of(&files.main).unwrap_or(Form::Raw);
    let tiny = tiny(&mut source, &meta, &files.main, form);
    let (marks, title) = read_marks(files, &meta);
    let made = meta.xmp.as_deref().and_then(xmp::read_made);
    let paired = files.jpeg.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |i| i.len());
    let changed = || {
        let modified = std::fs::metadata(&files.main).ok()?.modified().ok()?;
        Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs_f64())
    };
    let time = meta.precise_time().or_else(changed).unwrap_or(0.0);
    Photo {
        name: files.main.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        form: Form::of(&files.main).unwrap_or(Form::Raw),
        bytes: source.len + paired,
        main_bytes: source.len,
        time,
        own_time: time,
        place: Arc::default(),
        has_twin: false,
        problem: None,
        features: tiny.as_ref().ok().map(|t| Arc::new(Features::of(t))),
        tiny: match tiny {
            Ok(tiny) => Some(Arc::new(tiny)),
            Err(why) => {
                log::write(&format!("ERROR no picture in {}: {why}", files.main.display()));
                None
            }
        },
        saved: marks.clone(),
        marks,
        not_saved: None,
        seen: 0,
        meta: Arc::new(Meta { xmp: None, title, made, ..meta }),
        files: files.clone(),
    }
}

/// Marks and title from the `.xmp` file beside a raw, else from inside the photo.
fn read_marks(files: &PhotoFiles, meta: &Meta) -> (Marks, String) {
    if !is_jpeg(&files.main) {
        let path = files::sidecar(&files.main);
        if let Ok(packet) = std::fs::read(&path) {
            match xmp::read_with_title(&packet) {
                Ok(read) => return read,
                Err(why) => log::write(&format!("ERROR {}: {why}", path.display())),
            }
        }
    }
    match meta.xmp.as_deref().map(xmp::read_with_title) {
        Some(Ok(read)) => read,
        Some(Err(why)) => {
            log::write(&format!("ERROR marks in {}: {why}", files.main.display()));
            Default::default()
        }
        None => Default::default(),
    }
}

/// The small picture. The very small one in the file is enough for it, and
/// quick to read and decode.
fn tiny(source: &mut Source, meta: &Meta, path: &Path, form: Form) -> Result<RgbImage, String> {
    if form.is_finished() {
        let picture = opened::picture(path, form, meta.orientation, TINY, 1, &AtomicBool::new(false))?;
        return Ok(picture::fit_within(&picture, TINY));
    }
    let picture = meta.picture_for(100).ok_or("it holds none")?;
    let bytes = source.read(picture.offset, picture.len as usize).map_err(|e| e.to_string())?;
    let small = picture::fit_within(&picture::decode_jpeg(&bytes)?, TINY);
    let turned = matches!(meta.orientation, 5..=8);
    let size = if turned { (meta.height, meta.width) } else { (meta.width, meta.height) };
    Ok(picture::upright(without_bars(small, size), meta.orientation))
}

/// Very small pictures are always 4 to 3, with black bars where the photo
/// has another shape.
fn without_bars(img: RgbImage, (w, h): (u32, u32)) -> RgbImage {
    if w == 0 || h == 0 {
        return img;
    }
    let (iw, ih) = img.dimensions();
    let height = (iw as f32 * h as f32 / w as f32).round() as u32;
    let width = (ih as f32 * w as f32 / h as f32).round() as u32;
    if height + 2 < ih && height > 0 {
        image::imageops::crop_imm(&img, 0, (ih - height) / 2, iw, height).to_image()
    } else if width + 2 < iw && width > 0 {
        image::imageops::crop_imm(&img, (iw - width) / 2, 0, width, ih).to_image()
    } else {
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raws_and_jpegs_of_one_shot_are_one_photo() {
        let dir = std::env::temp_dir().join(format!("nipp-test-{}-find", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["a.ARW", "a.JPG", "b.jpeg", "c.arw", "d.CR3", "e.tif", "._a.ARW", "notes.txt", "sub/a.JPG"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let names = |subfolders| {
            let (found, skipped) = find(&dir, subfolders, || false);
            assert_eq!(skipped, 1);
            let name = |p: &PathBuf| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
            found.iter().map(|f| (name(&f.main), f.jpeg.as_ref().map(name))).collect::<Vec<_>>()
        };
        let own = |n: &str| (n.to_owned(), None);
        let pair = ("a.ARW".to_owned(), Some("a.JPG".to_owned()));
        assert_eq!(names(false), [pair.clone(), own("b.jpeg"), own("c.arw"), own("e.tif")]);
        assert_eq!(names(true), [pair, own("b.jpeg"), own("c.arw"), own("e.tif"), own("sub/a.JPG")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn photos_from_all_over_are_read_first() {
        assert_eq!(spread(8), [0, 4, 2, 6, 1, 3, 5, 7]);
        assert_eq!(spread(1000)[124..128], [984, 1, 2, 3]);
        for count in [0, 1, 5, 100, 1000] {
            let mut order = spread(count);
            order.sort();
            assert_eq!(order, (0..count).collect::<Vec<_>>());
        }
    }

    #[test]
    fn bars_are_cut_off() {
        assert_eq!(without_bars(RgbImage::new(160, 120), (9984, 6656)).dimensions(), (160, 107));
        assert_eq!(without_bars(RgbImage::new(160, 120), (640, 480)).dimensions(), (160, 120));
        assert_eq!(without_bars(RgbImage::new(160, 107), (7952, 5304)).dimensions(), (160, 107));
    }
}
